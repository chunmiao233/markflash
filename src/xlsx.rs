use std::collections::BTreeMap;
use roxmltree::{Document, Node};
use crate::limits::{push_markdown_str, LimitResult};
use crate::markdown::encode_locator_value;
use crate::model::{
    Converted, FailureCode,
    FailureCode::{InvalidOoxml, Limit},
    WarningCode::{Empty as EmptyWarning, NoCache, SharedString},
    Warnings,
};
use crate::ooxml::{
    is_element, parse_xml, validate_main_root, MainPartKind, OoxmlError, OoxmlPackage,
    NS_SPREADSHEET as NS,
};
type Res<T> = Result<T, FailureCode>;
type Strs<'a> = Option<&'a [String]>;
type Merge = (u32, u32, u32, u32);
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const MAX_ROWS: u32 = 1_048_576;
const MAX_COLS: u32 = 16_384;
const MAX_SHEET_CELLS: u64 = 1_000_000;
pub fn convert(
    bytes: impl AsRef<[u8]>,
    file_label: impl AsRef<str>,
    include_source: bool,
) -> Result<Converted, FailureCode> {
    let label = file_label.as_ref();
    let mut pkg = OoxmlPackage::new(bytes.as_ref().to_vec())?;
    let mut warn = Warnings::default();
    let (sheets, shared_path) = read_workbook(&mut pkg)?;
    let shared = load_shared_strings(&mut pkg, shared_path.as_deref())?;
    let mut out = Output::default();
    for (name, part) in &sheets {
        let grid = {
            let xml = pkg.read_part_text(part)?;
            let doc = parse_xml(&xml)?;
            if !is_element(doc.root_element(), NS, "worksheet") {
                return Err(InvalidOoxml);
            }
            parse_sheet(&doc, shared.as_deref(), &mut warn)?
        };
        render_sheet(&mut out, label, name, grid.as_ref(), include_source, shared.as_deref())
            .map_err(|_| Limit)?;
    }
    if sheets.is_empty() {
        warn.insert(EmptyWarning);
    }
    if out.1 {
        out.push("\n").map_err(|_| Limit)?;
    }
    Ok(Converted { markdown: out.0, warnings: warn })
}
fn read_workbook(pkg: &mut OoxmlPackage) -> Res<(Vec<(String, String)>, Option<String>)> {
    let rels = pkg.read_relationships("xl/workbook.xml")?;
    let xml = pkg.read_part_text("xl/workbook.xml")?;
    let doc = parse_xml(&xml)?;
    validate_main_root(&doc, MainPartKind::Workbook)?;
    let root = doc.root_element();
    let list = root.children().find(|c| is_element(*c, NS, "sheets")).ok_or(InvalidOoxml)?;
    let mut sheets = Vec::new();
    for node in list.children().filter(|c| is_element(*c, NS, "sheet")) {
        let name = node.attribute("name").filter(|s| !s.is_empty()).ok_or(InvalidOoxml)?;
        let id = node.attribute((REL_NS, "id")).ok_or(InvalidOoxml)?;
        let rel = rels.get(id).ok_or(InvalidOoxml)?;
        if rel.relationship_type().ends_with("/worksheet") {
            let part = rel.part_target().ok_or(InvalidOoxml)?;
            sheets.push((name.to_owned(), part.to_owned()));
        } else if !rel.relationship_type().ends_with("/chartsheet") {
            return Err(InvalidOoxml);
        }
    }
    let shared = rels
        .iter()
        .find(|r| r.relationship_type().ends_with("/sharedStrings"))
        .and_then(|r| r.part_target())
        .map(str::to_owned);
    Ok((sheets, shared))
}
fn load_shared_strings(pkg: &mut OoxmlPackage, path: Option<&str>) -> Res<Option<Vec<String>>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let xml = match pkg.read_part_text(path) {
        Ok(xml) => xml,
        Err(OoxmlError::Limit) => return Err(Limit),
        Err(_) => return Ok(None),
    };
    let Ok(doc) = parse_xml(&xml) else {
        return Ok(None);
    };
    let root = doc.root_element();
    if !is_element(root, NS, "sst") {
        return Ok(None);
    }
    let strings = root
        .children()
        .filter(|c| is_element(*c, NS, "si"))
        .map(|node| {
            let mut text = String::new();
            collect_rich_text(node, &mut text);
            text
        })
        .collect();
    Ok(Some(strings))
}
fn direct_text(node: Node<'_, '_>) -> String { node.children().filter(|c| c.is_text()).filter_map(|c| c.text()).collect() }
fn collect_rich_text(parent: Node<'_, '_>, out: &mut String) {
    for child in parent.children().filter(|c| c.is_element()) {
        if is_element(child, NS, "t") {
            out.extend(child.children().filter_map(|c| c.text()));
        } else if is_element(child, NS, "r") {
            collect_rich_text(child, out);
        }
    }
}
enum CellValue { Empty, Text(String), Shared(usize) }
use CellValue::{Empty, Shared, Text};
struct Cell(u32, u32, CellValue, bool);
struct SheetGrid(u32, u32, u32, u32, Vec<Cell>);
fn next_index(prev: u32, max: u32) -> Res<u32> {
    prev.checked_add(1).filter(|next| *next <= max).ok_or(InvalidOoxml)
}
fn parse_sheet(doc: &Document<'_>, shared: Strs<'_>, warn: &mut Warnings) -> Res<Option<SheetGrid>> {
    let root = doc.root_element();
    let data = root.children().find(|c| is_element(*c, NS, "sheetData")).ok_or(InvalidOoxml)?;
    let mut raw = Vec::new();
    let mut last_row = 0_u32;
    for row in data.children().filter(|c| is_element(*c, NS, "row")) {
        let row_num = match row.attribute("r") {
            Some(raw) => parse_row_number(raw)?,
            None => next_index(last_row, MAX_ROWS)?,
        };
        last_row = row_num;
        let mut last_col = 0_u32;
        for cell in row.children().filter(|c| is_element(*c, NS, "c")) {
            let (r, c) = match cell.attribute("r") {
                Some(raw) => parse_cell_ref(raw)?,
                None => (row_num, next_index(last_col, MAX_COLS)?),
            };
            last_col = c;
            if raw.len() >= MAX_SHEET_CELLS as usize {
                return Err(Limit);
            }
            let (value, retain) = value_of(cell, shared, warn)?;
            raw.push(Cell(r, c, value, retain));
        }
    }
    finalize_cells(raw, parse_merges(root)?, shared)
}
fn parse_row_number(raw: &str) -> Res<u32> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(InvalidOoxml);
    }
    let row = raw.parse::<u32>().map_err(|_| InvalidOoxml)?;
    (1..=MAX_ROWS).contains(&row).then_some(row).ok_or(InvalidOoxml)
}
fn parse_cell_ref(raw: &str) -> Res<(u32, u32)> {
    let bytes = raw.as_bytes();
    let letters = bytes.iter().take_while(|byte| byte.is_ascii_alphabetic()).count();
    let column = bytes[..letters].iter().try_fold(0_u32, |column, byte| {
        column
            .checked_mul(26)
            .and_then(|value| {
                value.checked_add(u32::from(byte.to_ascii_uppercase() - b'A') + 1)
            })
            .ok_or(InvalidOoxml)
    })?;
    let row = parse_row_number(&raw[letters..])?;
    (1..=MAX_COLS).contains(&column).then_some((row, column)).ok_or(InvalidOoxml)
}
fn value_of(cell: Node<'_, '_>, sh: Strs<'_>, warn: &mut Warnings) -> Res<(CellValue, bool)> {
    let formula = cell.children().any(|n| is_element(n, NS, "f"));
    let v = cell.children().find(|n| is_element(*n, NS, "v")).map(direct_text);
    if formula && matches!(v.as_deref(), None | Some("")) {
        warn.insert(NoCache);
        return Ok((Empty, true));
    }
    Ok(match cell.attribute("t") {
        Some("s") => {
            let index = v.as_deref().and_then(|text| text.trim().parse::<usize>().ok());
            let valid = sh.and_then(|table| index.filter(|&i| i < table.len()));
            if valid.is_none() {
                warn.insert(SharedString);
            }
            valid.map_or((Empty, true), |i| (Shared(i), formula))
        }
        Some("b") => (parse_bool(v.as_deref())?, formula),
        Some("inlineStr") if !formula => {
            let mut text = String::new();
            if let Some(node) = cell.children().find(|n| is_element(*n, NS, "is")) {
                collect_rich_text(node, &mut text);
            }
            (if text.is_empty() { Empty } else { Text(text) }, false)
        }
        _ => (v.filter(|t| !t.is_empty()).map_or(Empty, Text), formula),
    })
}
fn parse_bool(v: Option<&str>) -> Res<CellValue> {
    let Some(text) = v.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Empty);
    };
    if text == "1" || text.eq_ignore_ascii_case("true") {
        Ok(Text("TRUE".to_owned()))
    } else if text == "0" || text.eq_ignore_ascii_case("false") {
        Ok(Text("FALSE".to_owned()))
    } else {
        Err(InvalidOoxml)
    }
}
fn parse_merges(root: Node<'_, '_>) -> Res<Vec<Merge>> {
    let mut merges = Vec::new();
    for box_node in root.children().filter(|c| is_element(*c, NS, "mergeCells")) {
        for node in box_node.children().filter(|c| is_element(*c, NS, "mergeCell")) {
            let raw = node.attribute("ref").ok_or(InvalidOoxml)?;
            let (first, second) = raw.split_once(':').map_or((raw, None), |(a, b)| (a, Some(b)));
            let (r1, c1) = parse_cell_ref(first)?;
            let (r2, c2) = match second {
                Some(part) => parse_cell_ref(part)?,
                None => (r1, c1),
            };
            if r1 > r2 || c1 > c2 {
                return Err(InvalidOoxml);
            }
            merges.push((r1, c1, r2, c2));
        }
    }
    Ok(merges)
}
fn merge_events(ms: &[Merge]) -> Res<Vec<(u32, u8, u32, u32, u32)>> {
    let mut events = Vec::with_capacity(ms.len() * 2);
    for &(r1, c1, r2, c2) in ms {
        events.push((r1, 1, c1, c2, r2));
        events.push((r2.checked_add(1).ok_or(InvalidOoxml)?, 0, c1, c2, r2));
    }
    events.sort_unstable_by_key(|event| (event.0, event.1));
    let mut active: BTreeMap<u32, u32> = BTreeMap::new();
    for &(_, kind, c1, c2, _) in &events {
        if kind == 0 {
            active.remove(&c1);
            continue;
        }
        if active.range(..=c1).next_back().is_some_and(|(_, &end)| end >= c1)
            || active.range(c1..).next().is_some_and(|(&start, _)| start <= c2)
        {
            return Err(InvalidOoxml);
        }
        active.insert(c1, c2);
    }
    Ok(events)
}
fn finalize_cells(mut cs: Vec<Cell>, ms: Vec<Merge>, sh: Strs<'_>) -> Res<Option<SheetGrid>> {
    cs.sort_unstable_by_key(|cell| (cell.0, cell.1));
    if cs.windows(2).any(|p| (p[0].0, p[0].1) == (p[1].0, p[1].1)) {
        return Err(InvalidOoxml);
    }
    let events = merge_events(&ms)?;
    let (mut active, mut next_event, mut bounds, mut kept) =
        (BTreeMap::new(), 0_usize, Option::<(u32, u32, u32, u32)>::None, Vec::new());
    for Cell(row, col, value, retain) in cs {
        while next_event < events.len() && events[next_event].0 <= row {
            let (r1, kind, c1, c2, r2) = events[next_event];
            if kind == 0 {
                active.remove(&c1);
            } else {
                active.insert(c1, (r1, c2, r2));
            }
            next_event += 1;
        }
        let containing = active
            .range(..=col)
            .next_back()
            .and_then(|(&start, &(r1, c2, r2))| (col <= c2).then_some((r1, start, r2, c2)));
        if containing.is_some_and(|(r1, c1, ..)| (row, col) != (r1, c1)) {
            continue;
        }
        let visible = match &value {
            Text(_) => true,
            Shared(i) => sh.and_then(|s| s.get(*i)).is_some_and(|t| !t.is_empty()),
            Empty => false,
        };
        if retain || visible {
            let (a, b, c, d) = containing.unwrap_or((row, col, row, col));
            bounds = Some(bounds.map_or((a, b, c, d), |(br1, bc1, br2, bc2)| {
                (br1.min(a), bc1.min(b), br2.max(c), bc2.max(d))
            }));
            if visible {
                kept.push(Cell(row, col, value, retain));
            }
        }
    }
    let Some((min_row, min_col, max_row, max_col)) = bounds else {
        return Ok(None);
    };
    let area = u64::from(max_row - min_row + 1) * u64::from(max_col - min_col + 1);
    (area <= MAX_SHEET_CELLS).then_some(()).ok_or(Limit)?;
    Ok(Some(SheetGrid(min_row, min_col, max_row, max_col, kept)))
}
#[derive(Default)]
struct Output(String, bool);
impl Output {
    fn push(&mut self, value: &str) -> LimitResult<()> {
        push_markdown_str(&mut self.0, value)
    }
}
fn render_sheet(
    out: &mut Output,
    label: &str,
    name: &str,
    grid: Option<&SheetGrid>,
    source: bool,
    shared: Strs<'_>,
) -> LimitResult<()> {
    out.push(if out.1 { "\n\n" } else { "" })?;
    out.1 = true;
    if source {
        let range = grid.map_or_else(
            || "empty".to_owned(),
            |g| format!("{}{}:{}{}", col(g.1), g.0, col(g.3), g.2),
        );
        let line = format!(
            "<!-- mf file={} sheet={} range={range} -->\n",
            encode_locator_value(label)?,
            encode_locator_value(name)?
        );
        out.push(&line)?;
    }
    out.push("## Sheet: ")?;
    push_escaped(out, name, false)?;
    if let Some(g) = grid {
        out.push("\n\n")?;
        write_table(out, g, source, shared)?;
    }
    Ok(())
}
fn write_table(out: &mut Output, g: &SheetGrid, src: bool, sh: Strs<'_>) -> LimitResult<()> {
    let (r1, c1, r2, c2) = (g.0, g.1, g.2, g.3);
    let width = c2 - c1 + 1;
    let sep = "| --- ".repeat(width as usize);
    let mut index = 0_usize;
    if src {
        let cols = (c1..=c2).map(col).collect::<Vec<_>>().join(" | ");
        out.push(&format!("| Row | {cols} |"))?;
        out.push(&format!("\n{sep}| --- |"))?;
        for row in r1..=r2 {
            out.push("\n")?;
            out.push(&format!("| {row} "))?;
            put_row(out, g, &mut index, row, sh)?;
        }
    } else {
        put_row(out, g, &mut index, r1, sh)?;
        out.push(&format!("\n{sep}|"))?;
        for row in (r1 + 1)..=r2 {
            out.push("\n")?;
            put_row(out, g, &mut index, row, sh)?;
        }
    }
    Ok(())
}
fn put_row(o: &mut Output, g: &SheetGrid, i: &mut usize, r: u32, sh: Strs<'_>) -> LimitResult<()> {
    for col in g.1..=g.3 {
        o.push("| ")?;
        while g.4.get(*i).is_some_and(|Cell(rr, cc, ..)| (*rr, *cc) < (r, col)) {
            *i += 1;
        }
        if let Some(Cell(rr, cc, value, _)) = g.4.get(*i) {
            if (*rr, *cc) == (r, col) {
                *i += 1;
                match value {
                    Text(text) => push_escaped(o, text, true)?,
                    Shared(index) => {
                        if let Some(text) = sh.and_then(|s| s.get(*index)) {
                            push_escaped(o, text, true)?;
                        }
                    }
                    Empty => {}
                }
            }
        }
        o.push(" ")?;
    }
    o.push("|")
}
fn col(mut column: u32) -> String {
    let mut bytes = Vec::new();
    while column > 0 {
        bytes.push(b'A' + ((column - 1) % 26) as u8);
        column = (column - 1) / 26;
    }
    bytes.iter().rev().map(|&b| char::from(b)).collect()
}
fn push_escaped(out: &mut Output, text: &str, pipe: bool) -> LimitResult<()> {
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                let _ = chars.next_if_eq(&'\n');
                out.push("<br>")?;
            }
            '\n' => out.push("<br>")?,
            '&' => out.push("&amp;")?,
            '<' => out.push("&lt;")?,
            '>' => out.push("&gt;")?,
            '\\' | '`' | '*' | '_' | '[' | ']' => {
                out.push("\\")?;
                let mut encoded = [0_u8; 4];
                out.push(ch.encode_utf8(&mut encoded))?;
            }
            '|' if pipe => out.push("\\|")?,
            _ => {
                let mut encoded = [0_u8; 4];
                out.push(ch.encode_utf8(&mut encoded))?;
            }
        }
    }
    Ok(())
}
