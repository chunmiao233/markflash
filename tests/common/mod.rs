#![allow(dead_code)]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use tempfile::{Builder, TempDir};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub fn binary_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_markflash"))
}

pub fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn fixtures_dir() -> PathBuf {
    project_root().join("tests").join("fixtures")
}

pub fn expected_dir() -> PathBuf {
    project_root().join("tests").join("expected")
}

pub fn fixture_path(name: &str) -> PathBuf {
    fixtures_dir().join(name)
}

pub fn expected_markdown_path(name: &str) -> PathBuf {
    expected_dir().join(format!("{name}.md"))
}

pub fn temp_dir() -> TempDir {
    Builder::new()
        .prefix("markflash-tests-")
        .tempdir()
        .expect("failed to create temporary test directory")
}

pub struct TempWorkspace {
    dir: TempDir,
}

impl TempWorkspace {
    pub fn new() -> Self {
        Self { dir: temp_dir() }
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn join<P: AsRef<Path>>(&self, relative: P) -> PathBuf {
        self.path().join(relative)
    }

    pub fn mkdir<P: AsRef<Path>>(&self, relative: P) -> PathBuf {
        let path = self.join(relative);
        fs::create_dir_all(&path)
            .unwrap_or_else(|error| panic!("cannot create {}: {error}", path.display()));
        path
    }

    pub fn write<P: AsRef<Path>>(&self, relative: P, bytes: &[u8]) -> PathBuf {
        let path = self.join(relative);
        write_file(&path, bytes);
        path
    }

    pub fn write_text<P: AsRef<Path>>(&self, relative: P, text: &str) -> PathBuf {
        let path = self.join(relative);
        write_text(&path, text);
        path
    }
}

impl Default for TempWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

pub fn temp_workspace() -> TempWorkspace {
    TempWorkspace::new()
}

fn ensure_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .unwrap_or_else(|error| panic!("cannot create {}: {error}", parent.display()));
        }
    }
}

pub fn write_file(path: &Path, bytes: &[u8]) {
    ensure_parent(path);
    fs::write(path, bytes)
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
}

pub fn write_text(path: &Path, text: &str) {
    write_file(path, text.as_bytes());
}

pub fn read_bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

pub fn read_text(path: &Path) -> String {
    String::from_utf8(read_bytes(path))
        .unwrap_or_else(|error| panic!("{} is not valid UTF-8: {error}", path.display()))
}

pub fn assert_files_equal(left: &Path, right: &Path) {
    let left_bytes = read_bytes(left);
    let right_bytes = read_bytes(right);
    assert_eq!(
        left_bytes,
        right_bytes,
        "files differ: {} vs {}",
        left.display(),
        right.display()
    );
}

pub fn markflash_command() -> Command {
    Command::new(binary_path())
}

pub fn run_markflash<I, S>(args: I) -> CapturedRun
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut command = markflash_command();
    command.args(args);
    capture_command(command)
}

pub fn run_markflash_in<I, S>(cwd: &Path, args: I) -> CapturedRun
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut command = markflash_command();
    command.current_dir(cwd);
    command.args(args);
    capture_command(command)
}

pub fn capture_command(mut command: Command) -> CapturedRun {
    let program = command.get_program().to_os_string();
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("failed to run {program:?}: {error}"));
    CapturedRun {
        status: output.status,
        stdout: output.stdout,
        stderr: output.stderr,
    }
}

#[derive(Debug)]
pub struct CapturedRun {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl CapturedRun {
    pub fn exit_code(&self) -> Option<i32> {
        self.status.code()
    }

    pub fn success(&self) -> bool {
        self.status.success()
    }

    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }

    pub fn stdout_utf8(&self) -> &str {
        std::str::from_utf8(&self.stdout).expect("markflash stdout is not valid UTF-8")
    }

    pub fn stderr_utf8(&self) -> &str {
        std::str::from_utf8(&self.stderr).expect("markflash stderr is not valid UTF-8")
    }

    pub fn assert_code(&self, expected: i32) {
        let actual = self.exit_code();
        assert_eq!(
            actual,
            Some(expected),
            "expected exit code {expected}, got {actual:?}\nstdout:\n{}\nstderr:\n{}",
            self.stdout_text(),
            self.stderr_text()
        );
    }

    pub fn assert_success(&self) {
        assert!(
            self.success(),
            "expected success, got exit code {:?}\nstdout:\n{}\nstderr:\n{}",
            self.exit_code(),
            self.stdout_text(),
            self.stderr_text()
        );
    }

    pub fn assert_stdout_empty(&self) {
        assert!(
            self.stdout.is_empty(),
            "expected empty stdout, got:\n{}",
            self.stdout_text()
        );
    }
}

pub type ZipParts = BTreeMap<String, Vec<u8>>;

pub fn read_zip_parts(path: &Path) -> ZipParts {
    let file = fs::File::open(path)
        .unwrap_or_else(|error| panic!("cannot open ZIP {}: {error}", path.display()));
    let mut archive = ZipArchive::new(file)
        .unwrap_or_else(|error| panic!("cannot read ZIP {}: {error}", path.display()));

    let mut parts = ZipParts::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap_or_else(|error| {
            panic!(
                "cannot read ZIP entry {index} from {}: {error}",
                path.display()
            )
        });
        let name = entry.name().to_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap_or_else(|error| {
            panic!(
                "cannot extract ZIP part {name} from {}: {error}",
                path.display()
            )
        });
        parts.insert(name, bytes);
    }
    parts
}

pub fn write_zip_parts(path: &Path, parts: &ZipParts) {
    ensure_parent(path);
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));

    for (name, bytes) in parts {
        let method = if name.ends_with('/') {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let options = SimpleFileOptions::default().compression_method(method);
        writer
            .start_file(name.as_str(), options)
            .unwrap_or_else(|error| panic!("cannot start ZIP part {name}: {error}"));
        writer
            .write_all(bytes)
            .unwrap_or_else(|error| panic!("cannot write ZIP part {name}: {error}"));
    }

    let cursor = writer
        .finish()
        .unwrap_or_else(|error| panic!("cannot finish ZIP {}: {error}", path.display()));
    fs::write(path, cursor.into_inner())
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
}

pub fn edit_zip(src: &Path, dst: &Path, edit: impl FnOnce(&mut ZipParts)) {
    let mut parts = read_zip_parts(src);
    edit(&mut parts);
    write_zip_parts(dst, &parts);
}

pub fn replace_zip_part(src: &Path, dst: &Path, part: &str, bytes: &[u8]) -> bool {
    let mut parts = read_zip_parts(src);
    let existed = parts.insert(part.to_owned(), bytes.to_vec()).is_some();
    write_zip_parts(dst, &parts);
    existed
}

pub fn remove_zip_part(src: &Path, dst: &Path, part: &str) -> bool {
    let mut parts = read_zip_parts(src);
    let removed = parts.remove(part).is_some();
    write_zip_parts(dst, &parts);
    removed
}

pub fn transform_zip_part(
    src: &Path,
    dst: &Path,
    part: &str,
    transform: impl FnOnce(&[u8]) -> Vec<u8>,
) {
    let mut parts = read_zip_parts(src);
    let original = parts
        .get(part)
        .unwrap_or_else(|| panic!("ZIP {} has no part {part}", src.display()))
        .clone();
    let replacement = transform(&original);
    parts.insert(part.to_owned(), replacement);
    write_zip_parts(dst, &parts);
}

pub fn modify_zip_part(
    src: &Path,
    dst: &Path,
    part: &str,
    modify: impl FnOnce(&mut Vec<u8>),
) {
    let mut parts = read_zip_parts(src);
    let contents = parts
        .get_mut(part)
        .unwrap_or_else(|| panic!("ZIP {} has no part {part}", src.display()));
    modify(contents);
    write_zip_parts(dst, &parts);
}

pub fn zip_part(path: &Path, part: &str) -> Option<Vec<u8>> {
    read_zip_parts(path).remove(part)
}

pub fn zip_part_names(path: &Path) -> Vec<String> {
    read_zip_parts(path).into_keys().collect()
}

fn remove_required_part(src: &Path, dst: &Path, part: &str) {
    let mut parts = read_zip_parts(src);
    assert!(
        parts.remove(part).is_some(),
        "ZIP {} has no part {part}",
        src.display()
    );
    write_zip_parts(dst, &parts);
}

pub fn create_broken_docx(path: &Path) {
    write_file(path, b"broken");
}

pub fn derive_docx_missing_main_document(src: &Path, dst: &Path) {
    remove_required_part(src, dst, "word/document.xml");
}

pub fn derive_docx_missing_numbering(src: &Path, dst: &Path) {
    remove_required_part(src, dst, "word/numbering.xml");
}

pub fn derive_docx_broken_numbering(src: &Path, dst: &Path) {
    derive_docx_missing_numbering(src, dst);
}

pub fn derive_docx_missing_styles(src: &Path, dst: &Path) {
    remove_required_part(src, dst, "word/styles.xml");
}

pub fn derive_docx_broken_numbering_relationship(src: &Path, dst: &Path) {
    const RELS_PART: &str = "word/_rels/document.xml.rels";
    let mut parts = read_zip_parts(src);
    let raw = parts
        .get(RELS_PART)
        .unwrap_or_else(|| panic!("ZIP {} has no part {RELS_PART}", src.display()));
    let (text, encoding) = decode_text(raw);

    let type_pos = text
        .find("/relationships/numbering")
        .unwrap_or_else(|| panic!("document relationships contain no numbering relationship"));
    let tag_start = text[..type_pos]
        .rfind('<')
        .unwrap_or_else(|| panic!("cannot locate numbering Relationship tag"));
    let tag_end = find_tag_end(&text, tag_start + 1);
    let tag = &text[tag_start..tag_end + 1];
    let updated_tag = replace_xml_attribute(tag, "Target", "missing-numbering.xml")
        .unwrap_or_else(|| panic!("numbering Relationship has no Target attribute"));

    let mut edited = text;
    edited.replace_range(tag_start..tag_end + 1, &updated_tag);
    parts.insert(RELS_PART.to_owned(), encode_text(&edited, encoding));
    write_zip_parts(dst, &parts);
}

fn is_worksheet_part(name: &str) -> bool {
    name.starts_with("xl/worksheets/")
        && name.ends_with(".xml")
        && !name.contains("/_rels/")
}

pub fn derive_xlsx_clear_formula_cache(src: &Path, dst: &Path) -> usize {
    let mut parts = read_zip_parts(src);
    let mut removed = 0;

    for (name, data) in &mut parts {
        if is_worksheet_part(name) {
            let (updated, count) = clear_formula_cache_xml(data.as_slice());
            *data = updated;
            removed += count;
        }
    }

    assert!(
        removed > 0,
        "XLSX {} contains no formula cache to remove",
        src.display()
    );
    write_zip_parts(dst, &parts);
    removed
}

pub fn derive_xlsx_missing_worksheet(src: &Path, dst: &Path) -> String {
    let mut parts = read_zip_parts(src);
    let part = parts
        .keys()
        .find(|name| is_worksheet_part(name))
        .cloned()
        .unwrap_or_else(|| panic!("XLSX {} contains no worksheet part", src.display()));
    parts.remove(&part);
    write_zip_parts(dst, &parts);
    part
}

pub fn derive_xlsx_missing_workbook(src: &Path, dst: &Path) {
    remove_required_part(src, dst, "xl/workbook.xml");
}

pub fn derive_xlsx_missing_shared_strings(src: &Path, dst: &Path) {
    remove_required_part(src, dst, "xl/sharedStrings.xml");
}

fn is_slide_part(name: &str) -> bool {
    name.starts_with("ppt/slides/")
        && name.ends_with(".xml")
        && !name.contains("/_rels/")
}

fn is_notes_slide_part(name: &str) -> bool {
    name.starts_with("ppt/notesSlides/")
        && name.ends_with(".xml")
        && !name.contains("/_rels/")
}

pub fn derive_pptx_missing_slide(src: &Path, dst: &Path) -> String {
    let mut parts = read_zip_parts(src);
    let part = parts
        .keys()
        .find(|name| is_slide_part(name))
        .cloned()
        .unwrap_or_else(|| panic!("PPTX {} contains no slide part", src.display()));
    parts.remove(&part);
    write_zip_parts(dst, &parts);
    part
}

pub fn derive_pptx_missing_notes(src: &Path, dst: &Path) -> usize {
    let mut parts = read_zip_parts(src);
    let targets: Vec<String> = parts
        .keys()
        .filter(|name| is_notes_slide_part(name))
        .cloned()
        .collect();
    assert!(
        !targets.is_empty(),
        "PPTX {} contains no notes slide part",
        src.display()
    );
    let removed = targets.len();
    for target in targets {
        parts.remove(&target);
    }
    write_zip_parts(dst, &parts);
    removed
}

pub fn derive_pptx_missing_presentation(src: &Path, dst: &Path) {
    remove_required_part(src, dst, "ppt/presentation.xml");
}

fn clear_formula_cache_xml(bytes: &[u8]) -> (Vec<u8>, usize) {
    let (text, encoding) = decode_text(bytes);
    let mut position = 0;
    let mut stack: Vec<TagFrame> = Vec::new();
    let mut active_cell: Option<CellState> = None;
    let mut ranges: Vec<(usize, usize)> = Vec::new();

    while let Some(relative) = text[position..].find('<') {
        let start = position + relative;

        if let Some(next) = skip_non_element(&text, start) {
            position = next;
            continue;
        }

        let end = find_tag_end(&text, start + 1);
        let inside = &text[start + 1..end];

        if let Some(close_body) = inside.strip_prefix('/') {
            let close_name = local_name(parse_tag_name(close_body)).to_owned();
            let frame = stack.pop().unwrap_or_else(|| {
                panic!("unexpected closing XML tag </{close_name}>")
            });
            assert_eq!(
                frame.name.as_str(),
                close_name.as_str(),
                "mismatched XML closing tag"
            );

            if frame.name.as_str() == "v"
                && stack
                    .last()
                    .is_some_and(|entry| entry.name.as_str() == "c")
            {
                if let Some(cell) = active_cell.as_mut() {
                    cell.cache_ranges.push((frame.start, end + 1));
                }
            }

            if frame.name.as_str() == "c" {
                if let Some(cell) = active_cell.take() {
                    if cell.start == frame.start && cell.has_formula {
                        ranges.extend(cell.cache_ranges);
                    }
                }
            }
        } else {
            let self_closing = inside.trim_end().ends_with('/');
            let name = local_name(parse_tag_name(inside)).to_owned();
            let parent_is_cell = stack
                .last()
                .is_some_and(|entry| entry.name.as_str() == "c");

            if name.as_str() == "c" {
                if !self_closing {
                    active_cell = Some(CellState {
                        start,
                        has_formula: false,
                        cache_ranges: Vec::new(),
                    });
                }
            } else if parent_is_cell {
                if let Some(cell) = active_cell.as_mut() {
                    if name.as_str() == "f" {
                        cell.has_formula = true;
                    } else if name.as_str() == "v" && self_closing {
                        cell.cache_ranges.push((start, end + 1));
                    }
                }
            }

            if !self_closing {
                stack.push(TagFrame { name, start });
            }
        }

        position = end + 1;
    }

    assert!(
        stack.is_empty(),
        "unclosed XML elements while clearing formula caches"
    );

    ranges.sort_by(|left, right| right.0.cmp(&left.0));
    let removed = ranges.len();
    let mut edited = text;
    for (start, end) in ranges {
        edited.replace_range(start..end, "");
    }

    (encode_text(&edited, encoding), removed)
}

struct TagFrame {
    name: String,
    start: usize,
}

struct CellState {
    start: usize,
    has_formula: bool,
    cache_ranges: Vec<(usize, usize)>,
}

fn parse_tag_name(body: &str) -> &str {
    let body = body.trim_start_matches(|character: char| character.is_ascii_whitespace());
    let end = body
        .find(|character: char| character.is_ascii_whitespace() || character == '/')
        .unwrap_or(body.len());
    &body[..end]
}

fn local_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

fn find_tag_end(text: &str, from: usize) -> usize {
    let bytes = text.as_bytes();
    let mut quote = None;
    let mut index = from;

    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(active_quote) = quote {
            if byte == active_quote {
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

fn skip_non_element(text: &str, start: usize) -> Option<usize> {
    let rest = &text[start..];

    if rest.starts_with("<!--") {
        let offset = rest
            .find("-->")
            .unwrap_or_else(|| panic!("unterminated XML comment"));
        return Some(start + offset + 3);
    }

    if rest.starts_with("<![CDATA[") {
        let offset = rest
            .find("]]>")
            .unwrap_or_else(|| panic!("unterminated XML CDATA section"));
        return Some(start + offset + 3);
    }

    if rest.starts_with("<?") {
        let offset = rest
            .find("?>")
            .unwrap_or_else(|| panic!("unterminated XML processing instruction"));
        return Some(start + offset + 2);
    }

    if rest.starts_with("<!") {
        return Some(find_tag_end(text, start + 2) + 1);
    }

    None
}

fn replace_xml_attribute(tag: &str, attribute: &str, value: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{attribute}={quote}");
        if let Some(offset) = tag.find(&needle) {
            let value_start = offset + needle.len();
            let remainder = &tag[value_start..];
            let value_len = remainder.find(quote)?;
            let mut result = String::with_capacity(tag.len() + value.len());
            result.push_str(&tag[..value_start]);
            result.push_str(value);
            result.push_str(&tag[value_start + value_len + 1..]);
            return Some(result);
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

pub fn decode_text(bytes: &[u8]) -> (String, TextEncoding) {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        let text = String::from_utf8(rest.to_vec())
            .unwrap_or_else(|error| panic!("invalid UTF-8 after BOM: {error}"));
        return (text, TextEncoding::Utf8Bom);
    }

    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return (decode_utf16(rest, true), TextEncoding::Utf16Le);
    }

    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return (decode_utf16(rest, false), TextEncoding::Utf16Be);
    }

    let text = String::from_utf8(bytes.to_vec())
        .unwrap_or_else(|error| panic!("invalid UTF-8: {error}"));
    (text, TextEncoding::Utf8)
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    if bytes.len() & 1 != 0 {
        panic!("UTF-16 byte sequence has odd length");
    }

    let units = bytes.chunks_exact(2).map(|chunk| {
        let pair = [chunk[0], chunk[1]];
        if little_endian {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    });

    char::decode_utf16(units)
        .map(|result| result.unwrap_or_else(|error| panic!("invalid UTF-16: {error}")))
        .collect()
}

pub fn encode_text(text: &str, encoding: TextEncoding) -> Vec<u8> {
    match encoding {
        TextEncoding::Utf8 => text.as_bytes().to_vec(),
        TextEncoding::Utf8Bom => {
            let mut bytes = Vec::with_capacity(text.len() + 3);
            bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            bytes.extend_from_slice(text.as_bytes());
            bytes
        }
        TextEncoding::Utf16Le => encode_utf16(text, true),
        TextEncoding::Utf16Be => encode_utf16(text, false),
    }
}

fn encode_utf16(text: &str, little_endian: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() * 2 + 2);
    if little_endian {
        bytes.extend_from_slice(&[0xFF, 0xFE]);
    } else {
        bytes.extend_from_slice(&[0xFE, 0xFF]);
    }

    for unit in text.encode_utf16() {
        let pair = if little_endian {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        };
        bytes.extend_from_slice(&pair);
    }
    bytes
}

pub fn write_with_encoding(path: &Path, text: &str, encoding: TextEncoding) {
    write_file(path, &encode_text(text, encoding));
}

pub fn write_utf8_bom(path: &Path, text: &str) {
    write_with_encoding(path, text, TextEncoding::Utf8Bom);
}

pub fn write_utf16le_bom(path: &Path, text: &str) {
    write_with_encoding(path, text, TextEncoding::Utf16Le);
}

pub fn write_utf16be_bom(path: &Path, text: &str) {
    write_with_encoding(path, text, TextEncoding::Utf16Be);
}
