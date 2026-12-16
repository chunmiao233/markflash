use std::collections::HashMap;
use roxmltree::{Document, Node};
use crate::limits::push_markdown_str;
use crate::markdown::{encode_locator_value, render_inlines, InlineRun, InlineStyle};
use crate::model::{Converted, FailureCode, WarningCode, Warnings};
use crate::ooxml::{
    direct_child, is_element, parse_xml, validate_main_root, MainPartKind, OoxmlError, OoxmlPackage,
    Relationships, NS_WORDPROCESSING,
};
const W_NS: &str = NS_WORDPROCESSING;
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
type Res<T> = Result<T, FailureCode>;
type Styles = HashMap<String, StyleDef>;
struct StyleDef {
    name: Option<String>,
    outline: Option<usize>,
    num_pr: Option<NumPrSpec>,
}
#[derive(Clone, Copy)]
struct NumPrSpec {
    num_id: u32,
    ilvl: u32,
}
type Layout = (Option<usize>, Option<NumPrSpec>);
#[derive(Default)]
struct Numbering {
    nums: HashMap<u32, u32>,
    abstracts: HashMap<u32, HashMap<u32, String>>,
}
struct ListItem {
    level: u32,
    ordered: bool,
    text: String,
}
struct ListBlock {
    num_id: u32,
    first_p: u64,
    last_p: u64,
    items: Vec<ListItem>,
}
#[derive(Default)]
struct State {
    file: String,
    no_source: bool,
    styles: Styles,
    numbering: Numbering,
    rels: Option<Relationships>,
    out: String,
    warnings: Warnings,
    list: Option<ListBlock>,
    runs: Vec<InlineRun>,
    p_index: u64,
    table_index: u64,
}
fn append(target: &mut String, value: &str) -> Res<()> {
    push_markdown_str(target, value).map_err(|_| FailureCode::Limit)
}
fn block(out: &mut String, file: &str, field: Option<String>) -> Res<()> {
    if !out.is_empty() {
        append(out, "\n\n")?;
    }
    if let Some(field) = field {
        append(out, &format!("<!-- mf file={file} {field} -->\n"))?;
    }
    Ok(())
}
fn push_cell(out: &mut String, content: &str) -> Res<()> {
    append(out, &format!(" {content} |"))
}
impl State {
    fn write_paragraph(&mut self, rendered: &str, heading: Option<usize>) -> Res<()> {
        let field = (!self.no_source).then(|| format!("p={}", self.p_index));
        block(&mut self.out, &self.file, field)?;
        if let Some(level) = heading {
            append(&mut self.out, &format!("{} ", "#".repeat(level)))?;
        }
        append(&mut self.out, rendered)
    }
    fn flush_list(&mut self) -> Res<()> {
        let Some(list) = self.list.take() else {
            return Ok(());
        };
        let field = (!self.no_source).then(|| {
            if list.first_p == list.last_p {
                format!("p={}", list.first_p)
            } else {
                format!("p={}:{}", list.first_p, list.last_p)
            }
        });
        block(&mut self.out, &self.file, field)?;
        for (index, item) in list.items.iter().enumerate() {
            let separator = (index > 0).then_some("\n").unwrap_or("");
            append(&mut self.out, separator)?;
            for _ in 0..item.level {
                append(&mut self.out, "    ")?;
            }
            append(&mut self.out, if item.ordered { "1. " } else { "- " })?;
            append(&mut self.out, &item.text)?;
        }
        Ok(())
    }
    fn collect_inlines(&mut self, paragraph: Node<'_, '_>) -> Res<Vec<InlineRun>> {
        self.runs.clear();
        self.walk_inline(paragraph, None)?;
        Ok(std::mem::take(&mut self.runs))
    }
    fn walk_inline(&mut self, p: Node<'_, '_>, link: Option<&str>) -> Res<()> {
        for child in p.children().filter(is_w) {
            match child.tag_name().name() {
                "r" => self.process_run(child, link),
                "hyperlink" => {
                    let target = self.resolve_hyperlink(child);
                    self.walk_inline(child, target.as_deref())?;
                }
                "ins" | "moveTo" | "smartTag" | "customXml" | "fldSimple" | "sdt" | "sdtContent"
                | "dir" | "bdo" => self.walk_inline(child, link)?,
                _ => {}
            }
        }
        Ok(())
    }
    fn process_run(&mut self, run: Node<'_, '_>, link: Option<&str>) {
        let style = run_style(run);
        for child in run.children().filter(is_w) {
            let rendered = match child.tag_name().name() {
                "t" => Some(InlineRun::styled(element_text(child), style)),
                "tab" => Some(InlineRun::styled(" ".to_owned(), style)),
                "br" | "cr" => Some(InlineRun::line_break().with_style(style)),
                _ => None,
            };
            if let Some(mut run) = rendered.filter(|run| !run.text.is_empty()) {
                if let Some(link) = link {
                    run = run.with_link(link);
                }
                self.runs.push(run);
            }
        }
    }
    fn resolve_hyperlink(&mut self, node: Node<'_, '_>) -> Option<String> {
        if let Some(id) = node.attribute((R_NS, "id")).or_else(|| node.attribute("id")) {
            let target = self
                .rels
                .as_ref()
                .and_then(|rels| rels.get(id))
                .and_then(|rel| rel.hyperlink_target())
                .filter(|target| !target.trim().is_empty())
                .map(str::to_owned);
            if target.is_none() {
                self.warnings.insert(WarningCode::Link);
            }
            return target;
        }
        w_attr(node, "anchor")
            .filter(|anchor| !anchor.is_empty())
            .map(|anchor| format!("#{anchor}"))
    }
    fn render_table(&mut self, table: Node<'_, '_>) -> Res<()> {
        let rows: Vec<_> = table.children().filter(|c| is_element(*c, W_NS, "tr")).collect();
        let mut max_columns = 0u64;
        for row in &rows {
            let mut columns = 0u64;
            for cell in row.children().filter(|child| is_element(*child, W_NS, "tc")) {
                columns = columns
                    .checked_add(grid_span(cell)?)
                    .ok_or(FailureCode::Limit)?;
            }
            max_columns = max_columns.max(columns);
        }
        if max_columns == 0 {
            return Ok(());
        }
        let field = (!self.no_source).then(|| format!("table={}", self.table_index));
        block(&mut self.out, &self.file, field)?;
        for (index, row) in rows.iter().enumerate() {
            append(&mut self.out, if index > 0 { "\n" } else { "" })?;
            append(&mut self.out, "|")?;
            let mut columns = 0u64;
            for cell in row.children().filter(|child| is_element(*child, W_NS, "tc")) {
                let span = grid_span(cell)?;
                columns += span;
                let content = self.render_cell(cell)?;
                push_cell(&mut self.out, &content)?;
                for _ in 1..span {
                    push_cell(&mut self.out, "")?;
                }
            }
            for _ in columns..max_columns {
                push_cell(&mut self.out, "")?;
            }
            if index == 0 {
                append(&mut self.out, "\n|")?;
                for _ in 0..max_columns {
                    append(&mut self.out, " --- |")?;
                }
            }
        }
        Ok(())
    }
    fn render_cell(&mut self, cell: Node<'_, '_>) -> Res<String> {
        if is_vmerge_continuation(cell) {
            return Ok(String::new());
        }
        let mut combined = String::new();
        for paragraph in cell.children().filter(|child| is_element(*child, W_NS, "p")) {
            let runs = self.collect_inlines(paragraph)?;
            let rendered = render_inlines(&runs).map_err(|_| FailureCode::Limit)?;
            if rendered.is_empty() {
                continue;
            }
            if !combined.is_empty() {
                append(&mut combined, "<br>")?;
            }
            append(&mut combined, &rendered)?;
        }
        Ok(combined.replace('|', "\\|"))
    }
}
pub fn convert_docx(
    package: &mut OoxmlPackage,
    source_file: &str,
    no_source: bool,
) -> Result<Converted, FailureCode> {
    let document_xml = package.read_part_text("word/document.xml")?;
    let document = parse_xml(&document_xml)?;
    validate_main_root(&document, MainPartKind::Document)?;
    let body =
        direct_child(document.root_element(), W_NS, "body").ok_or(FailureCode::InvalidOoxml)?;
    let styles = load_styles(package)?;
    let numbering = load_numbering(package)?;
    let rels = match package.read_relationships("word/document.xml") {
        Ok(rels) => Some(rels),
        Err(OoxmlError::Limit) => return Err(FailureCode::Limit),
        Err(_) => None,
    };
    let file = encode_locator_value(source_file).map_err(|_| FailureCode::Limit)?;
    let mut state = State {
        file,
        no_source,
        styles,
        numbering,
        rels,
        ..State::default()
    };
    for node in body.children().filter(Node::is_element) {
        if is_element(node, W_NS, "p") {
            state.p_index += 1;
            let (heading, num) = paragraph_layout(node, &state.styles, &mut state.warnings);
            let runs = state.collect_inlines(node)?;
            let rendered = render_inlines(&runs).map_err(|_| FailureCode::Limit)?;
            if rendered.is_empty() {
                state.flush_list()?;
                continue;
            }
            if let Some(level) = heading {
                state.flush_list()?;
                state.write_paragraph(&rendered, Some(level))?;
                continue;
            }
            if let Some(spec) = num {
                if let Some(ordered) = list_kind(spec, &state.numbering, &mut state.warnings) {
                    if matches!(state.list.as_ref(), Some(list) if list.num_id != spec.num_id) {
                        state.flush_list()?;
                    }
                    let p_index = state.p_index;
                    let previous = state
                        .list
                        .as_ref()
                        .and_then(|list| list.items.last())
                        .map(|item| item.level);
                    let level = previous.map_or(0, |prev| spec.ilvl.min(prev.saturating_add(1)));
                    let list = state.list.get_or_insert_with(|| ListBlock {
                        num_id: spec.num_id,
                        first_p: p_index,
                        last_p: p_index,
                        items: Vec::new(),
                    });
                    list.last_p = p_index;
                    list.items.push(ListItem {
                        level,
                        ordered,
                        text: rendered,
                    });
                    continue;
                }
            }
            state.flush_list()?;
            state.write_paragraph(&rendered, None)?;
        } else if is_element(node, W_NS, "tbl") {
            state.flush_list()?;
            state.table_index += 1;
            state.render_table(node)?;
        }
    }
    state.flush_list()?;
    if state.out.is_empty() {
        state.warnings.insert(WarningCode::Empty);
    } else {
        append(&mut state.out, "\n")?;
    }
    Ok(Converted {
        markdown: state.out,
        warnings: state.warnings,
    })
}
pub fn convert(bytes: &[u8], src: &str, include_source: bool) -> Result<Converted, FailureCode> {
    convert_docx_bytes(bytes.to_vec(), src, include_source)
}
pub fn convert_docx_bytes(
    buf: Vec<u8>,
    source_file: &str,
    include_source: bool,
) -> Result<Converted, FailureCode> {
    let mut package = OoxmlPackage::new(buf)?;
    convert_docx(&mut package, source_file, !include_source)
}
fn load_styles(package: &mut OoxmlPackage) -> Res<Styles> {
    let text = read_optional(package, "word/styles.xml")?.unwrap_or_default();
    let Some(document) = parse_optional(&text, "styles")? else {
        return Ok(Styles::default());
    };
    let mut styles = Styles::default();
    for node in document.root_element().children().filter(Node::is_element) {
        if is_element(node, W_NS, "style")
            && w_attr(node, "type")
                .is_some_and(|value| value.eq_ignore_ascii_case("paragraph"))
        {
            let Some(id) = w_attr(node, "styleId").filter(|id| !id.is_empty()) else {
                continue;
            };
            let ppr = direct_child(node, W_NS, "pPr");
            styles.entry(id.to_owned()).or_insert_with(|| StyleDef {
                name: child_val(node, "name").map(str::to_owned),
                outline: ppr.and_then(outline_from),
                num_pr: ppr.and_then(num_pr_choice).flatten(),
            });
        }
    }
    Ok(styles)
}
fn load_numbering(package: &mut OoxmlPackage) -> Res<Numbering> {
    let text = read_optional(package, "word/numbering.xml")?.unwrap_or_default();
    let Some(document) = parse_optional(&text, "numbering")? else {
        return Ok(Numbering::default());
    };
    let mut numbering = Numbering::default();
    for node in document.root_element().children().filter(Node::is_element) {
        if is_element(node, W_NS, "abstractNum") {
            let Some(abstract_id) = w_attr(node, "abstractNumId").and_then(parse_u32) else {
                continue;
            };
            let levels = node
                .children()
                .filter(|child| is_element(*child, W_NS, "lvl"))
                .filter_map(|level| {
                    let ilvl = w_attr(level, "ilvl").and_then(parse_u32)?;
                    let format = child_val(level, "numFmt")?.trim();
                    (!format.is_empty()).then(|| (ilvl, format.to_owned()))
                })
                .collect();
            numbering.abstracts.insert(abstract_id, levels);
        } else if is_element(node, W_NS, "num") {
            let num_id = w_attr(node, "numId").and_then(parse_u32);
            let abstract_id = child_val(node, "numAbstractId")
                .or_else(|| child_val(node, "abstractNumId"))
                .and_then(parse_u32);
            if let (Some(num_id), Some(abstract_id)) = (num_id, abstract_id) {
                numbering.nums.insert(num_id, abstract_id);
            }
        }
    }
    Ok(numbering)
}
fn paragraph_layout(p: Node<'_, '_>, styles: &Styles, warnings: &mut Warnings) -> Layout {
    let ppr = direct_child(p, W_NS, "pPr");
    let style_id = ppr
        .and_then(|ppr| child_val(ppr, "pStyle"))
        .filter(|id| !id.is_empty());
    let style = style_id.and_then(|id| styles.get(id));
    if style_id.is_some() && style.is_none() {
        warnings.insert(WarningCode::Style);
    }
    let outline = ppr
        .and_then(outline_from)
        .or(style.and_then(|style| style.outline))
        .or_else(|| style_id.and_then(heading_level_from_style))
        .or_else(|| {
            style
                .and_then(|style| style.name.as_deref())
                .and_then(heading_level_from_style)
        });
    let heading = outline.filter(|&level| level != 0).map(|level| level.min(6));
    let num_pr = ppr
        .and_then(num_pr_choice)
        .unwrap_or(style.and_then(|style| style.num_pr));
    (heading, num_pr)
}
fn outline_from(ppr: Node<'_, '_>) -> Option<usize> {
    let value = child_val(ppr, "outlineLvl").and_then(parse_u32)?;
    Some(match value {
        0..=8 => value as usize + 1,
        9 => 0,
        _ => return None,
    })
}
fn num_pr_choice(ppr: Node<'_, '_>) -> Option<Option<NumPrSpec>> {
    let num_pr = direct_child(ppr, W_NS, "numPr")?;
    let num_id = child_val(num_pr, "numId")
        .and_then(parse_u32)
        .filter(|&id| id != 0);
    let ilvl = child_val(num_pr, "ilvl").and_then(parse_u32).unwrap_or(0);
    Some(num_id.map(|num_id| NumPrSpec { num_id, ilvl }))
}
fn heading_level_from_style(value: &str) -> Option<usize> {
    let normalized = value.replace(char::is_whitespace, "").to_ascii_lowercase();
    let rest = normalized.strip_prefix("heading").or_else(|| normalized.strip_prefix("标题"))?;
    match rest.as_bytes() {
        &[digit @ b'1'..=b'9'] => Some((digit - b'0') as usize),
        _ => None,
    }
}
fn list_kind(spec: NumPrSpec, numbering: &Numbering, warnings: &mut Warnings) -> Option<bool> {
    let format = numbering
        .nums
        .get(&spec.num_id)
        .and_then(|id| numbering.abstracts.get(id))
        .and_then(|levels| levels.get(&spec.ilvl));
    let Some(format) = format else {
        warnings.insert(WarningCode::Numbering);
        return Some(false);
    };
    (!format.eq_ignore_ascii_case("none")).then_some(!format.eq_ignore_ascii_case("bullet"))
}
fn is_w(node: &Node<'_, '_>) -> bool {
    node.is_element() && node.tag_name().namespace() == Some(W_NS)
}
fn run_style(run: Node<'_, '_>) -> InlineStyle {
    let Some(rpr) = direct_child(run, W_NS, "rPr") else {
        return InlineStyle::PLAIN;
    };
    let on = |name| direct_child(rpr, W_NS, name).is_some_and(property_on);
    InlineStyle::new(on("b"), on("i"))
}
fn property_on(element: Node<'_, '_>) -> bool {
    let value = w_attr(element, "val").unwrap_or("").trim();
    !(value.eq_ignore_ascii_case("0")
        || value.eq_ignore_ascii_case("false")
        || value.eq_ignore_ascii_case("off"))
}
fn element_text(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|descendant| descendant.text())
        .collect()
}
fn grid_span(cell: Node<'_, '_>) -> Res<u64> {
    let value = direct_child(cell, W_NS, "tcPr")
        .and_then(|props| direct_child(props, W_NS, "gridSpan"))
        .and_then(|span| w_attr(span, "val"))
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let Some(value) = value else {
        return Ok(1);
    };
    match value.parse::<u64>() {
        Ok(span) => Ok(span.max(1)),
        Err(_) if value.bytes().all(|byte| byte.is_ascii_digit()) => {
            Err(FailureCode::Limit)
        }
        Err(_) => Ok(1),
    }
}
fn is_vmerge_continuation(cell: Node<'_, '_>) -> bool {
    direct_child(cell, W_NS, "tcPr")
        .and_then(|props| direct_child(props, W_NS, "vMerge"))
        .is_some_and(|merge| {
            !w_attr(merge, "val").is_some_and(|value| value.trim().eq_ignore_ascii_case("restart"))
        })
}
fn w_attr<'a, 'input: 'a>(node: Node<'a, 'input>, name: &str) -> Option<&'a str> {
    node.attribute((W_NS, name)).or_else(|| node.attribute(name))
}
fn child_val<'a, 'input: 'a>(parent: Node<'a, 'input>, name: &str) -> Option<&'a str> {
    direct_child(parent, W_NS, name).and_then(|child| w_attr(child, "val"))
}
fn parse_u32(value: &str) -> Option<u32> {
    value.trim().parse::<u32>().ok()
}
fn read_optional(package: &mut OoxmlPackage, path: &str) -> Res<Option<String>> {
    match package.read_part_text(path) {
        Err(OoxmlError::Limit) => Err(FailureCode::Limit),
        value => Ok(value.ok()),
    }
}
fn parse_optional<'a>(text: &'a str, root: &str) -> Res<Option<Document<'a>>> {
    match parse_xml(text) {
        Ok(document) if is_element(document.root_element(), W_NS, root) => Ok(Some(document)),
        Err(OoxmlError::Limit) => Err(FailureCode::Limit),
        _ => Ok(None),
    }
}
