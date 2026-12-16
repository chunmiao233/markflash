mod common;

use std::fs;
use std::path::Path;

use common::*;

const BRIEF: &str = "brief.docx";

#[test]
fn numbering_fallback_warns_and_preserves_content() {
    let work = temp_workspace();
    let dst = work.join(BRIEF);
    derive_docx_missing_numbering(&fixture_path(BRIEF), &dst);

    let run = run_single(work.path(), BRIEF, &[]);
    run.assert_code(0);
    assert_diag(&run, "WARN NUMBERING brief.docx");
    assert_summary(&run, "summary total=1 ok=1 warned=1 skipped=0 failed=0");

    let output = run.stdout_utf8();
    assert!(output.contains("# 周报"), "{output}");
    assert!(output.contains("## 进展"), "{output}");
    assert!(
        output.contains("<!-- mf file=brief.docx table=1 -->"),
        "{output}"
    );

    let bullets = output.lines().filter(|line| line.starts_with("- ")).count();
    assert_eq!(
        bullets, 4,
        "all list items should degrade to bullets:\n{output}"
    );
    assert!(
        !output.lines().any(|line| line.starts_with("1. ")),
        "ordered numbering should be gone:\n{output}"
    );
}

#[test]
fn broken_hyperlink_warns_and_keeps_display_text() {
    let work = temp_workspace();
    let dst = work.join(BRIEF);

    transform_zip_part(
        &fixture_path(BRIEF),
        &dst,
        "word/_rels/document.xml.rels",
        |bytes| {
            let (text, encoding) = decode_text(bytes);
            let edited = remove_hyperlink_relationships(&text);
            encode_text(&edited, encoding)
        },
    );

    let run = run_single(work.path(), BRIEF, &[]);
    run.assert_code(0);
    assert_diag(&run, "WARN LINK brief.docx");
    assert_summary(&run, "summary total=1 ok=1 warned=1 skipped=0 failed=0");

    let output = run.stdout_utf8();
    assert!(output.contains("详情"), "{output}");
    assert!(output.contains("完成"), "{output}");
    assert!(output.contains("复核"), "{output}");
    assert!(
        !output.contains("[详情]("),
        "broken hyperlink should only retain display text:\n{output}"
    );
    assert!(
        !output.contains("https://example.org/"),
        "broken hyperlink target must not be emitted:\n{output}"
    );
}

#[test]
fn empty_paragraphs_increment_source_locations() {
    let work = temp_workspace();
    let dst = work.join(BRIEF);

    transform_zip_part(
        &fixture_path(BRIEF),
        &dst,
        "word/document.xml",
        |bytes| {
            let (text, encoding) = decode_text(bytes);
            let edited = insert_empty_paragraph_after_body(&text);
            encode_text(&edited, encoding)
        },
    );

    let run = run_single(work.path(), BRIEF, &[]);
    run.assert_code(0);
    assert_summary(&run, "summary total=1 ok=1 warned=0 skipped=0 failed=0");

    let output = run.stdout_utf8();
    assert!(
        output.starts_with("<!-- mf file=brief.docx p=2 -->\n# 周报"),
        "{output}"
    );
    assert!(
        output.contains("<!-- mf file=brief.docx p=3 -->\n## 进展"),
        "{output}"
    );
    assert!(
        output.contains("<!-- mf file=brief.docx p=4 -->"),
        "{output}"
    );
    assert!(
        output.contains("<!-- mf file=brief.docx p=5:6 -->"),
        "{output}"
    );
    assert!(
        !output
            .lines()
            .any(|line| line.ends_with(" p=1 -->")),
        "the empty paragraph must consume p=1 without emitting a block:\n{output}"
    );
    assert!(
        output.contains("<!-- mf file=brief.docx table=1 -->"),
        "{output}"
    );
}

#[test]
fn headings_and_nested_list_indentation() {
    let work = temp_workspace();

    derive_document_to(&work, BRIEF, |text| {
        let text = set_num_ilvl(&text, 1, "1");
        set_num_ilvl(&text, 3, "1")
    });

    let run = run_single(work.path(), BRIEF, &[]);
    run.assert_code(0);

    let output = run.stdout_utf8();
    assert!(
        output.lines().any(|line| line == "# 周报"),
        "missing H1 heading:\n{output}"
    );
    assert!(
        output.lines().any(|line| line == "## 进展"),
        "missing H2 heading:\n{output}"
    );

    let indented = output
        .lines()
        .filter(|line| line.starts_with("    - ") || line.starts_with("    1. "))
        .count();
    assert_eq!(
        indented, 2,
        "both second list items should be nested one level:\n{output}"
    );
    assert!(
        !output.lines().any(|line| line.starts_with("        ")),
        "nesting must not exceed one added level here:\n{output}"
    );
}

#[test]
fn table_grid_span_adds_empty_placeholder_cell() {
    let work = temp_workspace();

    derive_document_to(&work, BRIEF, |text| {
        let prefix = document_prefix(&text);
        let property = format!(
            "<{} {}=\"2\"/>",
            qname(&prefix, "gridSpan"),
            qname(&prefix, "val")
        );
        add_tc_property(&text, 0, 0, 0, &property)
    });

    let run = run_single(work.path(), BRIEF, &[]);
    run.assert_code(0);
    assert_summary(&run, "summary total=1 ok=1 warned=0 skipped=0 failed=0");

    let output = run.stdout_utf8();
    let rows = table_lines(output);
    assert!(
        rows.len() >= 3,
        "expected header, separator and data row:\n{output}"
    );
    assert_eq!(rows[1], "| --- | --- | --- |");

    let header = split_table_cells(rows[0]);
    assert_eq!(
        header.len(),
        3,
        "gridSpan must widen the rendered table:\n{output}"
    );
    assert!(
        header[1].is_empty(),
        "gridSpan placeholder cell must be empty: {header:?}\n{output}"
    );

    let second_row = split_table_cells(rows[2]);
    assert_eq!(
        second_row.len(),
        3,
        "all rows must be padded to the widest row:\n{output}"
    );
}

#[test]
fn table_vmerge_continuation_discards_cell_content() {
    let work = temp_workspace();

    derive_document_to(&work, "control.docx", |text| {
        inject_cell_marker(&text, 0, 1, 0, "MFMERGE")
    });
    let control_run = run_single(work.path(), "control.docx", &[]);
    control_run.assert_code(0);
    assert!(
        control_run.stdout_utf8().contains("MFMERGE"),
        "control conversion should retain the injected marker:\n{}",
        control_run.stdout_utf8()
    );

    derive_document_to(&work, "merged.docx", |text| {
        let text = inject_cell_marker(&text, 0, 1, 0, "MFMERGE");
        let property = vmerge_property(&text);
        add_tc_property(&text, 0, 1, 0, &property)
    });
    let run = run_single(work.path(), "merged.docx", &[]);
    run.assert_code(0);
    assert_summary(&run, "summary total=1 ok=1 warned=0 skipped=0 failed=0");

    let output = run.stdout_utf8();
    assert!(
        !output.contains("MFMERGE"),
        "vMerge continuation cell content must be discarded:\n{output}"
    );
    let rows = table_lines(output);
    assert!(rows.len() >= 3, "{output}");
    assert_eq!(
        rows[1], "| --- | --- |",
        "vMerge must not change the table width:\n{output}"
    );
    assert!(
        output.contains("<!-- mf file=merged.docx table=1 -->"),
        "{output}"
    );
}

#[test]
fn inline_image_is_ignored_without_placeholder() {
    let fixture = fixture_path(BRIEF);
    let parts = zip_part_names(&fixture);
    assert!(
        parts
            .iter()
            .any(|name| name.starts_with("word/media/") && !name.ends_with('/')),
        "fixture must contain an embedded media part: {parts:?}"
    );

    let work = temp_workspace();
    stage_brief(&work);

    let run = run_single(work.path(), BRIEF, &[]);
    run.assert_code(0);
    assert_summary(&run, "summary total=1 ok=1 warned=0 skipped=0 failed=0");

    let output = run.stdout_utf8();
    assert!(
        output.contains("<!-- mf file=brief.docx p=3 -->"),
        "{output}"
    );
    for text in ["完成", "复核", "详情"] {
        assert!(output.contains(text), "missing text {text:?}:\n{output}");
    }

    let lower = output.to_ascii_lowercase();
    for marker in [
        "![",
        "data:image",
        "word/media",
        "r:embed",
        "base64",
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".emf",
        ".wmf",
    ] {
        assert!(
            !lower.contains(marker),
            "image artifact {marker:?} leaked into output:\n{output}"
        );
    }
}

#[test]
fn missing_main_document_fails_without_output() {
    let work = temp_workspace();
    let dst = work.join(BRIEF);
    derive_docx_missing_main_document(&fixture_path(BRIEF), &dst);

    let run = run_single(work.path(), BRIEF, &["-o", "result.md"]);
    run.assert_code(1);
    run.assert_stdout_empty();

    let stderr = run.stderr_utf8();
    assert_eq!(
        stderr,
        "FAIL INVALID_OOXML brief.docx\nsummary total=1 ok=0 warned=0 skipped=0 failed=1\n",
        "unexpected diagnostics:\n{stderr}"
    );
    assert!(!work.join("result.md").exists());

    let extra_files: Vec<String> = fs::read_dir(work.path())
        .expect("cannot list workspace")
        .map(|entry| {
            entry
                .expect("cannot read workspace entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name != BRIEF)
        .collect();
    assert!(
        extra_files.is_empty(),
        "failed conversion left output or temporary files: {extra_files:?}"
    );
}

fn run_single(dir: &Path, input: &str, extra: &[&str]) -> CapturedRun {
    let mut args = vec![input];
    args.extend_from_slice(extra);
    run_markflash_in(dir, args)
}

fn assert_summary(run: &CapturedRun, expected: &str) {
    let stderr = run.stderr_utf8();
    assert_eq!(
        stderr.lines().last(),
        Some(expected),
        "unexpected summary:\n{stderr}"
    );
}

fn assert_diag(run: &CapturedRun, expected: &str) {
    let stderr = run.stderr_utf8();
    assert!(
        stderr.lines().any(|line| line == expected),
        "expected diagnostic {expected:?}:\n{stderr}"
    );
}

fn stage_brief(work: &TempWorkspace) {
    let dst = work.join(BRIEF);
    write_file(&dst, &read_bytes(&fixture_path(BRIEF)));
}

fn derive_document_to(
    work: &TempWorkspace,
    dst_name: &str,
    edit: impl FnOnce(String) -> String,
) {
    let dst = work.join(dst_name);
    transform_zip_part(
        &fixture_path(BRIEF),
        &dst,
        "word/document.xml",
        |bytes| {
            let (text, encoding) = decode_text(bytes);
            let edited = edit(text);
            encode_text(&edited, encoding)
        },
    );
}

struct XmlTag {
    start: usize,
    end: usize,
    name: String,
    closing: bool,
    self_closing: bool,
}

fn scan_tags(xml: &str) -> Vec<XmlTag> {
    let bytes = xml.as_bytes();
    let mut tags = Vec::new();
    let mut index = 0usize;

    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }

        let rest = &xml[index..];
        if rest.starts_with("<!--") {
            let offset = rest.find("-->").expect("unterminated XML comment");
            index += offset + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let offset = rest.find("]]>").expect("unterminated CDATA section");
            index += offset + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let offset = rest
                .find("?>")
                .expect("unterminated XML processing instruction");
            index += offset + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let gt = find_tag_end(xml, index + 2);
            index = gt + 1;
            continue;
        }

        let end_gt = find_tag_end(xml, index + 1);
        let end = end_gt + 1;
        let mut cursor = index + 1;
        let closing = bytes.get(cursor) == Some(&b'/');
        if closing {
            cursor += 1;
        }
        while cursor < end_gt && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }

        let name_start = cursor;
        while cursor < end_gt
            && !bytes[cursor].is_ascii_whitespace()
            && bytes[cursor] != b'/'
            && bytes[cursor] != b'>'
        {
            cursor += 1;
        }
        let name = &xml[name_start..cursor];

        if !name.is_empty() {
            let mut tail = end_gt;
            while tail > index + 1 && bytes[tail - 1].is_ascii_whitespace() {
                tail -= 1;
            }
            let self_closing = tail > index + 1 && bytes[tail - 1] == b'/';
            tags.push(XmlTag {
                start: index,
                end,
                name: name.to_owned(),
                closing,
                self_closing,
            });
        }

        index = end;
    }

    tags
}

fn find_tag_end(xml: &str, from: usize) -> usize {
    let bytes = xml.as_bytes();
    let mut quote = None;
    let mut index = from;

    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
        } else if byte == b'>' {
            return index;
        }
        index += 1;
    }

    panic!("unterminated XML tag");
}

fn document_prefix(xml: &str) -> String {
    let root = scan_tags(xml)
        .into_iter()
        .find(|tag| !tag.closing)
        .expect("XML has no root element");
    root.name
        .split_once(':')
        .map_or_else(String::new, |(prefix, _)| prefix.to_owned())
}

fn qname(prefix: &str, local: &str) -> String {
    if prefix.is_empty() {
        local.to_owned()
    } else {
        format!("{prefix}:{local}")
    }
}

#[derive(Clone)]
struct ElementSpan {
    start: usize,
    open_end: usize,
    close_start: usize,
    end: usize,
    self_closing: bool,
}

fn find_elements(xml: &str, name: &str) -> Vec<ElementSpan> {
    let tags = scan_tags(xml);
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut spans = Vec::new();

    for tag in tags {
        if tag.name.as_str() != name {
            continue;
        }
        if tag.closing {
            if let Some((start, open_end)) = stack.pop() {
                spans.push(ElementSpan {
                    start,
                    open_end,
                    close_start: tag.start,
                    end: tag.end,
                    self_closing: false,
                });
            }
        } else if tag.self_closing {
            spans.push(ElementSpan {
                start: tag.start,
                open_end: tag.end,
                close_start: tag.start,
                end: tag.end,
                self_closing: true,
            });
        } else {
            stack.push((tag.start, tag.end));
        }
    }

    spans.sort_by_key(|span| span.start);
    spans
}

fn elements_inside(xml: &str, name: &str, outer: &ElementSpan) -> Vec<ElementSpan> {
    find_elements(xml, name)
        .into_iter()
        .filter(|span| span.start > outer.start && span.end <= outer.end)
        .collect()
}

fn splice(xml: &str, start: usize, end: usize, replacement: &str) -> String {
    let mut result =
        String::with_capacity(xml.len() - (end - start) + replacement.len());
    result.push_str(&xml[..start]);
    result.push_str(replacement);
    result.push_str(&xml[end..]);
    result
}

fn expand_self_closing(tag: &str, inner: &str, close_name: &str) -> String {
    let slash = tag
        .rfind('/')
        .expect("expected a self-closing XML element");
    let mut expanded =
        String::with_capacity(tag.len() + inner.len() + close_name.len() + 3);
    expanded.push_str(&tag[..slash]);
    expanded.push('>');
    expanded.push_str(inner);
    expanded.push_str("</");
    expanded.push_str(close_name);
    expanded.push('>');
    expanded
}

fn insert_empty_paragraph_after_body(xml: &str) -> String {
    let prefix = document_prefix(xml);
    let body_name = qname(&prefix, "body");
    let body = find_elements(xml, &body_name)
        .into_iter()
        .next()
        .expect("document has no body");
    assert!(!body.self_closing, "document body is self-closing");
    let paragraph = qname(&prefix, "p");
    let fragment = format!("<{paragraph}/>");
    splice(xml, body.open_end, body.open_end, &fragment)
}

fn set_num_ilvl(xml: &str, index: usize, level: &str) -> String {
    let prefix = document_prefix(xml);
    let num_pr_name = qname(&prefix, "numPr");
    let span = find_elements(xml, &num_pr_name)
        .get(index)
        .cloned()
        .expect("missing numPr at requested index");

    let ilvl_name = qname(&prefix, "ilvl");
    let val_name = qname(&prefix, "val");
    let replacement = format!("<{ilvl_name} {val_name}=\"{level}\"/>");
    let local = &xml[span.start..span.end];
    let ilvls = find_elements(local, &ilvl_name);

    let edited = if let Some(ilvl) = ilvls.first() {
        splice(local, ilvl.start, ilvl.end, &replacement)
    } else if span.self_closing {
        expand_self_closing(local, &replacement, &num_pr_name)
    } else {
        let offset = span.close_start - span.start;
        splice(local, offset, offset, &replacement)
    };

    splice(xml, span.start, span.end, &edited)
}

fn locate_cell(
    xml: &str,
    table_index: usize,
    row_index: usize,
    cell_index: usize,
) -> (String, ElementSpan) {
    let prefix = document_prefix(xml);
    let table_name = qname(&prefix, "tbl");
    let table = find_elements(xml, &table_name)
        .into_iter()
        .nth(table_index)
        .expect("missing table at requested index");

    let row_name = qname(&prefix, "tr");
    let rows = elements_inside(xml, &row_name, &table);
    let row = rows
        .get(row_index)
        .cloned()
        .expect("missing table row at requested index");

    let cell_name = qname(&prefix, "tc");
    let cells = elements_inside(xml, &cell_name, &row);
    let cell = cells
        .get(cell_index)
        .cloned()
        .expect("missing table cell at requested index");

    (prefix, cell)
}

fn add_tc_property(
    xml: &str,
    table_index: usize,
    row_index: usize,
    cell_index: usize,
    property: &str,
) -> String {
    let (prefix, cell) = locate_cell(xml, table_index, row_index, cell_index);
    let tcpr_name = qname(&prefix, "tcPr");
    let props = elements_inside(xml, &tcpr_name, &cell);

    if let Some(prop) = props.first() {
        if prop.self_closing {
            let original = &xml[prop.start..prop.end];
            let expanded = expand_self_closing(original, property, &tcpr_name);
            splice(xml, prop.start, prop.end, &expanded)
        } else {
            splice(xml, prop.close_start, prop.close_start, property)
        }
    } else {
        let fragment = format!("<{tcpr_name}>{property}</{tcpr_name}>");
        splice(xml, cell.open_end, cell.open_end, &fragment)
    }
}

fn inject_cell_marker(
    xml: &str,
    table_index: usize,
    row_index: usize,
    cell_index: usize,
    marker: &str,
) -> String {
    let (prefix, cell) = locate_cell(xml, table_index, row_index, cell_index);
    let paragraph_name = qname(&prefix, "p");
    let paragraphs = elements_inside(xml, &paragraph_name, &cell);
    let paragraph = paragraphs
        .first()
        .cloned()
        .expect("table cell has no paragraph");

    let run_name = qname(&prefix, "r");
    let text_name = qname(&prefix, "t");
    let escaped = escape_xml_text(marker);
    let fragment =
        format!("<{run_name}><{text_name}>{escaped}</{text_name}></{run_name}>");

    if paragraph.self_closing {
        let original = &xml[paragraph.start..paragraph.end];
        let expanded = expand_self_closing(original, &fragment, &paragraph_name);
        splice(xml, paragraph.start, paragraph.end, &expanded)
    } else {
        splice(xml, paragraph.close_start, paragraph.close_start, &fragment)
    }
}

fn vmerge_property(xml: &str) -> String {
    let prefix = document_prefix(xml);
    let name = qname(&prefix, "vMerge");
    format!("<{name}/>")
}

fn escape_xml_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(character),
        }
    }
    out
}

fn table_lines(markdown: &str) -> Vec<&str> {
    markdown
        .lines()
        .filter(|line| line.starts_with('|'))
        .collect()
}

fn split_table_cells(row: &str) -> Vec<String> {
    let inner = row
        .strip_prefix('|')
        .and_then(|value| value.strip_suffix('|'))
        .expect("invalid Markdown table row");

    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = inner.chars().peekable();

    while let Some(character) = chars.next() {
        if character == '\\' && chars.peek().copied() == Some('|') {
            current.push(character);
            current.push(chars.next().expect("peeked escaped pipe"));
        } else if character == '|' {
            cells.push(current.trim().to_owned());
            current.clear();
        } else {
            current.push(character);
        }
    }
    cells.push(current.trim().to_owned());
    cells
}

fn remove_hyperlink_relationships(xml: &str) -> String {
    const OPEN: &str = "<Relationship";
    let mut ranges = Vec::new();
    let mut search = 0usize;

    while let Some(offset) = xml[search..].find(OPEN) {
        let start = search + offset;
        let after = start + OPEN.len();
        let boundary = xml.as_bytes().get(after).copied();
        let is_relationship = matches!(
            boundary,
            Some(b' ')
                | Some(b'\t')
                | Some(b'\r')
                | Some(b'\n')
                | Some(b'/')
                | Some(b'>')
        );

        if is_relationship {
            let gt = find_tag_end(xml, start + 1);
            let tag = &xml[start..gt + 1];
            if tag.contains("/hyperlink") {
                let mut end = gt + 1;
                if !tag.trim_end().ends_with("/>") {
                    let closing = "</Relationship>";
                    if let Some(close_offset) = xml[end..].find(closing) {
                        end += close_offset + closing.len();
                    }
                }
                ranges.push((start, end));
                search = end;
                continue;
            }
        }

        search = start + OPEN.len();
    }

    assert!(
        !ranges.is_empty(),
        "document relationships contain no hyperlink relationship"
    );

    let mut result = String::with_capacity(xml.len());
    let mut cursor = 0usize;
    for (start, end) in ranges {
        result.push_str(&xml[cursor..start]);
        cursor = end;
    }
    result.push_str(&xml[cursor..]);
    result
}
