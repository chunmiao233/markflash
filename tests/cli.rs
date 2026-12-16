mod common;

use common::{
    fixture_path, read_bytes, run_markflash, run_markflash_in, temp_workspace, CapturedRun,
};

const SUMMARY_SINGLE_OK: &str =
    "summary total=1 ok=1 warned=0 skipped=0 failed=0\n";

fn has_summary_line(text: &str) -> bool {
    text.lines().any(|line| line.starts_with("summary "))
}

fn assert_cli_error(run: CapturedRun, context: &str) {
    run.assert_code(2);
    assert!(
        run.stdout.is_empty(),
        "{context}: expected empty stdout, got:\n{}",
        run.stdout_text()
    );
    let stderr = run.stderr_text();
    assert!(
        !stderr.trim().is_empty(),
        "{context}: expected an error diagnostic on stderr"
    );
    assert!(
        !stderr.contains("summary total="),
        "{context}: invocation errors must not print a summary:\n{stderr}"
    );
}

#[test]
fn help_and_version_exit_zero_without_summary() {
    let short_help = run_markflash(["-h"]);
    short_help.assert_code(0);
    assert!(short_help.stderr.is_empty());
    let short_out = short_help.stdout_utf8();
    assert!(short_out.contains("Usage: markflash"));
    assert!(!has_summary_line(short_out));

    let long_help = run_markflash(["--help"]);
    long_help.assert_code(0);
    assert!(long_help.stderr.is_empty());
    let raw_help = long_help.stdout_utf8();
    assert!(!has_summary_line(raw_help));

    let normalized = raw_help
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let expected_phrases = [
        "Convert local DOCX, XLSX, PPTX, HTML, and CSV files to Markdown",
        "Usage: markflash [OPTIONS] <INPUT>",
        "-o, --output <PATH>",
        "-j, --jobs <N>",
        "--no-source",
        "--no-notes",
        "--delimiter <KIND>",
        "-h, --help",
        "-V, --version",
        "Local input file or directory (dispatched by the final extension)",
        "Complete .md target file for one input, or output root directory for a batch",
        "Worker threads, 1-32 (default: min(available logical cores, 8); fallback 1; single files use one worker)",
        "Omit all source comments and Excel helper coordinates (default: source locations included)",
        "Skip PowerPoint speaker notes and their headings/locations (default: notes included)",
        "CSV delimiter applied to every CSV in this invocation",
        "possible values: comma",
        "semicolon",
        "tab",
        "pipe",
        "default: comma",
        "Exit codes: 0 All files succeeded (warnings allowed); also help and version 1 At least one file was skipped or failed 2 Invocation error or fatal setup error",
        "Examples: markflash report.docx markflash report.docx -o out/report.md markflash inbox -o out -j 4",
    ];
    for phrase in expected_phrases {
        assert!(
            normalized.contains(phrase),
            "help output is missing `{phrase}`:\n{raw_help}"
        );
    }

    let version = env!("CARGO_PKG_VERSION");
    let expected_version = format!("markflash {version}\n");
    for flag in ["-V", "--version"] {
        let run = run_markflash([flag]);
        run.assert_code(0);
        assert!(run.stderr.is_empty());
        let output = run.stdout_utf8();
        assert_eq!(output, expected_version.as_str());
        assert!(!has_summary_line(output));
    }
}

#[test]
fn default_single_file_uses_stdout_comma_and_source_comments() {
    let ws = temp_workspace();
    ws.write_text("default.csv", "name,value\nalpha,1\n");

    let run = run_markflash_in(ws.path(), ["default.csv"]);
    run.assert_code(0);
    assert_eq!(run.stderr_utf8(), SUMMARY_SINGLE_OK);

    let output = run.stdout_utf8();
    assert!(output.contains("<!-- mf file=default.csv records=1:2 -->"));
    assert!(output.contains("| name | value |"));
    assert!(output.contains("| alpha | 1 |"));

    let suppressed = run_markflash_in(ws.path(), ["default.csv", "--no-source"]);
    suppressed.assert_code(0);
    assert_eq!(suppressed.stderr_utf8(), SUMMARY_SINGLE_OK);
    assert!(!suppressed.stdout_utf8().contains("<!-- mf"));
}

#[test]
fn default_pptx_includes_notes_and_no_notes_removes_them() {
    let with_notes = run_markflash([fixture_path("talk.pptx").into_os_string()]);
    with_notes.assert_code(0);
    assert_eq!(with_notes.stderr_utf8(), SUMMARY_SINGLE_OK);
    let with_output = with_notes.stdout_utf8();
    for marker in ["## Slide 1", "slide=1 part=notes", "### Speaker notes", "提醒停顿"] {
        assert!(
            with_output.contains(marker),
            "default PPTX output is missing `{marker}`:\n{with_output}"
        );
    }

    let without_notes = run_markflash([
        fixture_path("talk.pptx").into_os_string(),
        std::ffi::OsString::from("--no-notes"),
    ]);
    without_notes.assert_code(0);
    assert_eq!(without_notes.stderr_utf8(), SUMMARY_SINGLE_OK);
    let without_output = without_notes.stdout_utf8();
    assert!(without_output.contains("## Slide 1"));
    for marker in ["part=notes", "Speaker notes", "提醒停顿"] {
        assert!(
            !without_output.contains(marker),
            "--no-notes output still contains `{marker}`:\n{without_output}"
        );
    }
}

#[test]
fn default_directory_mode_and_job_boundaries_work() {
    let ws = temp_workspace();
    ws.write_text("inbox/a.csv", "a,b\n1,2\n");
    ws.write_text("inbox/nested/b.csv", "a,b\n3,4\n");

    let run = run_markflash_in(ws.path(), ["inbox", "-o", "out"]);
    run.assert_code(0);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "summary total=2 ok=2 warned=0 skipped=0 failed=0\n"
    );
    assert!(ws.join("out/a.csv.md").is_file());
    assert!(ws.join("out/nested/b.csv.md").is_file());

    for (jobs, out_name) in [("1", "out-j1"), ("32", "out-j32")] {
        let args = ["inbox", "-o", out_name, "-j", jobs];
        let run = run_markflash_in(ws.path(), args);
        run.assert_code(0);
        run.assert_stdout_empty();
        assert_eq!(
            run.stderr_utf8(),
            "summary total=2 ok=2 warned=0 skipped=0 failed=0\n"
        );
        assert!(ws.join(out_name).join("a.csv.md").is_file());
        assert!(ws.join(out_name).join("nested/b.csv.md").is_file());
    }
}

#[test]
fn single_file_output_creates_parents_and_accepts_long_options() {
    let ws = temp_workspace();
    ws.write_text("default.csv", "name,value\nalpha,1\n");

    let baseline = run_markflash_in(ws.path(), ["default.csv"]);
    baseline.assert_code(0);

    let target_rel = "out/deep/report.md";
    let run = run_markflash_in(
        ws.path(),
        [
            "--jobs",
            "1",
            "--no-notes",
            "--delimiter",
            "comma",
            "--output",
            target_rel,
            "default.csv",
        ],
    );
    run.assert_code(0);
    run.assert_stdout_empty();
    assert_eq!(run.stderr_utf8(), SUMMARY_SINGLE_OK);

    let target = ws.join(target_rel);
    assert!(target.is_file());
    assert_eq!(read_bytes(&target), baseline.stdout);

    let boundary_cases: [&[&str]; 3] = [
        &["default.csv", "-j", "1"],
        &["default.csv", "-j", "32"],
        &["--jobs=32", "default.csv"],
    ];
    for args in boundary_cases {
        let run = run_markflash_in(ws.path(), args.iter().copied());
        run.assert_code(0);
        assert_eq!(run.stderr_utf8(), SUMMARY_SINGLE_OK);
    }
}

#[test]
fn all_documented_delimiters_are_accepted() {
    let ws = temp_workspace();
    let cases = [
        ("comma", "a,b\n1,2\n"),
        ("semicolon", "a;b\n1;2\n"),
        ("tab", "a\tb\n1\t2\n"),
        ("pipe", "a|b\n1|2\n"),
    ];

    for (kind, body) in cases {
        let name = format!("sample-{kind}.csv");
        ws.write_text(name.as_str(), body);
        let args = [name.as_str(), "--delimiter", kind, "--no-source"];
        let run = run_markflash_in(ws.path(), args);
        run.assert_code(0);
        assert_eq!(run.stderr_utf8(), SUMMARY_SINGLE_OK);
        let output = run.stdout_utf8();
        assert!(
            output.contains("| a | b |"),
            "{kind} delimiter output is missing the two-column header:\n{output}"
        );
        assert!(
            output.contains("| 1 | 2 |"),
            "{kind} delimiter output is missing the two-column row:\n{output}"
        );
    }

    let equals_form = run_markflash_in(
        ws.path(),
        ["sample-comma.csv", "--delimiter=comma", "--no-source"],
    );
    equals_form.assert_code(0);
    assert!(equals_form.stdout_utf8().contains("| a | b |"));
}

#[test]
fn double_dash_ends_option_parsing() {
    let ws = temp_workspace();
    ws.write_text(
        "-dash.html",
        "<!doctype html><html><body><main><h1>Dash</h1><p>Visible text</p></main></body></html>",
    );

    let without_separator = run_markflash_in(ws.path(), ["-dash.html"]);
    assert_cli_error(without_separator, "dash-prefixed input without --");

    let run = run_markflash_in(ws.path(), ["--", "-dash.html"]);
    run.assert_code(0);
    assert!(run.stdout_utf8().contains("Visible text"));
    assert_eq!(run.stderr_utf8(), SUMMARY_SINGLE_OK);

    let no_source = run_markflash_in(ws.path(), ["--no-source", "--", "-dash.html"]);
    no_source.assert_code(0);
    assert!(!no_source.stdout_utf8().contains("<!-- mf"));

    let options_after_terminator =
        run_markflash_in(ws.path(), ["--", "-dash.html", "-o", "out.md"]);
    assert_cli_error(
        options_after_terminator,
        "options after -- must be treated as positional arguments",
    );
    assert!(!ws.join("out.md").exists());
}

#[test]
fn missing_unknown_and_extra_arguments_are_cli_errors() {
    let ws = temp_workspace();
    ws.write_text("sample.csv", "a,b\n1,2\n");

    let cases: &[(&str, &[&str])] = &[
        ("no arguments", &[]),
        ("option terminator without input", &["--"]),
        ("empty positional input", &[""]),
        ("unknown long option", &["--unknown-option", "sample.csv"]),
        ("unknown short option", &["-x", "sample.csv"]),
        ("extra positional argument", &["sample.csv", "sample.csv"]),
        ("stdin marker is not an input", &["-"]),
        ("URL is not an input", &["https://example.org/report.html"]),
        ("value on --no-source", &["sample.csv", "--no-source=yes"]),
        ("value on --no-notes", &["sample.csv", "--no-notes=true"]),
    ];

    for &(context, args) in cases {
        let run = run_markflash_in(ws.path(), args.iter().copied());
        assert_cli_error(run, context);
    }
}

#[test]
fn missing_values_and_duplicate_options_are_cli_errors() {
    let ws = temp_workspace();
    ws.write_text("sample.csv", "a,b\n1,2\n");

    let cases: &[(&str, &[&str])] = &[
        ("missing -o value", &["sample.csv", "-o"]),
        ("missing --output value", &["sample.csv", "--output"]),
        ("missing -j value", &["sample.csv", "-j"]),
        ("missing --jobs value", &["sample.csv", "--jobs"]),
        (
            "missing --delimiter value",
            &["sample.csv", "--delimiter"],
        ),
        (
            "duplicate -o/--output",
            &["sample.csv", "-o", "one.md", "--output", "two.md"],
        ),
        (
            "duplicate -j/--jobs",
            &["sample.csv", "-j", "1", "--jobs", "2"],
        ),
        (
            "duplicate --delimiter",
            &[
                "sample.csv",
                "--delimiter",
                "comma",
                "--delimiter",
                "pipe",
            ],
        ),
        (
            "duplicate --no-source",
            &["sample.csv", "--no-source", "--no-source"],
        ),
        (
            "duplicate --no-notes",
            &["sample.csv", "--no-notes", "--no-notes"],
        ),
    ];

    for &(context, args) in cases {
        let run = run_markflash_in(ws.path(), args.iter().copied());
        assert_cli_error(run, context);
    }

    assert!(!ws.join("one.md").exists());
    assert!(!ws.join("two.md").exists());
}

#[test]
fn invalid_jobs_and_delimiter_values_are_cli_errors() {
    let ws = temp_workspace();
    ws.write_text("sample.csv", "a,b\n1,2\n");

    for value in [
        "0",
        "33",
        "-1",
        "abc",
        "1.5",
        "",
        "999999999999999999999",
    ] {
        let run = run_markflash_in(ws.path(), ["sample.csv", "-j", value]);
        let context = format!("invalid -j value `{value}`");
        assert_cli_error(run, context.as_str());
    }

    for value in ["space", "COMMA", "Comma", "", "comma,semicolon", ";", ",", "|"] {
        let run = run_markflash_in(
            ws.path(),
            ["sample.csv", "--delimiter", value],
        );
        let context = format!("invalid --delimiter value `{value}`");
        assert_cli_error(run, context.as_str());
    }

    let equals_form = run_markflash_in(ws.path(), ["sample.csv", "--delimiter=space"]);
    assert_cli_error(equals_form, "invalid --delimiter=value form");
}

#[test]
fn invalid_single_output_and_input_paths_are_cli_errors() {
    let ws = temp_workspace();
    ws.write_text("sample.csv", "a,b\n1,2\n");

    let empty_output = run_markflash_in(ws.path(), ["sample.csv", "-o", ""]);
    assert_cli_error(empty_output, "empty single-file output path");

    for output in ["out.txt", "out", "out.MD"] {
        let run = run_markflash_in(ws.path(), ["sample.csv", "-o", output]);
        let context = format!("invalid single-file output `{output}`");
        assert_cli_error(run, context.as_str());
        assert!(!ws.join(output).exists());
    }

    let missing_input = run_markflash_in(ws.path(), ["missing.docx"]);
    assert_cli_error(missing_input, "missing input file");

    let missing_input_with_output =
        run_markflash_in(ws.path(), ["missing.docx", "-o", "out.md"]);
    assert_cli_error(missing_input_with_output, "missing input with output");
    assert!(!ws.join("out.md").exists());

    #[cfg(unix)]
    {
        let special_input = run_markflash(["/dev/null"]);
        assert_cli_error(special_input, "special input file");
    }
}

#[test]
fn directory_mode_validates_output_root_before_traversal() {
    let ws = temp_workspace();
    ws.write_text("inbox/a.csv", "a,b\n1,2\n");
    ws.write_text("container/inbox/x.csv", "a,b\n3,4\n");
    ws.write_text("out-file", "not a directory");

    let cases: &[(&str, &[&str])] = &[
        ("directory without -o", &["inbox"]),
        ("empty output root", &["inbox", "-o", ""]),
        ("input and output are equal", &["inbox", "-o", "inbox"]),
        ("output inside input", &["inbox", "-o", "inbox/out"]),
        (
            "normalized output inside input",
            &["inbox", "-o", "inbox/../inbox/nested-out"],
        ),
        (
            "input inside output",
            &["container/inbox", "-o", "container"],
        ),
        ("output is an ancestor", &["inbox", "-o", "."]),
        ("output root is a file", &["inbox", "-o", "out-file"]),
        (
            "output beneath a file",
            &["inbox", "-o", "out-file/child"],
        ),
    ];

    for &(context, args) in cases {
        let run = run_markflash_in(ws.path(), args.iter().copied());
        assert_cli_error(run, context);
    }

    assert!(!ws.join("inbox/out").exists());
    assert!(!ws.join("inbox/nested-out").exists());
    assert!(!ws.join("out-file/child").exists());

    #[cfg(unix)]
    {
        ws.mkdir("inbox/real-out");
        std::os::unix::fs::symlink(
            ws.join("inbox/real-out"),
            ws.join("out-link"),
        )
        .unwrap();
        let run = run_markflash_in(ws.path(), ["inbox", "-o", "out-link"]);
        assert_cli_error(run, "output symlink resolving inside input");
        assert_eq!(
            std::fs::read_dir(ws.join("inbox/real-out"))
                .unwrap()
                .count(),
            0
        );
    }
}

#[cfg(unix)]
#[test]
fn symlink_input_roots_are_cli_errors() {
    use std::os::unix::fs::symlink;

    let ws = temp_workspace();
    ws.write_text("real.html", "<main><p>Hello</p></main>");
    symlink(ws.join("real.html"), ws.join("link.html")).unwrap();

    let link_file = run_markflash_in(ws.path(), ["link.html"]);
    assert_cli_error(link_file, "symlink input file");

    ws.write_text("real-dir/a.csv", "a,b\n1,2\n");
    symlink(ws.join("real-dir"), ws.join("link-dir")).unwrap();
    let link_dir = run_markflash_in(ws.path(), ["link-dir", "-o", "out"]);
    assert_cli_error(link_dir, "symlink input directory");
    assert!(!ws.join("out").exists());
}

#[test]
fn unsupported_extension_is_a_file_failure_not_a_cli_error() {
    let ws = temp_workspace();
    ws.write_text("scan.pdf", "placeholder");

    let run = run_markflash_in(ws.path(), ["scan.pdf"]);
    run.assert_code(1);
    run.assert_stdout_empty();
    let stderr = run.stderr_utf8();
    assert!(stderr.contains("SKIP UNSUPPORTED scan.pdf"));
    assert!(stderr.contains("summary total=1 ok=0 warned=0 skipped=1 failed=0"));
}
