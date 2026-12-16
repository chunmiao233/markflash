mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[cfg(unix)]
use std::os::unix::fs::symlink;

use common::{
    expected_markdown_path, fixture_path, read_bytes, read_text, run_markflash_in, temp_workspace,
    CapturedRun, TempWorkspace,
};

const MIXED_STDERR: &str = concat!(
    "FAIL INVALID_OOXML bad.docx\n",
    "SKIP UNSUPPORTED scan.pdf\n",
    "summary total=7 ok=5 warned=0 skipped=1 failed=1\n"
);

const RERUN_STDERR: &str = concat!(
    "FAIL INVALID_OOXML bad.docx\n",
    "SKIP EXISTS data.csv\n",
    "SKIP EXISTS guide.html\n",
    "SKIP EXISTS office/deck/talk.PPTX\n",
    "SKIP EXISTS office/plan.docx\n",
    "SKIP EXISTS office/plan.xlsx\n",
    "SKIP UNSUPPORTED scan.pdf\n",
    "summary total=7 ok=0 warned=0 skipped=6 failed=1\n"
);

fn copy_fixture(workspace: &TempWorkspace, fixture: &str, relative: &str) {
    let bytes = read_bytes(&fixture_path(fixture));
    workspace.write(relative, &bytes);
}

fn build_mixed_inbox(workspace: &TempWorkspace) {
    copy_fixture(workspace, "brief.docx", "inbox/office/plan.docx");
    copy_fixture(workspace, "sales.xlsx", "inbox/office/plan.xlsx");
    copy_fixture(
        workspace,
        "talk.pptx",
        "inbox/office/deck/talk.PPTX",
    );
    copy_fixture(workspace, "guide.html", "inbox/guide.html");
    copy_fixture(workspace, "data.csv", "inbox/data.csv");
    workspace.write("inbox/bad.docx", b"broken");
    workspace.write("inbox/scan.pdf", b"placeholder");
}

fn tree_entries(root: &Path) -> BTreeSet<String> {
    let mut entries = BTreeSet::new();
    if !root.exists() {
        return entries;
    }
    assert!(
        root.is_dir(),
        "expected a directory at {}",
        root.display()
    );
    collect_tree(root, root, &mut entries);
    entries
}

fn collect_tree(root: &Path, directory: &Path, entries: &mut BTreeSet<String>) {
    let children = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", directory.display()));

    for child in children {
        let child = child.unwrap_or_else(|error| {
            panic!("cannot read directory entry in {}: {error}", directory.display())
        });
        let file_type = child.file_type().unwrap_or_else(|error| {
            panic!("cannot read file type in {}: {error}", directory.display())
        });
        let path = child.path();
        let relative = path
            .strip_prefix(root)
            .unwrap_or_else(|error| panic!("cannot relativize {}: {error}", path.display()));
        let mut label = relative.to_string_lossy().replace('\\', "/");

        if file_type.is_dir() {
            label.push('/');
            entries.insert(label);
            collect_tree(root, &path, entries);
        } else {
            entries.insert(label);
        }
    }
}

fn markdown_files(root: &Path) -> BTreeSet<String> {
    tree_entries(root)
        .into_iter()
        .filter(|entry| entry.ends_with(".md"))
        .collect()
}

fn assert_tree_exact(root: &Path, expected: &[&str]) {
    let actual = tree_entries(root);
    let expected: BTreeSet<String> = expected.iter().map(|entry| (*entry).to_owned()).collect();
    assert_eq!(
        actual,
        expected,
        "unexpected output tree at {}",
        root.display()
    );
}

fn assert_trees_equal(left: &Path, right: &Path) {
    let left_entries = tree_entries(left);
    let right_entries = tree_entries(right);
    assert_eq!(
        left_entries, right_entries,
        "trees differ: {} vs {}",
        left.display(),
        right.display()
    );

    for entry in &left_entries {
        if entry.ends_with('/') {
            continue;
        }
        let left_bytes = read_bytes(&left.join(entry.as_str()));
        let right_bytes = read_bytes(&right.join(entry.as_str()));
        assert_eq!(
            left_bytes,
            right_bytes,
            "output differs for {}",
            entry
        );
    }
}

fn assert_file_bytes(path: &Path, expected: &[u8]) {
    let actual = read_bytes(path);
    assert_eq!(
        actual.as_slice(),
        expected,
        "unexpected contents for {}",
        path.display()
    );
}

fn expected_with_file(
    expected_fixture: &str,
    baseline_file: &str,
    relative_file: &str,
) -> Vec<u8> {
    let text = read_text(&expected_markdown_path(expected_fixture));
    let needle = format!("file={baseline_file}");
    let replacement = format!("file={relative_file}");
    assert!(
        text.contains(needle.as_str()),
        "baseline {} does not contain {needle}",
        expected_fixture
    );
    text.replace(needle.as_str(), replacement.as_str())
        .into_bytes()
}

fn assert_mixed_tree_and_contents(root: &Path) {
    assert_tree_exact(
        root,
        &[
            "data.csv.md",
            "guide.html.md",
            "office/",
            "office/deck/",
            "office/deck/talk.PPTX.md",
            "office/plan.docx.md",
            "office/plan.xlsx.md",
        ],
    );

    assert_file_bytes(
        &root.join("data.csv.md"),
        &expected_with_file("data.csv", "data.csv", "data.csv"),
    );
    assert_file_bytes(
        &root.join("guide.html.md"),
        &expected_with_file("guide.html", "guide.html", "guide.html"),
    );

    let office = root.join("office");
    assert_file_bytes(
        &office.join("plan.docx.md"),
        &expected_with_file("brief.docx", "brief.docx", "office/plan.docx"),
    );
    assert_file_bytes(
        &office.join("plan.xlsx.md"),
        &expected_with_file("sales.xlsx", "sales.xlsx", "office/plan.xlsx"),
    );
    assert_file_bytes(
        &office
            .join("deck")
            .join("talk.PPTX.md"),
        &expected_with_file(
            "talk.pptx",
            "talk.pptx",
            "office/deck/talk.PPTX",
        ),
    );
}

fn assert_run(run: &CapturedRun, expected_code: i32, expected_stderr: &str) {
    run.assert_code(expected_code);
    run.assert_stdout_empty();
    assert_eq!(run.stderr_utf8(), expected_stderr, "unexpected stderr");
}

fn assert_invalid_batch(workspace: &TempWorkspace, args: &[&str]) {
    let before = markdown_files(workspace.path());
    let run = run_markflash_in(workspace.path(), args.iter().copied());

    run.assert_code(2);
    run.assert_stdout_empty();

    let stderr = run.stderr_utf8();
    assert!(
        !stderr.trim().is_empty(),
        "expected an error reason on stderr"
    );
    assert!(
        !stderr.contains("summary total="),
        "unexpected summary on stderr: {stderr}"
    );

    let after = markdown_files(workspace.path());
    assert_eq!(
        after, before,
        "invalid invocation must not create Markdown files"
    );
}

#[test]
fn batch_parallel_and_serial_match_baselines() {
    let workspace = temp_workspace();
    build_mixed_inbox(&workspace);

    let parallel = run_markflash_in(
        workspace.path(),
        ["inbox", "-o", "out-four", "-j", "4"],
    );
    assert_run(&parallel, 1, MIXED_STDERR);
    let out_four = workspace.join("out-four");
    assert_mixed_tree_and_contents(&out_four);

    let serial = run_markflash_in(
        workspace.path(),
        ["inbox", "-o", "out-one", "-j", "1"],
    );
    assert_run(&serial, 1, MIXED_STDERR);
    let out_one = workspace.join("out-one");
    assert_mixed_tree_and_contents(&out_one);

    assert_eq!(parallel.stderr, serial.stderr);
    assert_trees_equal(&out_four, &out_one);
}

#[test]
fn rerun_skips_existing_without_modifying_and_succeeds_after_bad_removed() {
    let workspace = temp_workspace();
    build_mixed_inbox(&workspace);

    let out = workspace.join("out");
    let first = run_markflash_in(
        workspace.path(),
        ["inbox", "-o", "out", "-j", "4"],
    );
    assert_run(&first, 1, MIXED_STDERR);
    assert_mixed_tree_and_contents(&out);

    let mut snapshots = Vec::new();
    for relative in [
        "data.csv.md",
        "guide.html.md",
        "office/deck/talk.PPTX.md",
        "office/plan.docx.md",
        "office/plan.xlsx.md",
    ] {
        let path = out.join(relative);
        let bytes = read_bytes(&path);
        let modified = fs::metadata(&path)
            .unwrap_or_else(|error| panic!("cannot stat {}: {error}", path.display()))
            .modified()
            .unwrap_or_else(|error| panic!("cannot read mtime for {}: {error}", path.display()));
        snapshots.push((path, bytes, modified));
    }

    let second = run_markflash_in(
        workspace.path(),
        ["inbox", "-o", "out", "-j", "4"],
    );
    assert_run(&second, 1, RERUN_STDERR);
    assert_mixed_tree_and_contents(&out);

    for (path, bytes, modified) in snapshots {
        assert_file_bytes(&path, &bytes);
        let after = fs::metadata(&path)
            .unwrap_or_else(|error| panic!("cannot stat {}: {error}", path.display()))
            .modified()
            .unwrap_or_else(|error| panic!("cannot read mtime for {}: {error}", path.display()));
        assert_eq!(
            after,
            modified,
            "{} was modified by an existence-only rerun",
            path.display()
        );
    }

    fs::remove_file(workspace.join("inbox/bad.docx")).expect("cannot remove bad.docx");
    fs::remove_file(workspace.join("inbox/scan.pdf")).expect("cannot remove scan.pdf");

    let clean = run_markflash_in(
        workspace.path(),
        ["inbox", "-o", "out-clean", "-j", "4"],
    );
    assert_run(
        &clean,
        0,
        "summary total=5 ok=5 warned=0 skipped=0 failed=0\n",
    );

    let out_clean = workspace.join("out-clean");
    assert_mixed_tree_and_contents(&out_clean);
    assert_trees_equal(&out, &out_clean);
}

#[test]
fn empty_batch_creates_empty_output_root_and_zero_summary() {
    let workspace = temp_workspace();
    workspace.mkdir("inbox");

    let run = run_markflash_in(
        workspace.path(),
        ["inbox", "-o", "out", "-j", "2"],
    );
    assert_run(
        &run,
        0,
        "summary total=0 ok=0 warned=0 skipped=0 failed=0\n",
    );

    let out = workspace.join("out");
    assert!(
        out.is_dir(),
        "output root {} was not created",
        out.display()
    );
    assert_tree_exact(&out, &[]);
}

#[test]
fn invalid_batch_paths_exit_two_without_conversion() {
    let workspace = temp_workspace();
    copy_fixture(&workspace, "brief.docx", "inbox/plan.docx");

    assert_invalid_batch(&workspace, &["inbox"]);
    assert_invalid_batch(&workspace, &["inbox", "-o", "inbox/out", "-j", "2"]);
    assert_invalid_batch(&workspace, &["inbox", "-o", "inbox", "-j", "2"]);
    assert_invalid_batch(&workspace, &["inbox", "-o", "out-zero", "-j", "0"]);
    assert_invalid_batch(
        &workspace,
        &["does-not-exist", "-o", "out-missing", "-j", "2"],
    );

    workspace.write("out-file", b"not a directory");
    assert_invalid_batch(&workspace, &["inbox", "-o", "out-file", "-j", "2"]);
    assert_file_bytes(&workspace.join("out-file"), b"not a directory");

    workspace.write("blocked", b"blocked");
    assert_invalid_batch(&workspace, &["inbox", "-o", "blocked/out", "-j", "2"]);

    let nested = temp_workspace();
    copy_fixture(
        &nested,
        "brief.docx",
        "container/inbox/plan.docx",
    );
    assert_invalid_batch(
        &nested,
        &["container/inbox", "-o", "container", "-j", "2"],
    );
}

#[cfg(unix)]
#[test]
fn symlink_entries_are_skipped_and_existing_output_symlink_is_preserved() {
    let workspace = temp_workspace();
    copy_fixture(&workspace, "brief.docx", "inbox/good.docx");
    copy_fixture(&workspace, "brief.docx", "outside/inner.docx");

    symlink("good.docx", workspace.join("inbox/alias.docx"))
        .expect("cannot create file symlink");
    symlink(
        workspace.join("outside"),
        workspace.join("inbox/linked"),
    )
    .expect("cannot create directory symlink");

    let run = run_markflash_in(
        workspace.path(),
        ["inbox", "-o", "out", "-j", "2"],
    );
    assert_run(
        &run,
        1,
        concat!(
            "SKIP SPECIAL alias.docx\n",
            "SKIP SPECIAL linked\n",
            "summary total=3 ok=1 warned=0 skipped=2 failed=0\n"
        ),
    );

    let out = workspace.join("out");
    assert_tree_exact(&out, &["good.docx.md"]);
    assert_file_bytes(
        &out.join("good.docx.md"),
        &expected_with_file("brief.docx", "brief.docx", "good.docx"),
    );

    let root_workspace = temp_workspace();
    copy_fixture(
        &root_workspace,
        "brief.docx",
        "target-root/good.docx",
    );
    symlink(
        root_workspace.join("target-root"),
        root_workspace.join("inbox-link"),
    )
    .expect("cannot create input root symlink");
    assert_invalid_batch(
        &root_workspace,
        &["inbox-link", "-o", "out", "-j", "2"],
    );

    let existing_workspace = temp_workspace();
    copy_fixture(
        &existing_workspace,
        "brief.docx",
        "inbox/plan.docx",
    );
    existing_workspace.mkdir("out");
    existing_workspace.write("outside.txt", b"preserve");
    symlink(
        existing_workspace.join("outside.txt"),
        existing_workspace.join("out/plan.docx.md"),
    )
    .expect("cannot create output symlink");

    let existing_run = run_markflash_in(
        existing_workspace.path(),
        ["inbox", "-o", "out", "-j", "1"],
    );
    assert_run(
        &existing_run,
        1,
        concat!(
            "SKIP EXISTS plan.docx\n",
            "summary total=1 ok=0 warned=0 skipped=1 failed=0\n"
        ),
    );

    let existing_out = existing_workspace.join("out");
    assert_tree_exact(&existing_out, &["plan.docx.md"]);
    let output_link = existing_out.join("plan.docx.md");
    assert!(
        fs::symlink_metadata(&output_link)
            .expect("cannot stat output symlink")
            .file_type()
            .is_symlink(),
        "existing output symlink was replaced"
    );
    assert_file_bytes(&existing_workspace.join("outside.txt"), b"preserve");
}

#[cfg(unix)]
#[test]
fn output_directory_symlink_does_not_escape_tree() {
    let workspace = temp_workspace();
    copy_fixture(
        &workspace,
        "brief.docx",
        "inbox/office/plan.docx",
    );
    workspace.mkdir("out");
    workspace.mkdir("outside");
    symlink(
        workspace.join("outside"),
        workspace.join("out/office"),
    )
    .expect("cannot create output directory symlink");

    let run = run_markflash_in(
        workspace.path(),
        ["inbox", "-o", "out", "-j", "1"],
    );
    assert!(
        matches!(run.exit_code(), Some(1) | Some(2)),
        "unexpected exit code {:?} for output directory symlink escape",
        run.exit_code()
    );
    run.assert_stdout_empty();
    assert!(
        !run.stderr_utf8().trim().is_empty(),
        "expected diagnostic for output directory symlink"
    );
    assert_tree_exact(&workspace.join("outside"), &[]);
}

#[test]
fn ascii_case_collisions_fail_whole_group() {
    let workspace = temp_workspace();
    copy_fixture(&workspace, "brief.docx", "inbox/Plan.docx");
    copy_fixture(&workspace, "brief.docx", "inbox/plan.docx");

    let names: BTreeSet<String> = fs::read_dir(workspace.join("inbox"))
        .expect("cannot read inbox")
        .map(|entry| {
            entry
                .expect("cannot read inbox entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();

    if !names.contains("Plan.docx") || !names.contains("plan.docx") {
        eprintln!("skipping ASCII case collision test on case-insensitive filesystem");
        return;
    }

    let run = run_markflash_in(
        workspace.path(),
        ["inbox", "-o", "out", "-j", "2"],
    );
    assert_run(
        &run,
        1,
        concat!(
            "FAIL COLLISION Plan.docx\n",
            "FAIL COLLISION plan.docx\n",
            "summary total=2 ok=0 warned=0 skipped=0 failed=2\n"
        ),
    );
    assert_tree_exact(&workspace.join("out"), &[]);
}
