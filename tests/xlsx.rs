mod common;

use std::path::Path;

use common::*;

const NS_SPREADSHEET: &str =
    "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

fn copy_sales(ws: &TempWorkspace, name: &str) {
    let destination = ws.join(name);
    write_file(&destination, &read_bytes(&fixture_path("sales.xlsx")));
}

fn first_worksheet_part(source: &Path) -> String {
    read_zip_parts(source)
        .into_keys()
        .find(|name| {
            name.starts_with("xl/worksheets/")
                && name.ends_with(".xml")
                && !name.contains("/_rels/")
        })
        .expect("sales fixture has no worksheet part")
}

fn write_custom_first_worksheet(ws: &TempWorkspace, name: &str, xml: &str) {
    let source = fixture_path("sales.xlsx");
    let destination = ws.join(name);
    let part = first_worksheet_part(&source);
    assert!(
        replace_zip_part(&source, &destination, &part, xml.as_bytes()),
        "worksheet part {part} was not present in sales fixture"
    );
}

fn worksheet_xml(sheet_data: &str, tail: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="{}"><sheetData>{}</sheetData>{}</worksheet>"#,
        NS_SPREADSHEET, sheet_data, tail
    )
}

fn set_sheet_visibility(xml: &str, sheet_name: &str, state: &str) -> String {
    let needle = format!("name=\"{sheet_name}\"");
    let name_position = xml
        .find(&needle)
        .expect("workbook does not contain the requested sheet name");
    let tag_start = xml[..name_position]
        .rfind('<')
        .expect("sheet name is not inside an element");
    let relative_end = xml[name_position..]
        .find('>')
        .expect("sheet start tag is unterminated");
    let tag_end = name_position + relative_end;
    let tag = &xml[tag_start..=tag_end];

    let mut updated_tag = tag.to_owned();
    if let Some(state_start) = updated_tag.find("state=\"") {
        let value_start = state_start + "state=\"".len();
        let value_end = updated_tag[value_start..]
            .find('"')
            .map(|offset| value_start + offset)
            .expect("sheet visibility state attribute is unterminated");
        updated_tag.replace_range(value_start..value_end, state);
    } else {
        let mut insert_at = updated_tag.len() - 1;
        while insert_at > 0
            && updated_tag.as_bytes()[insert_at - 1].is_ascii_whitespace()
        {
            insert_at -= 1;
        }
        if insert_at > 0 && updated_tag.as_bytes()[insert_at - 1] == b'/' {
            insert_at -= 1;
        }

        let attribute = format!(" state=\"{state}\"");
        updated_tag.insert_str(insert_at, &attribute);
    }

    let mut updated = String::with_capacity(xml.len() + state.len() + 9);
    updated.push_str(&xml[..tag_start]);
    updated.push_str(&updated_tag);
    updated.push_str(&xml[tag_end + 1..]);
    updated
}

fn assert_clean_success(run: &CapturedRun) {
    run.assert_code(0);
    assert_eq!(
        run.stderr_utf8(),
        "summary total=1 ok=1 warned=0 skipped=0 failed=0\n"
    );
}

fn assert_single_warning(run: &CapturedRun, code: &str) {
    run.assert_code(0);
    let stderr = run.stderr_utf8();
    let mut lines = stderr.lines();
    let diagnostic = lines.next().expect("missing warning diagnostic");
    assert!(
        diagnostic.starts_with(&format!("WARN {code} ")),
        "unexpected diagnostic: {diagnostic}"
    );
    assert_eq!(
        lines.next(),
        Some("summary total=1 ok=1 warned=1 skipped=0 failed=0")
    );
    assert_eq!(lines.next(), None);
}

fn assert_file_failure(run: &CapturedRun, code: &str) {
    run.assert_code(1);
    run.assert_stdout_empty();
    let stderr = run.stderr_utf8();
    let mut lines = stderr.lines();
    let diagnostic = lines.next().expect("missing failure diagnostic");
    assert!(
        diagnostic.starts_with(&format!("FAIL {code} ")),
        "unexpected diagnostic: {diagnostic}"
    );
    assert_eq!(
        lines.next(),
        Some("summary total=1 ok=0 warned=0 skipped=0 failed=1")
    );
    assert_eq!(lines.next(), None);
}

#[test]
fn missing_shared_strings_preserves_coordinates_and_warns() {
    let ws = temp_workspace();
    let input = ws.join("shared.xlsx");
    derive_xlsx_missing_shared_strings(&fixture_path("sales.xlsx"), &input);

    let run = run_markflash_in(ws.path(), ["shared.xlsx"]);
    assert_single_warning(&run, "SHARED_STRING");

    let output = run.stdout_utf8();
    assert!(output.contains(
        "<!-- mf file=shared.xlsx sheet=Q%201 range=B2:D5 -->"
    ));
    assert!(output.contains("| Row | B | C | D |"));
    assert!(!output.contains("Item"));
    assert!(!output.contains("Qty"));
}

#[test]
fn invalid_shared_string_index_keeps_coordinate_and_warns() {
    let ws = temp_workspace();
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1" t="s"><v>999999</v></c><c r="B1"><v>7</v></c></row>"#,
        "",
    );
    write_custom_first_worksheet(&ws, "badshared.xlsx", &xml);

    let run = run_markflash_in(ws.path(), ["badshared.xlsx"]);
    assert_single_warning(&run, "SHARED_STRING");

    let output = run.stdout_utf8();
    assert!(output.contains(
        "<!-- mf file=badshared.xlsx sheet=Q%201 range=A1:B1 -->"
    ));
    assert!(output.lines().any(|line| line == "| 1 |  | 7 |"));
}

#[test]
fn cleared_formula_cache_warns_and_leaves_coordinate_blank() {
    let ws = temp_workspace();
    let input = ws.join("nocache.xlsx");
    let removed =
        derive_xlsx_clear_formula_cache(&fixture_path("sales.xlsx"), &input);
    assert!(removed > 0, "fixture contained no formula cache to clear");

    let run = run_markflash_in(ws.path(), ["nocache.xlsx"]);
    assert_single_warning(&run, "NO_CACHE");

    let output = run.stdout_utf8();
    assert!(output.contains(
        "<!-- mf file=nocache.xlsx sheet=Q%201 range=B2:D5 -->"
    ));
    assert!(!output.contains("SUM"));
    assert!(output
        .lines()
        .any(|line| line == "| 5 | Total |  |  |"));
}

#[test]
fn hidden_and_very_hidden_sheets_are_still_converted() {
    let ws = temp_workspace();
    let destination = ws.join("hidden.xlsx");
    transform_zip_part(
        &fixture_path("sales.xlsx"),
        &destination,
        "xl/workbook.xml",
        |bytes| {
            let (text, encoding) = decode_text(bytes);
            let updated = set_sheet_visibility(&text, "Q 1", "hidden");
            let updated =
                set_sheet_visibility(&updated, "归档", "veryHidden");
            encode_text(&updated, encoding)
        },
    );

    let workbook = zip_part(&destination, "xl/workbook.xml")
        .expect("modified workbook part is missing");
    let (workbook_text, _) = decode_text(&workbook);
    assert!(workbook_text.contains("state=\"hidden\""));
    assert!(workbook_text.contains("state=\"veryHidden\""));

    let run = run_markflash_in(ws.path(), ["hidden.xlsx"]);
    assert_clean_success(&run);

    let output = run.stdout_utf8();
    assert!(output.contains(
        "<!-- mf file=hidden.xlsx sheet=Q%201 range=B2:D5 -->"
    ));
    assert!(output.contains("## Sheet: Q 1"));
    assert!(output.contains(
        "<!-- mf file=hidden.xlsx sheet=%E5%BD%92%E6%A1%A3 range=empty -->"
    ));
    assert!(output.contains("## Sheet: 归档"));
}

#[test]
fn merged_continuation_cell_is_forced_empty() {
    let ws = temp_workspace();
    let xml = worksheet_xml(
        r#"<row r="2"><c r="B2" t="inlineStr"><is><t>Anchor</t></is></c><c r="C2" t="inlineStr"><is><t>Continuation</t></is></c></row>"#,
        r#"<mergeCells count="1"><mergeCell ref="B2:C2"/></mergeCells>"#,
    );
    write_custom_first_worksheet(&ws, "merged.xlsx", &xml);

    let run = run_markflash_in(ws.path(), ["merged.xlsx"]);
    assert_clean_success(&run);

    let output = run.stdout_utf8();
    assert!(output.contains(
        "<!-- mf file=merged.xlsx sheet=Q%201 range=B2:C2 -->"
    ));
    assert!(output.contains("| 2 | Anchor |  |"));
    assert!(!output.contains("Continuation"));
    assert_eq!(output.matches("Anchor").count(), 1);
}

#[test]
fn empty_sheet_has_location_and_title_without_table() {
    let ws = temp_workspace();
    copy_sales(&ws, "empty.xlsx");

    let run = run_markflash_in(ws.path(), ["empty.xlsx"]);
    assert_clean_success(&run);

    let output = run.stdout_utf8();
    assert!(output.contains(
        "sheet=%E5%BD%92%E6%A1%A3 range=empty -->\n## Sheet: 归档"
    ));
    let trailing = output
        .split("## Sheet: 归档")
        .nth(1)
        .expect("empty sheet title is missing");
    assert!(trailing.trim().is_empty());
    assert!(!trailing.contains("| Row |"));
}

#[test]
fn booleans_and_errors_keep_their_textual_values() {
    let ws = temp_workspace();
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1" t="b"><v>1</v></c><c r="B1" t="b"><v>0</v></c><c r="C1" t="e"><v>#DIV/0!</v></c><c r="D1" t="e"><v>#N/A</v></c></row>"#,
        "",
    );
    write_custom_first_worksheet(&ws, "values.xlsx", &xml);

    let run = run_markflash_in(ws.path(), ["values.xlsx"]);
    assert_clean_success(&run);

    let output = run.stdout_utf8();
    assert!(output
        .lines()
        .any(|line| line == "| 1 | TRUE | FALSE | #DIV/0! | #N/A |"));
}

#[test]
fn column_labels_continue_from_z_to_aa() {
    let ws = temp_workspace();
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>start</t></is></c><c r="Z1" t="inlineStr"><is><t>zed</t></is></c><c r="AA1" t="inlineStr"><is><t>alpha</t></is></c></row>"#,
        "",
    );
    write_custom_first_worksheet(&ws, "columns.xlsx", &xml);

    let run = run_markflash_in(ws.path(), ["columns.xlsx"]);
    assert_clean_success(&run);

    let output = run.stdout_utf8();
    assert!(output.contains(
        "<!-- mf file=columns.xlsx sheet=Q%201 range=A1:AA1 -->"
    ));

    let header = output
        .lines()
        .find(|line| line.starts_with("| Row |"))
        .expect("table header is missing");
    assert!(header.ends_with("| Y | Z | AA |"));

    let row = output
        .lines()
        .find(|line| line.starts_with("| 1 |"))
        .expect("data row is missing");
    assert!(row.starts_with("| 1 | start |"));
    assert!(row.ends_with("| zed | alpha |"));
}

#[test]
fn disconnected_worksheet_relationship_fails_without_output() {
    let ws = temp_workspace();
    let input = ws.join("missing.xlsx");
    derive_xlsx_missing_worksheet(&fixture_path("sales.xlsx"), &input);
    let output_path = ws.join("out/missing.md");

    let run = run_markflash_in(
        ws.path(),
        ["-o", "out/missing.md", "missing.xlsx"],
    );
    assert_file_failure(&run, "INVALID_OOXML");
    assert!(!output_path.exists());
}

#[test]
fn oversized_remote_rectangle_fails_with_limit() {
    let ws = temp_workspace();
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>start</t></is></c></row><row r="1000002"><c r="A1000002" t="inlineStr"><is><t>end</t></is></c></row>"#,
        "",
    );
    write_custom_first_worksheet(&ws, "limit.xlsx", &xml);
    let output_path = ws.join("out/limit.md");

    let run = run_markflash_in(
        ws.path(),
        ["-o", "out/limit.md", "limit.xlsx"],
    );
    assert_file_failure(&run, "LIMIT");
    assert!(!output_path.exists());
}
