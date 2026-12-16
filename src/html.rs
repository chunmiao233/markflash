use scraper::{ElementRef, Html};
use crate::encoding::decode_text;
use crate::limits::{MAX_INPUT_BYTES, MAX_RECURSION_DEPTH};
use crate::markdown::{
    encode_locator_value, language_from_code_class, render_code_block, render_inline_code,
    render_inlines, InlineRun, InlineStyle, Inlines,
};
use crate::model::{ConversionResult, Converted, FailureCode, WarningCode, Warnings};
type Elem<'a> = ElementRef<'a>;
type Res = Result<(), FailureCode>;
type ResT<T> = Result<T, FailureCode>;
type Fmt<'a> = (InlineStyle, Option<&'a str>);
type Found<'a> = Option<(Elem<'a>, usize)>;
const MAX_MARKDOWN: usize = 64 * 1024 * 1024;
const EXCLUDED: &str = "head nav header footer aside script style noscript template form iframe svg canvas";
const BLOCKS: &str = "address article blockquote caption center dd details dialog dir div dl dt fieldset figcaption figure h1 h2 h3 h4 h5 h6 hgroup hr legend li main menu p pre search section summary table tbody td tfoot th thead tr ul ol";
const FLOW: u8 = 0;
const HEAD_INLINE: u8 = 1;
const ITEM: u8 = 2;
const PLAIN_MODE: u8 = 3;
const PLAIN_FMT: Fmt<'static> = (InlineStyle::PLAIN, None);
fn next_depth(depth: usize) -> ResT<usize> {
    (depth < MAX_RECURSION_DEPTH).then_some(depth + 1).ok_or(FailureCode::Limit)
}
fn is_html_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{000C}')
}
fn has_tag(name: &str, tags: &str) -> bool {
    tags.split_ascii_whitespace().any(|tag| tag == name)
}
fn visible(element: &Elem<'_>) -> bool {
    let v = element.value();
    !has_tag(v.name(), EXCLUDED)
        && v.attr("hidden").is_none()
        && !v.attr("aria-hidden").is_some_and(|x| x.trim().eq_ignore_ascii_case("true"))
        && !v.attr("role").is_some_and(|x| {
            x.split_ascii_whitespace()
                .any(|r| r.eq_ignore_ascii_case("navigation"))
        })
}
fn fold_html_spaces(text: &str, mut last_space: bool) -> (String, bool) {
    let mut out = String::new();
    for ch in text.chars() {
        let space = is_html_space(ch);
        if !space || !last_space {
            out.push(if space { ' ' } else { ch });
        }
        last_space = space;
    }
    (out, last_space)
}
#[derive(Default)]
struct InlineBuffer {
    runs: Inlines,
    codes: Vec<String>,
    last_space: bool,
}
impl InlineBuffer {
    fn push_text(&mut self, text: &str, style: InlineStyle, link: Option<&str>) {
        let (segment, last_space) = fold_html_spaces(text, self.last_space);
        self.last_space = last_space;
        if !segment.is_empty() {
            self.runs.push(InlineRun { text: segment, style, link: link.map(str::to_owned) });
        }
    }
    fn push_break(&mut self, style: InlineStyle, link: Option<&str>) {
        self.runs.push(InlineRun { text: "\n".to_owned(), style, link: link.map(str::to_owned) });
        self.last_space = false;
    }
    fn push_code(&mut self, content: &str, style: InlineStyle, link: Option<&str>) -> Res {
        if content.is_empty() {
            return Ok(());
        }
        let code = render_inline_code(content).map_err(|_| FailureCode::Limit)?;
        let token = format!("\0{}\0", self.codes.len());
        self.runs.push(InlineRun { text: token, style, link: link.map(str::to_owned) });
        self.codes.push(code);
        self.last_space = false;
        Ok(())
    }
    fn finish(&mut self) -> ResT<String> {
        let runs = std::mem::take(&mut self.runs);
        let codes = std::mem::take(&mut self.codes);
        self.last_space = false;
        let mut out = render_inlines(&runs).map_err(|_| FailureCode::Limit)?;
        for (i, code) in codes.iter().enumerate() {
            out = out.replace(&format!("\0{i}\0"), code);
            if out.len() > MAX_MARKDOWN {
                return Err(FailureCode::Limit);
            }
        }
        if out.as_bytes().contains(&0) {
            return Err(FailureCode::Internal);
        }
        Ok(out)
    }
}
#[derive(Default)]
struct Ctx {
    mode: u8,
    inline: InlineBuffer,
    out: String,
    blocks: usize,
    prefix: Option<String>,
    fragments: String,
    attachments: String,
    collapse: bool,
    cell: bool,
}
impl Ctx {
    fn push(&mut self, block: String) -> Res {
        if block.is_empty() {
            return Ok(());
        }
        let sep = if self.blocks > 0 { "\n\n" } else { "" };
        let comment = self
            .prefix
            .as_ref()
            .map_or_else(String::new, |p| format!("{p}{} -->\n", self.blocks + 1));
        if self.out.len() + sep.len() + comment.len() + block.len() > MAX_MARKDOWN {
            return Err(FailureCode::Limit);
        }
        self.out.push_str(sep);
        self.out.push_str(&comment);
        self.out.push_str(&block);
        self.blocks += 1;
        Ok(())
    }
    fn flush(&mut self) -> Res {
        let fragment = self.inline.finish()?;
        if self.mode != ITEM {
            return self.push(fragment);
        }
        if !fragment.is_empty() {
            self.fragments.push_str(if self.fragments.is_empty() { "" } else { "<br>" });
            self.fragments.push_str(&fragment);
        }
        Ok(())
    }
    fn block(&mut self, block: Option<String>) -> Res {
        self.flush()?;
        let Some(block) = block else {
            return Ok(());
        };
        if self.mode != ITEM {
            return self.push(block);
        }
        self.attachments.push_str("\n    ");
        self.attachments.push_str(&block.replace('\n', "\n    "));
        Ok(())
    }
}
fn find_tag<'a>(element: Elem<'a>, tag: &str, depth: usize) -> ResT<Found<'a>> {
    if !visible(&element) {
        return Ok(None);
    }
    if depth > MAX_RECURSION_DEPTH {
        return Err(FailureCode::Limit);
    }
    if element.value().name() == tag {
        return Ok(Some((element, depth)));
    }
    for child in element.children().filter_map(ElementRef::wrap) {
        if let Some(found) = find_tag(child, tag, depth + 1)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}
fn walk(parent: Elem<'_>, ctx: &mut Ctx, fmt: Fmt<'_>, depth: usize) -> Res {
    for child in parent.children() {
        if let Some(text) = child.value().as_text() {
            if ctx.mode == PLAIN_MODE {
                ctx.out.push_str(text);
            } else {
                ctx.inline.push_text(text, fmt.0, fmt.1);
            }
            continue;
        }
        let Some(element) = ElementRef::wrap(child) else {
            continue;
        };
        if !visible(&element) {
            continue;
        }
        let child_depth = next_depth(depth)?;
        let tag = element.value().name();
        if tag == "br" {
            match ctx.mode {
                PLAIN_MODE if ctx.cell => ctx.out.push_str("\0n"),
                PLAIN_MODE if ctx.collapse => ctx.out.push(' '),
                PLAIN_MODE => ctx.out.push('\n'),
                _ => ctx.inline.push_break(fmt.0, fmt.1),
            }
            continue;
        }
        if ctx.mode == PLAIN_MODE {
            let block = ctx.cell && tag != "table" && has_tag(tag, BLOCKS);
            ctx.out.push_str(if block { "\0b" } else { "" });
            if !ctx.cell || tag != "table" {
                walk(element, ctx, fmt, child_depth)?;
            }
            ctx.out.push_str(if block { "\0b" } else { "" });
            continue;
        }
        let next = match tag {
            "strong" | "b" => Some((InlineStyle::new(true, fmt.0.italic), fmt.1)),
            "em" | "i" => Some((InlineStyle::new(fmt.0.bold, true), fmt.1)),
            "a" => Some((fmt.0, element.value().attr("href").or(fmt.1))),
            _ => None,
        };
        if let Some(next) = next {
            walk(element, ctx, next, child_depth)?;
            continue;
        }
        let heading = ctx.mode == FLOW
            && matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
        match tag {
            "code" => {
                let content = gather_text(element, child_depth, true)?;
                ctx.inline.push_code(&content, fmt.0, fmt.1)?;
            }
            _ if ctx.mode == HEAD_INLINE => walk(element, ctx, fmt, child_depth)?,
            _ => match tag {
                "ul" | "ol" => ctx.block(render_list(element, tag == "ol", fmt, child_depth)?)?,
                "table" => ctx.block(render_table(element, child_depth)?)?,
                "pre" => ctx.block(render_pre(element, child_depth)?)?,
                _ if heading => {
                    let level = tag.as_bytes()[1] - b'0';
                    let mut head = Ctx { mode: HEAD_INLINE, ..Ctx::default() };
                    walk(element, &mut head, fmt, child_depth)?;
                    let content = head.inline.finish()?;
                    ctx.block(
                        (!content.is_empty())
                            .then(|| format!("{} {content}", "#".repeat(level as usize))),
                    )?;
                }
                _ if has_tag(tag, BLOCKS) => {
                    ctx.flush()?;
                    walk(element, ctx, fmt, child_depth)?;
                    ctx.flush()?;
                }
                _ => walk(element, ctx, fmt, child_depth)?,
            },
        }
    }
    Ok(())
}
fn render_candidate(root: Elem<'_>, depth: usize, prefix: Option<String>) -> ResT<String> {
    let mut ctx = Ctx { prefix, ..Ctx::default() };
    walk(root, &mut ctx, PLAIN_FMT, depth)?;
    ctx.flush()?;
    if ctx.out.is_empty() {
        return Ok(ctx.out);
    }
    if ctx.out.len() >= MAX_MARKDOWN {
        return Err(FailureCode::Limit);
    }
    ctx.out.push('\n');
    Ok(ctx.out)
}
fn gather_text(e: Elem<'_>, depth: usize, collapse: bool) -> ResT<String> {
    let mut ctx = Ctx { mode: PLAIN_MODE, collapse, ..Ctx::default() };
    walk(e, &mut ctx, PLAIN_FMT, depth)?;
    Ok(if collapse { collapse_ws(&ctx.out) } else { ctx.out })
}
fn collapse_ws(text: &str) -> String {
    fold_html_spaces(text, false).0
}
fn cell_markdown(raw: &str) -> String {
    let mut out = String::new();
    let mut pending = false;
    let mut explicit = false;
    for (i, chunk) in raw.split('\0').enumerate() {
        let (marker, text) = chunk.split_at((i > 0) as usize);
        if marker == "n" {
            if pending {
                out.push_str("<br>");
            }
            pending = false;
            out.push_str("<br>");
            explicit = true;
        } else if marker == "b" && !out.is_empty() && !explicit {
            pending = true;
        }
        let folded = collapse_ws(text);
        let part = folded.trim_matches(is_html_space);
        if !part.is_empty() {
            if pending {
                out.push_str("<br>");
            }
            pending = false;
            for ch in part.chars() {
                match ch {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    '|' => out.push_str("\\|"),
                    '\\' | '`' | '*' | '_' | '[' | ']' => out.extend(['\\', ch]),
                    _ => out.push(ch),
                }
            }
            explicit = false;
        }
    }
    out
}
fn render_pre(e: Elem<'_>, depth: usize) -> ResT<Option<String>> {
    let lang = e
        .children()
        .filter_map(ElementRef::wrap)
        .find(|c| c.value().name() == "code" && visible(c))
        .and_then(|c| c.value().attr("class"))
        .and_then(language_from_code_class);
    let content = gather_text(e, depth, false)?;
    if content.is_empty() {
        return Ok(None);
    }
    render_code_block(&content, lang)
        .map(Some)
        .map_err(|_| FailureCode::Limit)
}
fn render_list(e: Elem<'_>, ordered: bool, fmt: Fmt<'_>, depth: usize) -> ResT<Option<String>> {
    let mut items = Vec::new();
    let marker = if ordered { "1. " } else { "- " };
    for item in e.children().filter_map(ElementRef::wrap).filter(|i| i.value().name() == "li" && visible(i)) {
        let mut ctx = Ctx { mode: ITEM, ..Ctx::default() };
        walk(item, &mut ctx, fmt, next_depth(depth)?)?;
        ctx.flush()?;
        items.push(format!("{marker}{}{}", ctx.fragments, ctx.attachments));
    }
    Ok((!items.is_empty()).then(|| items.join("\n")))
}
fn collect_rows(e: Elem<'_>, depth: usize, rows: &mut Vec<Vec<String>>, cols: &mut usize) -> Res {
    for child in e.children().filter_map(ElementRef::wrap).filter(visible) {
        let child_depth = next_depth(depth)?;
        let tag = child.value().name();
        if tag != "tr" {
            if tag != "table" {
                collect_rows(child, child_depth, rows, cols)?;
            }
            continue;
        }
        let mut cells = Vec::new();
        for cell in child
            .children()
            .filter_map(ElementRef::wrap)
            .filter(|c| matches!(c.value().name(), "td" | "th") && visible(c))
        {
            let mut ctx = Ctx { mode: PLAIN_MODE, cell: true, ..Ctx::default() };
            walk(cell, &mut ctx, PLAIN_FMT, next_depth(child_depth)?)?;
            cells.push(cell_markdown(&ctx.out));
        }
        if !cells.is_empty() {
            *cols = (*cols).max(cells.len());
            rows.push(cells);
        }
    }
    Ok(())
}
fn write_row(out: &mut String, cells: &[String]) {
    out.push('|');
    for cell in cells {
        out.push(' ');
        out.push_str(cell);
        out.push_str(" |");
    }
}
fn render_table(e: Elem<'_>, depth: usize) -> ResT<Option<String>> {
    let (mut rows, mut cols) = (Vec::new(), 0);
    collect_rows(e, depth, &mut rows, &mut cols)?;
    if rows.is_empty() || cols == 0 {
        return Ok(None);
    }
    for row in &mut rows {
        row.resize(cols, String::new());
    }
    let mut block = String::new();
    write_row(&mut block, &rows[0]);
    block.push_str("\n|");
    block.push_str(&" --- |".repeat(cols));
    for row in rows.iter().skip(1) {
        block.push('\n');
        write_row(&mut block, row);
    }
    Ok(Some(block))
}
pub fn convert_html(input: &[u8], file_label: &str, include_source: bool) -> ConversionResult {
    if u64::try_from(input.len()).map_err(|_| FailureCode::Limit)? > MAX_INPUT_BYTES {
        return Err(FailureCode::Limit);
    }
    let text = decode_text(input).map_err(|_| FailureCode::Encoding)?;
    let html = Html::parse_document(&text);
    let root = html.root_element();
    let body = root
        .children()
        .filter_map(ElementRef::wrap)
        .find(|e| e.value().name() == "body")
        .ok_or(FailureCode::InvalidHtml)?;
    let encoded = encode_locator_value(file_label).map_err(|_| FailureCode::Limit)?;
    let prefix = |name: &str| {
        include_source.then(|| format!("<!-- mf file={encoded} root={name} block="))
    };
    let mut chosen = String::new();
    for name in ["main", "article"] {
        if let Some((element, depth)) = find_tag(root, name, 1)? {
            chosen = render_candidate(element, depth, prefix(name))?;
            if !chosen.is_empty() {
                break;
            }
        }
    }
    if chosen.is_empty() && visible(&root) && visible(&body) {
        chosen = render_candidate(body, 2, prefix("body"))?;
    }
    let mut warnings = Warnings::new();
    if chosen.is_empty() {
        warnings.insert(WarningCode::Empty);
    }
    Ok(Converted::new(chosen, warnings))
}
pub fn convert(input: &[u8], file_label: &str, include_source: bool) -> ConversionResult {
    convert_html(input, file_label, include_source)
}
