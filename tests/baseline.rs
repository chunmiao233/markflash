mod common;

use std::ffi::OsString;

use common::{
    expected_markdown_path, fixture_path, read_bytes, run_markflash, CapturedRun,
};

const FIXTURES: [&str; 5] = [
    "brief.docx",
    "sales.xlsx",
    "talk.pptx",
    "guide.html",
    "data.csv",
];

const SUCCESS_SUMMARY: &[u8] =
    b"summary total=1 ok=1 warned=0 skipped=0 failed=0\n";

const SALES_NO_SOURCE: &str = concat!(
    "## Sheet: Q 1\n",
    "\n",
    "| Item |  | Qty |\n",
    "| --- | --- | --- |\n",
    "| Tea |  | 2 |\n",
    "|  |  |  |\n",
    "| Total |  | 2 |\n",
    "\n",
    "## Sheet: 归档\n",
);

fn run_fixture(name: &str, options: &[&str]) -> CapturedRun {
    let mut args: Vec<OsString> = options
        .iter()
        .map(|option| OsString::from(*option))
        .collect();
    args.push(fixture_path(name).into_os_string());
    run_markflash(args)
}

fn assert_successful_output(run: &CapturedRun, expected: &[u8], scenario: &str) {
    assert_eq!(
        run.exit_code(),
        Some(0),
        "{scenario}: expected exit code 0\nstderr:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let actual_stdout = String::from_utf8_lossy(&run.stdout);
    let expected_stdout = String::from_utf8_lossy(expected);
    assert!(
        run.stdout.as_slice() == expected,
        "{scenario}: stdout does not match byte-for-byte\nexpected:\n{expected_stdout}\nactual:\n{actual_stdout}"
    );

    let actual_stderr = String::from_utf8_lossy(&run.stderr);
    let expected_stderr = String::from_utf8_lossy(SUCCESS_SUMMARY);
    assert!(
        run.stderr.as_slice() == SUCCESS_SUMMARY,
        "{scenario}: stderr does not match byte-for-byte\nexpected:\n{expected_stderr}\nactual:\n{actual_stderr}"
    );
}

fn strip_source_comments(markdown: &[u8]) -> Vec<u8> {
    let text = std::str::from_utf8(markdown).expect("expected markdown is not valid UTF-8");
    let mut stripped = String::with_capacity(text.len());
    let mut removed = 0usize;

    for line in text.split_inclusive('\n') {
        if line.starts_with("<!-- mf ") {
            removed += 1;
            continue;
        }
        stripped.push_str(line);
    }

    assert!(
        removed > 0,
        "expected markdown contains no source comments to remove"
    );

    stripped
        .trim_start_matches('\n')
        .as_bytes()
        .to_vec()
}

fn talk_without_notes(markdown: &[u8]) -> Vec<u8> {
    const NOTES_BLOCK: &str = concat!(
        "\n\n<!-- mf file=talk.pptx slide=1 part=notes -->\n",
        "### Speaker notes\n",
        "\n",
        "提醒停顿"
    );

    let text = std::str::from_utf8(markdown).expect("expected markdown is not valid UTF-8");
    assert_eq!(
        text.matches(NOTES_BLOCK).count(),
        1,
        "talk baseline does not contain the expected notes block exactly once"
    );

    text.replacen(NOTES_BLOCK, "", 1).into_bytes()
}

#[test]
fn default_outputs_match_committed_baselines() {
    for &name in &FIXTURES {
        let expected = read_bytes(&expected_markdown_path(name));
        let run = run_fixture(name, &[]);
        let scenario = format!("default {name}");
        assert_successful_output(&run, &expected, &scenario);
    }
}

#[test]
fn no_source_matches_expected_outputs() {
    for &name in &FIXTURES {
        let expected = if name == "sales.xlsx" {
            SALES_NO_SOURCE.as_bytes().to_vec()
        } else {
            strip_source_comments(&read_bytes(&expected_markdown_path(name)))
        };

        let run = run_fixture(name, &["--no-source"]);
        let scenario = format!("--no-source {name}");
        assert_successful_output(&run, &expected, &scenario);
    }
}

#[test]
fn no_notes_removes_only_talk_notes() {
    let talk_baseline = read_bytes(&expected_markdown_path("talk.pptx"));

    let expected_without_notes = talk_without_notes(&talk_baseline);
    let run = run_fixture("talk.pptx", &["--no-notes"]);
    assert_successful_output(&run, &expected_without_notes, "--no-notes talk.pptx");

    let expected_combined = strip_source_comments(&expected_without_notes);
    let combined_run = run_fixture("talk.pptx", &["--no-source", "--no-notes"]);
    assert_successful_output(
        &combined_run,
        &expected_combined,
        "--no-source --no-notes talk.pptx",
    );
}

#[test]
fn no_notes_does_not_change_other_formats() {
    for &name in &FIXTURES {
        if name == "talk.pptx" {
            continue;
        }

        let expected = read_bytes(&expected_markdown_path(name));
        let run = run_fixture(name, &["--no-notes"]);
        let scenario = format!("--no-notes {name}");
        assert_successful_output(&run, &expected, &scenario);
    }
}
