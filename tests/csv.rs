mod common;

use common::*;

const SUMMARY_OK: &str = "summary total=1 ok=1 warned=0 skipped=0 failed=0\n";

fn run_cli(workspace: &TempWorkspace, args: &[&str]) -> CapturedRun {
    let mut command = markflash_command();
    command.current_dir(workspace.path());
    command.args(args.iter().copied());
    capture_command(command)
}

fn assert_conversion_ok(result: &CapturedRun, expected_stdout: &str) {
    result.assert_success();
    assert_eq!(result.stdout_utf8(), expected_stdout);
    assert_eq!(result.stderr_utf8(), SUMMARY_OK);
}

fn assert_conversion_failure(result: &CapturedRun, expected_stderr: &str) {
    result.assert_code(1);
    result.assert_stdout_empty();
    assert_eq!(result.stderr_utf8(), expected_stderr);
}

#[test]
fn supports_all_four_delimiters() {
    let workspace = temp_workspace();
    let cases: [(&[&str], &str); 5] = [
        (&["sample.csv"], "id,name\n1,Ada\n"),
        (&["--delimiter", "comma", "sample.csv"], "id,name\n1,Ada\n"),
        (&["--delimiter", "semicolon", "sample.csv"], "id;name\n1;Ada\n"),
        (&["--delimiter", "tab", "sample.csv"], "id\tname\n1\tAda\n"),
        (&["--delimiter", "pipe", "sample.csv"], "id|name\n1|Ada\n"),
    ];

    let expected = "\
<!-- mf file=sample.csv records=1:2 -->
| id | name |
| --- | --- |
| 1 | Ada |
";

    for (args, input) in cases {
        workspace.write_text("sample.csv", input);
        let result = run_cli(&workspace, args);
        assert_conversion_ok(&result, expected);
    }
}

#[test]
fn quoted_fields_preserve_commas_quotes_and_line_breaks() {
    let workspace = temp_workspace();
    workspace.write_text(
        "data.csv",
        "id,name,note\r\n001,\"Doe, Jane\",\"a\r\nb\"\r\n002,\"He said \"\"yes\"\"\",x|y\r\n",
    );

    let result = run_cli(&workspace, &["data.csv"]);
    let expected = "\
<!-- mf file=data.csv records=1:3 -->
| id | name | note |
| --- | --- | --- |
| 001 | Doe, Jane | a<br>b |
| 002 | He said \"yes\" | x\\|y |
";
    assert_conversion_ok(&result, expected);
}

#[test]
fn short_records_are_padded_and_warn_ragged() {
    let workspace = temp_workspace();
    workspace.write_text("ragged.csv", "a,b,c\n1,2\n3\n");

    let result = run_cli(&workspace, &["ragged.csv"]);
    let expected = "\
<!-- mf file=ragged.csv records=1:3 -->
| a | b | c |
| --- | --- | --- |
| 1 | 2 |  |
| 3 |  |  |
";
    result.assert_success();
    assert_eq!(result.stdout_utf8(), expected);

    let expected_stderr = "\
WARN RAGGED ragged.csv
summary total=1 ok=1 warned=1 skipped=0 failed=0
";
    assert_eq!(result.stderr_utf8(), expected_stderr);
}

#[test]
fn invalid_quotes_fail_without_partial_output() {
    let workspace = temp_workspace();
    let cases = [
        // A quoted field that never closes.
        "a,b\n1,\"unterminated\n",
        // A bare quote inside an unquoted field.
        "a,b\n1,ab\"cd\n",
        // A non-delimiter character immediately after a closing quote.
        "a,b\n1,\"ok\"x\n",
    ];
    let expected_stderr = "\
FAIL INVALID_CSV bad.csv
summary total=1 ok=0 warned=0 skipped=0 failed=1
";

    for input in cases {
        workspace.write_text("bad.csv", input);
        let result = run_cli(&workspace, &["bad.csv"]);
        assert_conversion_failure(&result, expected_stderr);
    }
}

#[test]
fn empty_input_reports_empty_warning() {
    let workspace = temp_workspace();
    let cases = [
        // Zero-byte input.
        "",
        // Empty physical lines only.
        "\n\r\n",
    ];
    let expected_stderr = "\
WARN EMPTY empty.csv
summary total=1 ok=1 warned=1 skipped=0 failed=0
";

    for input in cases {
        workspace.write_text("empty.csv", input);
        let result = run_cli(&workspace, &["empty.csv"]);
        result.assert_success();
        result.assert_stdout_empty();
        assert_eq!(result.stderr_utf8(), expected_stderr);
    }
}

#[test]
fn header_only_csv_is_rendered() {
    let workspace = temp_workspace();
    workspace.write_text("header.csv", "a,b\n");

    let result = run_cli(&workspace, &["header.csv"]);
    let expected = "\
<!-- mf file=header.csv records=1:1 -->
| a | b |
| --- | --- |
";
    assert_conversion_ok(&result, expected);
}

#[test]
fn utf8_and_utf16_bom_inputs_produce_the_same_markdown() {
    let source = "姓名,备注\n张三,\"你好，世界\"\n";
    let variants = [
        encode_text(source, TextEncoding::Utf8),
        encode_text(source, TextEncoding::Utf8Bom),
        encode_text(source, TextEncoding::Utf16Le),
        encode_text(source, TextEncoding::Utf16Be),
    ];
    let expected = "\
<!-- mf file=data.csv records=1:2 -->
| 姓名 | 备注 |
| --- | --- |
| 张三 | 你好，世界 |
";

    for bytes in &variants {
        let workspace = temp_workspace();
        workspace.write("data.csv", bytes);
        let result = run_cli(&workspace, &["data.csv"]);
        assert_conversion_ok(&result, expected);
    }
}

#[test]
fn invalid_encodings_fail_with_encoding_code() {
    let invalid_utf16 = [0xFF, 0xFE, b'a', 0x00, 0x00, 0xD8];
    let cases: [&[u8]; 3] = [
        // Invalid UTF-8 bytes without a BOM.
        b"id,name\n1,\xff\n",
        // Decoded NUL bytes are rejected.
        b"id,name\n1,\x00\n",
        // An unpaired UTF-16 surrogate.
        &invalid_utf16,
    ];
    let expected_stderr = "\
FAIL ENCODING bad.csv
summary total=1 ok=0 warned=0 skipped=0 failed=1
";

    for bytes in cases {
        let workspace = temp_workspace();
        workspace.write("bad.csv", bytes);
        let result = run_cli(&workspace, &["bad.csv"]);
        assert_conversion_failure(&result, expected_stderr);
    }
}
