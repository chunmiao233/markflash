mod common;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use common::{
    assert_files_equal, expected_markdown_path, fixture_path, read_bytes, read_text,
    read_zip_parts, run_markflash, temp_workspace, write_file, write_zip_parts, ZipParts,
};

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path)
        .unwrap_or_else(|error| panic!("cannot canonicalize {}: {error}", path.display()))
}

fn assert_no_temp_files(root: &Path) {
    if !root.exists() {
        return;
    }

    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => continue,
        };

        for entry in entries {
            let entry = entry.expect("failed to read directory entry");
            let file_name = entry.file_name();
            let display_name = file_name.to_string_lossy();
            assert!(
                !display_name.starts_with(".markflash-"),
                "temporary file left behind: {}",
                entry.path().display()
            );

            if entry
                .file_type()
                .expect("failed to inspect directory entry")
                .is_dir()
            {
                pending.push(entry.path());
            }
        }
    }
}

fn first_worksheet_part(parts: &ZipParts) -> String {
    parts
        .keys()
        .find(|name| {
            name.starts_with("xl/worksheets/")
                && name.ends_with(".xml")
                && !name.contains("/_rels/")
        })
        .cloned()
        .expect("workbook contains no worksheet part")
}

fn percent_encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());

    for &byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'/') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[(byte >> 4) as usize]));
            encoded.push(char::from(HEX[(byte & 0x0f) as usize]));
        }
    }

    encoded
}

fn hex_nibble(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'A'..=b'F' => byte - b'A' + 10,
        b'a'..=b'f' => byte - b'a' + 10,
        _ => panic!("invalid hexadecimal digit {byte:#04x}"),
    }
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%' {
            assert!(
                index + 2 < bytes.len(),
                "truncated percent escape in {value}"
            );
            let high = hex_nibble(bytes[index + 1]);
            let low = hex_nibble(bytes[index + 2]);
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }

    String::from_utf8(decoded).expect("percent-decoded location must be UTF-8")
}

fn comment_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key}=");
    line.split_ascii_whitespace()
        .find_map(|token| token.strip_prefix(prefix.as_str()))
}

fn set_readonly(path: &Path, readonly: bool) {
    let mut permissions = fs::metadata(path)
        .unwrap_or_else(|error| panic!("cannot inspect {}: {error}", path.display()))
        .permissions();
    permissions.set_readonly(readonly);
    fs::set_permissions(path, permissions)
        .unwrap_or_else(|error| panic!("cannot set permissions on {}: {error}", path.display()));
}

#[test]
fn oversized_input_fails_limit_without_output() {
    let ws = temp_workspace();
    let root = canonical(ws.path());

    let input = root.join("huge.docx");
    let file = File::create(&input).expect("cannot create oversized sparse input");
    file.set_len(64 * 1024 * 1024 + 1)
        .expect("cannot set oversized input length");
    drop(file);

    let out = root.join("out");
    fs::create_dir_all(&out).expect("cannot create output directory");
    let target = out.join("huge.md");

    let run = run_markflash([input.as_os_str(), OsStr::new("-o"), target.as_os_str()]);
    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "FAIL LIMIT huge.docx\nsummary total=1 ok=0 warned=0 skipped=0 failed=1\n"
    );
    assert!(!target.exists(), "failed input must not produce output");
    assert_no_temp_files(&out);
}

#[test]
fn oversized_xml_part_fails_limit_without_output() {
    let ws = temp_workspace();
    let root = canonical(ws.path());

    let mut parts = read_zip_parts(&fixture_path("brief.docx"));
    assert!(parts.contains_key("word/document.xml"));
    parts.insert(
        "word/document.xml".to_owned(),
        vec![b' '; 16 * 1024 * 1024 + 1],
    );

    let input = root.join("bigxml.docx");
    write_zip_parts(&input, &parts);

    let out = root.join("out");
    fs::create_dir_all(&out).expect("cannot create output directory");
    let target = out.join("bigxml.md");

    let run = run_markflash([input.as_os_str(), OsStr::new("-o"), target.as_os_str()]);
    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "FAIL LIMIT bigxml.docx\nsummary total=1 ok=0 warned=0 skipped=0 failed=1\n"
    );
    assert!(!target.exists(), "oversized XML part must not produce output");
    assert_no_temp_files(&out);
}

#[test]
fn worksheet_rectangle_over_limit_fails_without_output() {
    let ws = temp_workspace();
    let root = canonical(ws.path());

    let mut parts = read_zip_parts(&fixture_path("sales.xlsx"));
    let sheet_part = first_worksheet_part(&parts);
    let sheet_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
<row r="1"><c r="A1" t="inlineStr"><is><t>x</t></is></c></row>
<row r="500001"><c r="B500001" t="inlineStr"><is><t>y</t></is></c></row>
</sheetData></worksheet>"#;
    parts.insert(sheet_part, sheet_xml.as_bytes().to_vec());

    let input = root.join("farcells.xlsx");
    write_zip_parts(&input, &parts);
    let original = read_bytes(&input);

    let out = root.join("out");
    fs::create_dir_all(&out).expect("cannot create output directory");
    let target = out.join("farcells.md");

    let run = run_markflash([input.as_os_str(), OsStr::new("-o"), target.as_os_str()]);
    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "FAIL LIMIT farcells.xlsx\nsummary total=1 ok=0 warned=0 skipped=0 failed=1\n"
    );
    assert!(!target.exists(), "over-limit rectangle must not produce output");
    assert_eq!(read_bytes(&input), original, "input must remain unchanged");
    assert_no_temp_files(&out);
}

#[test]
fn recursion_beyond_limit_fails_limit_without_output() {
    let ws = temp_workspace();
    let root = canonical(ws.path());

    let mut html = String::from("<!doctype html><html><body><main>");
    for _ in 0..140 {
        html.push_str("<div>");
    }
    html.push_str("<p>deep</p>");
    for _ in 0..140 {
        html.push_str("</div>");
    }
    html.push_str("</main></body></html>");

    let input = root.join("deep.html");
    write_file(&input, html.as_bytes());

    let out = root.join("out");
    fs::create_dir_all(&out).expect("cannot create output directory");
    let target = out.join("deep.md");

    let run = run_markflash([input.as_os_str(), OsStr::new("-o"), target.as_os_str()]);
    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "FAIL LIMIT deep.html\nsummary total=1 ok=0 warned=0 skipped=0 failed=1\n"
    );
    assert!(!target.exists(), "over-depth HTML must not produce output");
    assert_no_temp_files(&out);
}

#[test]
fn locator_fields_percent_encode_and_decode_losslessly() {
    let ws = temp_workspace();
    let root = canonical(ws.path());

    let original = "space 中文--sales.xlsx";
    let input = root.join(original);
    fs::copy(fixture_path("sales.xlsx"), &input).expect("cannot copy XLSX fixture");

    let run = run_markflash([input.as_os_str()]);
    run.assert_code(0);
    assert_eq!(
        run.stderr_utf8(),
        "summary total=1 ok=1 warned=0 skipped=0 failed=0\n"
    );

    let markdown = run.stdout_utf8();
    let mut files = BTreeSet::new();
    let mut sheets = BTreeSet::new();

    for line in markdown.lines() {
        if !line.starts_with("<!-- mf ") {
            continue;
        }

        let file = comment_field(line, "file").expect("source comment missing file field");
        files.insert(file.to_owned());

        if let Some(sheet) = comment_field(line, "sheet") {
            sheets.insert(sheet.to_owned());
        }
    }

    let encoded_file = percent_encode(original);
    assert_eq!(files.len(), 1);
    assert!(files.contains(&encoded_file));
    for file in &files {
        assert_eq!(percent_decode(file), original);
    }
    assert!(encoded_file.contains("%20"));
    assert!(encoded_file.contains("%E4%B8%AD%E6%96%87"));
    assert!(encoded_file.contains("%2D%2D"));

    let mut decoded_sheets = BTreeSet::new();
    for sheet in &sheets {
        decoded_sheets.insert(percent_decode(sheet));
    }

    let expected_sheets: BTreeSet<String> = ["Q 1", "归档"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(decoded_sheets, expected_sheets);
    assert!(sheets.contains(&percent_encode("Q 1")));
    assert!(sheets.contains(&percent_encode("归档")));
    assert!(markdown.contains("## Sheet: Q 1"));
    assert!(markdown.contains("## Sheet: 归档"));

    let batch_in = root.join("batch-in");
    let nested = batch_in.join("中文--dir");
    fs::create_dir_all(&nested).expect("cannot create nested batch input");
    fs::copy(fixture_path("sales.xlsx"), nested.join(original))
        .expect("cannot copy nested XLSX fixture");

    let batch_out = root.join("batch-out");
    fs::create_dir_all(&batch_out).expect("cannot create batch output root");

    let run = run_markflash([
        batch_in.as_os_str(),
        OsStr::new("-o"),
        batch_out.as_os_str(),
        OsStr::new("-j"),
        OsStr::new("1"),
    ]);
    run.assert_success();
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "summary total=1 ok=1 warned=0 skipped=0 failed=0\n"
    );

    let output = batch_out
        .join("中文--dir")
        .join(format!("{original}.md"));
    let batch_markdown = read_text(&output);
    let relative = "中文--dir/space 中文--sales.xlsx";
    let encoded_relative = percent_encode(relative);
    let mut file_count = 0;

    for line in batch_markdown.lines() {
        if let Some(file) = comment_field(line, "file") {
            assert_eq!(file, encoded_relative.as_str());
            file_count += 1;
        }
    }

    assert!(file_count > 0, "batch output has no source comments");
    assert_eq!(percent_decode(&encoded_relative), relative);

    let bad_name = "missing 中文--scan.pdf";
    let bad_path = root.join(bad_name);
    write_file(&bad_path, b"placeholder");

    let run = run_markflash([bad_path.as_os_str()]);
    run.assert_code(1);
    run.assert_stdout_empty();
    let encoded_bad = percent_encode(bad_name);
    assert_eq!(
        run.stderr_utf8(),
        format!(
            "SKIP UNSUPPORTED {encoded_bad}\nsummary total=1 ok=0 warned=0 skipped=1 failed=0\n"
        )
    );
}

#[test]
fn existing_readonly_target_is_skipped_and_preserved() {
    let ws = temp_workspace();
    let root = canonical(ws.path());

    let source = root.join("guide.html");
    fs::copy(fixture_path("guide.html"), &source).expect("cannot copy HTML fixture");

    let target = root.join("report.md");
    write_file(&target, b"old content\n");
    set_readonly(&target, true);

    let run = run_markflash([source.as_os_str(), OsStr::new("-o"), target.as_os_str()]);
    let remaining = read_bytes(&target);
    set_readonly(&target, false);

    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "SKIP EXISTS guide.html\nsummary total=1 ok=0 warned=0 skipped=1 failed=0\n"
    );
    assert_eq!(remaining, b"old content\n");
    assert_no_temp_files(&root);
}

#[test]
fn write_failure_keeps_existing_files_and_leaves_no_temp() {
    let ws = temp_workspace();
    let root = canonical(ws.path());

    let source = root.join("guide.html");
    fs::copy(fixture_path("guide.html"), &source).expect("cannot copy HTML fixture");

    let blocker = root.join("blocker");
    write_file(&blocker, b"sentinel\n");

    let target = root.join("blocker/report.md");
    let run = run_markflash([source.as_os_str(), OsStr::new("-o"), target.as_os_str()]);

    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "FAIL IO guide.html\nsummary total=1 ok=0 warned=0 skipped=0 failed=1\n"
    );
    assert_eq!(read_bytes(&blocker), b"sentinel\n");
    assert!(!target.exists());
    assert_files_equal(&source, &fixture_path("guide.html"));
    assert_no_temp_files(&root);
}

#[cfg(unix)]
#[test]
fn unwritable_output_directory_fails_io_without_residue() {
    use std::os::unix::fs::PermissionsExt;

    let ws = temp_workspace();
    let root = canonical(ws.path());

    let source = root.join("guide.html");
    fs::copy(fixture_path("guide.html"), &source).expect("cannot copy HTML fixture");

    let locked = root.join("locked");
    fs::create_dir(&locked).expect("cannot create locked output directory");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555))
        .expect("cannot make output directory read-only");

    let probe = locked.join(".probe");
    if fs::write(&probe, b"x").is_ok() {
        let _ = fs::remove_file(&probe);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755))
            .expect("cannot restore output directory permissions");
        return;
    }

    let target = locked.join("report.md");
    let run = run_markflash([source.as_os_str(), OsStr::new("-o"), target.as_os_str()]);

    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755))
        .expect("cannot restore output directory permissions");

    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "FAIL IO guide.html\nsummary total=1 ok=0 warned=0 skipped=0 failed=1\n"
    );
    assert!(!target.exists());
    assert_no_temp_files(&locked);
}

#[cfg(unix)]
#[test]
fn symlink_directory_input_root_is_rejected() {
    use std::os::unix::fs::symlink;

    let ws = temp_workspace();
    let root = canonical(ws.path());

    let real = root.join("real");
    fs::create_dir(&real).expect("cannot create real input directory");
    let link = root.join("alias");
    symlink(&real, &link).expect("cannot create input-root symlink");

    let out = root.join("out");
    fs::create_dir(&out).expect("cannot create output directory");

    let run = run_markflash([link.as_os_str(), OsStr::new("-o"), out.as_os_str()]);
    run.assert_code(2);
    run.assert_stdout_empty();

    let stderr = run.stderr_utf8();
    assert!(!stderr.is_empty());
    assert!(!stderr.contains("summary total="));
    assert_eq!(
        fs::read_dir(&out)
            .expect("cannot inspect output directory")
            .count(),
        0
    );
}

#[cfg(unix)]
#[test]
fn batch_skips_symlinks_and_unix_sockets() {
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;

    let ws = temp_workspace();
    let root = canonical(ws.path());

    let inbox = root.join("inbox");
    fs::create_dir(&inbox).expect("cannot create input root");
    fs::copy(fixture_path("guide.html"), inbox.join("guide.html"))
        .expect("cannot copy HTML fixture");

    let external = root.join("external.docx");
    write_file(&external, b"external");

    let link = inbox.join("link.docx");
    symlink(&external, &link).expect("cannot create file symlink");

    let socket_path = inbox.join("sock.csv");
    let listener = UnixListener::bind(&socket_path).expect("cannot create unix socket");

    let out = root.join("out");
    fs::create_dir(&out).expect("cannot create output directory");

    let run = run_markflash([
        inbox.as_os_str(),
        OsStr::new("-o"),
        out.as_os_str(),
        OsStr::new("-j"),
        OsStr::new("2"),
    ]);

    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "SKIP SPECIAL link.docx\nSKIP SPECIAL sock.csv\nsummary total=3 ok=1 warned=0 skipped=2 failed=0\n"
    );

    assert_files_equal(&out.join("guide.html.md"), &expected_markdown_path("guide.html"));
    assert!(!out.join("link.docx.md").exists());
    assert!(!out.join("sock.csv.md").exists());
    assert_eq!(read_bytes(&external), b"external");
    assert!(fs::symlink_metadata(&link)
        .expect("cannot inspect symlink")
        .file_type()
        .is_symlink());
    assert_no_temp_files(&out);

    drop(listener);
}

#[cfg(unix)]
#[test]
fn output_symlink_escape_is_rejected_without_side_effect() {
    use std::os::unix::fs::symlink;

    let ws = temp_workspace();
    let root = canonical(ws.path());

    let inbox = root.join("inbox");
    let nested = inbox.join("sub");
    fs::create_dir_all(&nested).expect("cannot create nested input directory");
    fs::copy(fixture_path("guide.html"), nested.join("guide.html"))
        .expect("cannot copy HTML fixture");

    let outside = root.join("outside");
    fs::create_dir(&outside).expect("cannot create outside directory");

    let out = root.join("out");
    fs::create_dir(&out).expect("cannot create output directory");
    symlink(&outside, out.join("sub")).expect("cannot create output escape symlink");

    let run = run_markflash([
        inbox.as_os_str(),
        OsStr::new("-o"),
        out.as_os_str(),
        OsStr::new("-j"),
        OsStr::new("1"),
    ]);

    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "FAIL IO sub/guide.html\nsummary total=1 ok=0 warned=0 skipped=0 failed=1\n"
    );
    assert!(!outside.join("guide.html.md").exists());
    assert_no_temp_files(&out);
    assert_no_temp_files(&outside);
}

#[cfg(unix)]
#[test]
fn existing_symlink_target_is_skipped_and_not_followed() {
    use std::os::unix::fs::symlink;

    let ws = temp_workspace();
    let root = canonical(ws.path());

    let source = root.join("guide.html");
    fs::copy(fixture_path("guide.html"), &source).expect("cannot copy HTML fixture");

    let sentinel = root.join("sentinel.txt");
    write_file(&sentinel, b"keep");

    let target = root.join("report.md");
    symlink(&sentinel, &target).expect("cannot create target symlink");

    let run = run_markflash([source.as_os_str(), OsStr::new("-o"), target.as_os_str()]);

    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "SKIP EXISTS guide.html\nsummary total=1 ok=0 warned=0 skipped=1 failed=0\n"
    );
    assert_eq!(read_bytes(&sentinel), b"keep");
    assert!(fs::symlink_metadata(&target)
        .expect("cannot inspect target symlink")
        .file_type()
        .is_symlink());
    assert_no_temp_files(&root);
}

#[test]
fn concurrent_batch_isolates_bad_files_and_preserves_results() {
    let ws = temp_workspace();
    let root = canonical(ws.path());

    let inbox = root.join("inbox");
    fs::create_dir(&inbox).expect("cannot create input root");

    let good = [
        "brief.docx",
        "sales.xlsx",
        "talk.pptx",
        "guide.html",
        "data.csv",
    ];
    for &name in &good {
        fs::copy(fixture_path(name), inbox.join(name))
            .unwrap_or_else(|error| panic!("cannot copy fixture {name}: {error}"));
    }

    write_file(&inbox.join("a_bad.csv"), b"\"unterminated\n");
    write_file(&inbox.join("z_bad.docx"), b"broken");

    let out = root.join("out");
    fs::create_dir(&out).expect("cannot create output directory");

    let run = run_markflash([
        inbox.as_os_str(),
        OsStr::new("-o"),
        out.as_os_str(),
        OsStr::new("-j"),
        OsStr::new("4"),
    ]);

    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        concat!(
            "FAIL INVALID_CSV a_bad.csv\n",
            "FAIL INVALID_OOXML z_bad.docx\n",
            "summary total=7 ok=5 warned=0 skipped=0 failed=2\n"
        )
    );

    for &name in &good {
        let output = out.join(format!("{name}.md"));
        assert_files_equal(&output, &expected_markdown_path(name));
    }

    assert!(!out.join("a_bad.csv.md").exists());
    assert!(!out.join("z_bad.docx.md").exists());

    let snapshot: Vec<Vec<u8>> = good
        .iter()
        .map(|name| read_bytes(&out.join(format!("{name}.md"))))
        .collect();

    let second = run_markflash([
        inbox.as_os_str(),
        OsStr::new("-o"),
        out.as_os_str(),
        OsStr::new("-j"),
        OsStr::new("4"),
    ]);

    second.assert_code(1);
    second.assert_stdout_empty();
    assert_eq!(
        second.stderr_utf8(),
        concat!(
            "FAIL INVALID_CSV a_bad.csv\n",
            "SKIP EXISTS brief.docx\n",
            "SKIP EXISTS data.csv\n",
            "SKIP EXISTS guide.html\n",
            "SKIP EXISTS sales.xlsx\n",
            "SKIP EXISTS talk.pptx\n",
            "FAIL INVALID_OOXML z_bad.docx\n",
            "summary total=7 ok=0 warned=0 skipped=5 failed=2\n"
        )
    );

    for (index, &name) in good.iter().enumerate() {
        let output = out.join(format!("{name}.md"));
        assert_eq!(read_bytes(&output), snapshot[index]);
        assert_files_equal(&inbox.join(name), &fixture_path(name));
    }

    assert_eq!(read_bytes(&inbox.join("a_bad.csv")), b"\"unterminated\n");
    assert_eq!(read_bytes(&inbox.join("z_bad.docx")), b"broken");
    assert_no_temp_files(&out);
    assert_no_temp_files(&inbox);
}
