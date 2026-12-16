use crate::limits::{check_markdown_len, Depth, LimitExceeded, LimitResult};
use crate::model::{Converted, WarningCode, Warnings};
#[rustfmt::skip]
macro_rules! markdown_impl {
    () => {
        fn limited(out: String) -> LimitResult<String> {
            check_markdown_len(out.len())?;
            Ok(out)
        }
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        pub struct InlineStyle {
            pub bold: bool,
            pub italic: bool,
        }
        impl InlineStyle {
            pub const PLAIN: Self = Self::new(false, false);
            pub const BOLD: Self = Self::new(true, false);
            pub const ITALIC: Self = Self::new(false, true);
            pub const BOTH: Self = Self::new(true, true);
            pub const fn new(bold: bool, italic: bool) -> Self { Self { bold, italic } }
        }
        #[derive(Debug, Clone, PartialEq, Eq, Default)]
        pub struct InlineRun {
            pub text: String,
            pub style: InlineStyle,
            pub link: Option<String>,
        }
        impl InlineRun {
            pub fn plain(text: impl Into<String>) -> Self { Self::styled(text, InlineStyle::PLAIN) }
            pub fn styled(text: impl Into<String>, style: InlineStyle) -> Self { Self { text: text.into(), style, link: None } }
            pub fn bold(text: impl Into<String>) -> Self { Self::styled(text, InlineStyle::BOLD) }
            pub fn italic(text: impl Into<String>) -> Self { Self::styled(text, InlineStyle::ITALIC) }
            pub fn bold_italic(text: impl Into<String>) -> Self { Self::styled(text, InlineStyle::BOTH) }
            pub fn line_break() -> Self { Self::plain("\n") }
            pub fn with_style(mut self, style: InlineStyle) -> Self { self.style = style; self }
            pub fn with_link(mut self, target: impl Into<String>) -> Self { self.link = Some(target.into()); self }
        }
        pub type Inlines = Vec<InlineRun>;
        type LinkTarget = (String, String);
        type Canonical = (String, InlineStyle, Option<LinkTarget>);
        fn target_scheme_allowed(target: &str) -> bool {
            let Some((scheme, _)) = target.split_once(':') else { return true; };
            if !matches!(scheme.as_bytes().first(), Some(b) if b.is_ascii_alphabetic()) { return true; }
            if !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) { return true; }
            ["http", "https", "mailto"].iter().any(|s| scheme.eq_ignore_ascii_case(s))
        }
        fn normalize_link(raw: &str) -> Option<LinkTarget> {
            let trimmed = raw.trim();
            if trimmed.is_empty() || raw.chars().any(char::is_control) || !target_scheme_allowed(trimmed) { return None; }
            let mut encoded = String::new();
            for ch in trimmed.chars() {
                if let Some((_, code)) = [(' ',"%20"),('(',"%28"),(')',"%29"),('<',"%3C"),('>',"%3E"),('|',"%7C")].iter().find(|(c,_)| *c == ch) {
                    encoded.push_str(code);
                } else {
                    encoded.push(ch);
                }
            }
            Some((trimmed.to_owned(), encoded))
        }
        fn escape_into(out: &mut String, text: &str, at_start: &mut bool) {
            let mut chars = text.chars().peekable();
            while let Some(ch) = chars.next() {
                if matches!(ch, '\r' | '\n') {
                    let _ = ch == '\r' && chars.next_if_eq(&'\n').is_some();
                    out.push_str("<br>");
                    *at_start = true;
                    continue;
                }
                if *at_start && matches!(ch, '#' | '-' | '+') {
                    out.extend(['\\', ch]);
                    *at_start = false;
                    continue;
                }
                if *at_start && ch.is_ascii_digit() {
                    let mut look = chars.clone();
                    while matches!(look.peek(), Some(next) if next.is_ascii_digit()) { look.next(); }
                    if matches!(look.peek(), Some(next) if *next == '.' || *next == ')') {
                        out.push(ch);
                        while let Some(next) = chars.next_if(|c| c.is_ascii_digit()) { out.push(next); }
                        out.extend(['\\', chars.next().unwrap_or('\0')]);
                        *at_start = false;
                        continue;
                    }
                }
                match ch {
                    '\\' | '`' | '*' | '_' | '[' | ']' => { out.push('\\'); out.push(ch); }
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    _ => out.push(ch),
                }
                *at_start = false;
            }
        }
        fn escape_text_inner(text: &str) -> String {
            let mut out = String::new();
            let mut at = true;
            escape_into(&mut out, text, &mut at);
            out
        }
        pub fn escape_text(text: &str) -> LimitResult<String> { limited(escape_text_inner(text)) }
        fn is_edge_whitespace(ch: char) -> bool { ch.is_whitespace() && ch != '\n' && ch != '\r' }
        fn canonicalize(inlines: &[InlineRun]) -> Vec<Canonical> {
            let mut result: Vec<Canonical> = Vec::new();
            for source in inlines {
                let link = source.link.as_deref().and_then(normalize_link);
                if source.text.is_empty() && link.is_none() { continue; }
                if let Some(last) = result.last_mut().filter(|last| last.1 == source.style && last.2 == link) {
                    last.0.push_str(&source.text);
                    continue;
                }
                result.push((source.text.clone(), source.style, link));
            }
            result
        }
        fn trim_paragraph_edges(runs: &mut Vec<Canonical>) {
            while let Some(first) = runs.first_mut() {
                first.0 = first.0.trim_start_matches(is_edge_whitespace).to_owned();
                if !first.0.is_empty() || first.2.is_some() { break; }
                runs.remove(0);
            }
            while let Some(last) = runs.last_mut() {
                last.0 = last.0.trim_end_matches(is_edge_whitespace).to_owned();
                if !last.0.is_empty() || last.2.is_some() { break; }
                runs.pop();
            }
        }
        fn render_styled(out: &mut String, text: &str, style: InlineStyle, at: &mut bool) {
            if style == InlineStyle::PLAIN { return escape_into(out, text, at); }
            let start = text.len() - text.trim_start_matches(is_edge_whitespace).len();
            let end = text.trim_end_matches(is_edge_whitespace).len();
            if start >= end { return escape_into(out, text, at); }
            escape_into(out, &text[..start], at);
            let marker = if style.bold && style.italic { "***" } else if style.bold { "**" } else { "*" };
            out.push_str(marker);
            escape_into(out, &text[start..end], at);
            out.push_str(marker);
            escape_into(out, &text[end..], at);
        }
        fn render_inlines_text(inlines: &[InlineRun]) -> String {
            let mut runs = canonicalize(inlines);
            trim_paragraph_edges(&mut runs);
            let mut out = String::new();
            let mut at = true;
            let mut index = 0;
            while index < runs.len() {
                let end = runs[index..].iter().skip(1).position(|run| run.2 != runs[index].2).map_or(runs.len(), |offset| index + offset + 1);
                if let Some((raw, encoded)) = &runs[index].2 {
                    let has_text = runs[index..end].iter().any(|run| run.0.chars().any(|ch| !ch.is_whitespace()));
                    out.push('[');
                    if has_text {
                        for (text, style, _) in &runs[index..end] { render_styled(&mut out, text, *style, &mut at); }
                    } else {
                        escape_into(&mut out, raw, &mut at);
                    }
                    out.push_str(&format!("]({encoded})"));
                } else {
                    for (text, style, _) in &runs[index..end] { render_styled(&mut out, text, *style, &mut at); }
                }
                index = end;
            }
            out
        }
        pub fn render_inlines(inlines: &[InlineRun]) -> LimitResult<String> { limited(render_inlines_text(inlines)) }
        pub fn render_paragraph(inlines: &[InlineRun]) -> LimitResult<String> { render_inlines(inlines) }
        pub fn render_plain_paragraph(text: &str) -> LimitResult<String> { render_inlines(&[InlineRun::plain(text)]) }
        fn push_single_line(out: &mut String, text: &str, escape_pipe: bool) {
            let mut chars = text.chars().peekable();
            while let Some(ch) = chars.next() {
                match ch {
                    '\r' => {
                        let _ = chars.next_if_eq(&'\n');
                        out.push_str("<br>");
                    }
                    '\n' => out.push_str("<br>"),
                    '|' if escape_pipe => out.push_str("\\|"),
                    _ => out.push(ch),
                }
            }
        }
        fn write_table_row(out: &mut String, row: &[String], columns: usize) {
            out.push('|');
            let mut written = 0;
            for cell in row.iter().take(columns) {
                out.push_str(&format!(" {cell} |"));
                written += 1;
            }
            for _ in written..columns { out.push_str("  |"); }
        }
        fn render_table(rows: &[Vec<String>]) -> String {
            let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
            if columns == 0 { return String::new(); }
            let mut out = String::new();
            write_table_row(&mut out, &rows[0], columns);
            out.push('\n');
            out.push('|');
            for _ in 0..columns { out.push_str(" --- |"); }
            for row in rows.iter().skip(1) {
                out.push('\n');
                write_table_row(&mut out, row, columns);
            }
            out
        }
        fn map_table<S, F: Fn(&S) -> String>(rows: &[Vec<S>], render: F) -> Vec<Vec<String>> {
            rows.iter().map(|row| row.iter().map(&render).collect()).collect()
        }
        pub fn render_table_from_markdown(rows: &[Vec<String>]) -> LimitResult<String> { limited(render_table(rows)) }
        pub fn render_table_from_plain(rows: &[Vec<String>]) -> LimitResult<String> { limited(render_table(&map_table(rows, |cell| escape_text_inner(cell.as_str())))) }
        pub fn render_table_from_inlines(rows: &[Vec<Inlines>]) -> LimitResult<String> { limited(render_table(&map_table(rows, |cell| render_inlines_text(cell.as_slice())))) }
        #[derive(Debug, Clone, PartialEq, Eq, Default)]
        pub struct ListItem {
            pub content: String,
            pub children: Vec<ListBlock>,
        }
        impl ListItem {
            pub fn new(content: impl Into<String>) -> Self { Self { content: content.into(), children: Vec::new() } }
            pub fn with_children(mut self, children: Vec<ListBlock>) -> Self { self.children = children; self }
        }
        #[derive(Debug, Clone, PartialEq, Eq, Default)]
        pub struct ListBlock {
            pub ordered: bool,
            pub items: Vec<ListItem>,
        }
        impl ListBlock {
            pub fn new(ordered: bool) -> Self { Self { ordered, items: Vec::new() } }
            pub fn add_item(&mut self, item: ListItem) { self.items.push(item); }
        }
        fn append_list_lines(out: &mut String, block: &ListBlock, level: usize, depth: Depth, first_line: &mut bool) -> LimitResult<()> {
            let next_depth = depth.descend()?;
            let indent = level.checked_mul(4).ok_or(LimitExceeded)?;
            let marker = if block.ordered { "1. " } else { "- " };
            let child_level = level.checked_add(1).ok_or(LimitExceeded)?;
            for item in &block.items {
                if !*first_line { out.push('\n'); }
                out.push_str(&" ".repeat(indent));
                out.push_str(marker);
                push_single_line(out, &item.content, false);
                *first_line = false;
                for child in &item.children { append_list_lines(out, child, child_level, next_depth, first_line)?; }
            }
            Ok(())
        }
        pub fn render_list(block: &ListBlock) -> LimitResult<String> {
            if block.items.is_empty() { return Ok(String::new()); }
            let mut out = String::new();
            let mut first = true;
            append_list_lines(&mut out, block, 0, Depth::new(), &mut first)?;
            limited(out)
        }
        fn longest_backtick_run(text: &str) -> usize { text.split(|ch| ch != '`').map(str::len).max().unwrap_or(0) }
        pub fn is_valid_code_language(language: &str) -> bool { !language.is_empty() && language.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-')) }
        pub fn language_from_code_class(class_attr: &str) -> Option<&str> { class_attr.split_ascii_whitespace().find_map(|t| t.strip_prefix("language-")).filter(|l| is_valid_code_language(*l)) }
        pub fn render_code_block(code: &str, language: Option<&str>) -> LimitResult<String> {
            let ticks = "`".repeat(longest_backtick_run(code).saturating_add(1).max(3));
            let normalized = code.replace("\r\n", "\n").replace('\r', "\n");
            let mut out = format!("{ticks}{}\n", language.filter(|v| is_valid_code_language(*v)).unwrap_or(""));
            out.push_str(&normalized);
            if !normalized.is_empty() && !normalized.ends_with('\n') { out.push('\n'); }
            out.push_str(&ticks);
            limited(out)
        }
        pub fn render_inline_code(content: &str) -> LimitResult<String> {
            if content.is_empty() { return Ok(String::new()); }
            let ticks = "`".repeat(longest_backtick_run(content).saturating_add(1));
            let pad = if content.starts_with('`') || content.ends_with('`') { " " } else { "" };
            limited(format!("{ticks}{pad}{content}{pad}{ticks}"))
        }
        pub fn encode_locator_value(value: &str) -> LimitResult<String> {
            let out: String = value
                .bytes()
                .map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/') { char::from(b).to_string() } else { format!("%{b:02X}") })
                .collect();
            limited(out)
        }
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum HtmlRoot { Main, Article, Body }
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Locator<'a> {
            DocxParagraph { file: &'a str, start: usize, end: Option<usize> },
            DocxTable { file: &'a str, table: usize },
            Xlsx { file: &'a str, sheet: &'a str, range: Option<&'a str> },
            PptxSlide { file: &'a str, slide: usize },
            PptxNotes { file: &'a str, slide: usize },
            Html { file: &'a str, root: HtmlRoot, block: usize },
            Csv { file: &'a str, start: usize, end: usize },
        }
        pub fn render_source_comment(locator: &Locator<'_>) -> LimitResult<String> {
            let (file, tail) = match *locator {
                Locator::DocxParagraph { file, start, end } => (file, match end { Some(end) if end != start => format!(" p={start}:{end}"), _ => format!(" p={start}") }),
                Locator::DocxTable { file, table } => (file, format!(" table={table}")),
                Locator::Xlsx { file, sheet, range } => (file, format!(" sheet={} range={}", encode_locator_value(sheet)?, range.filter(|v| !v.is_empty()).unwrap_or("empty"))),
                Locator::PptxSlide { file, slide } => (file, format!(" slide={slide}")),
                Locator::PptxNotes { file, slide } => (file, format!(" slide={slide} part=notes")),
                Locator::Html { file, root, block } => (file, format!(" root={} block={block}", match root { HtmlRoot::Main => "main", HtmlRoot::Article => "article", HtmlRoot::Body => "body" })),
                Locator::Csv { file, start, end } => (file, format!(" records={start}:{end}")),
            };
            limited(format!("<!-- mf file={}{} -->", encode_locator_value(file)?, tail))
        }
        #[derive(Debug, Default)]
        pub struct MarkdownDocument {
            blocks: Vec<String>,
            warnings: Warnings,
            joined_len: usize,
        }
        impl MarkdownDocument {
            pub fn new() -> Self { Self::default() }
            pub fn add_warning(&mut self, warning: WarningCode) { self.warnings.insert(warning); }
            pub fn is_empty(&self) -> bool { self.blocks.is_empty() }
            pub fn push_block(&mut self, block: impl Into<String>) -> LimitResult<()> {
                let mut block = block.into();
                block.truncate(block.trim_end_matches('\n').len());
                if block.is_empty() { return Ok(()); }
                let separator = if self.blocks.is_empty() { 0 } else { 2 };
                let total = self.joined_len.checked_add(separator).and_then(|n| n.checked_add(block.len())).ok_or(LimitExceeded)?;
                check_markdown_len(total.checked_add(1).ok_or(LimitExceeded)?)?;
                self.joined_len = total;
                self.blocks.push(block);
                Ok(())
            }
            pub fn push_located(&mut self, comment: Option<&str>, content: &str) -> LimitResult<()> {
                if content.is_empty() { return Ok(()); }
                let Some(comment) = comment.filter(|v| !v.is_empty()) else { return self.push_block(content); };
                self.push_block(format!("{comment}\n{content}"))
            }
            pub fn finish(mut self) -> LimitResult<Converted> {
                if self.blocks.is_empty() {
                    self.warnings.insert(WarningCode::Empty);
                    return Ok(Converted::new(String::new(), self.warnings));
                }
                let mut output = self.blocks.join("\n\n");
                output.push('\n');
                Ok(Converted::new(output, self.warnings))
            }
        }
    };
}
markdown_impl!();
