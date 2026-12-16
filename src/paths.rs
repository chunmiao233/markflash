use std::error::Error;
use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::model::DiagnosticPath;

macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])* pub enum $name { $($variant),+ }
        impl $name { pub const fn as_str(self) -> &'static str { match self { $(Self::$variant => $text),+ } } }
    };
}
macro_rules! error_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])* pub enum $name { $($variant),+ }
        impl fmt::Display for $name { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(match self { $(Self::$variant => $text),+ }) } }
        impl Error for $name {}
    };
}

text_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    InputFormat { Docx => "docx", Xlsx => "xlsx", Pptx => "pptx", Html => "html", Csv => "csv" }
}
impl InputFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "docx" => Some(Self::Docx),
            "xlsx" => Some(Self::Xlsx),
            "pptx" => Some(Self::Pptx),
            "html" | "htm" => Some(Self::Html),
            "csv" => Some(Self::Csv),
            _ => None,
        }
    }
}

error_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    RelPathError { Empty => "relative path is empty", NotRelative => "path is not a normalized relative path", NonUtf8 => "relative path is not valid UTF-8" }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceRel(PathBuf, String);
impl SourceRel {
    pub fn new(path: &Path) -> Result<Self, RelPathError> {
        let mut native = PathBuf::new();
        let mut slash = String::new();
        for component in path.components() {
            match component {
                Component::CurDir => {}
                Component::Normal(name) => {
                    let text = name.to_str().ok_or(RelPathError::NonUtf8)?;
                    if !slash.is_empty() {
                        slash.push('/');
                    }
                    slash.push_str(text);
                    native.push(name);
                }
                _ => return Err(RelPathError::NotRelative),
            }
        }
        if slash.is_empty() {
            Err(RelPathError::Empty)
        } else {
            Ok(Self(native, slash))
        }
    }
    pub fn as_path(&self) -> &Path {
        &self.0
    }
    pub fn as_slash(&self) -> &str {
        &self.1
    }
    pub fn encoded_location(&self) -> String {
        encode_location_path(&self.1)
    }
    pub fn sort_key(&self) -> &[u8] {
        self.1.as_bytes()
    }
    pub fn diagnostic_path(&self) -> DiagnosticPath {
        DiagnosticPath::new(self.encoded_location(), self.1.as_bytes().to_vec())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetFile {
    pub source: SourceRel,
    pub target: SourceRel,
    pub format: InputFormat,
}
impl TargetFile {
    pub fn new(source: SourceRel, format: InputFormat) -> Result<Self, RelPathError> {
        let mut native = source.0.clone();
        let file_name = native.file_name().ok_or(RelPathError::Empty)?.to_os_string();
        let mut mapped = file_name;
        mapped.push(".md");
        native.set_file_name(mapped);
        let slash = format!("{}.md", source.1);
        Ok(Self { source, target: SourceRel(native, slash), format })
    }
}

pub fn encode_location_path(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'/') {
            output.push(byte as char);
        } else {
            let _ = write!(output, "%{:02X}", byte);
        }
    }
    output
}

pub fn diagnostic_path_for_relative(relative: &Path) -> DiagnosticPath {
    if let Ok(valid) = SourceRel::new(relative) {
        return valid.diagnostic_path();
    }
    let mut text = relative.to_string_lossy().into_owned();
    if std::path::MAIN_SEPARATOR == '\\' {
        text = text.replace('\\', "/");
    }
    let display = encode_location_path(&text);
    DiagnosticPath::new(display, text.into_bytes())
}

pub fn diagnostic_path_for_file(path: &Path) -> DiagnosticPath {
    let name = path.file_name().unwrap_or(path.as_os_str());
    diagnostic_path_for_relative(Path::new(name))
}

fn invalid_path_error(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

pub fn resolve_real_location(path: &Path) -> io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let components: Vec<Component<'_>> = absolute.components().collect();
    if components.is_empty() {
        return Err(invalid_path_error("path has no components"));
    }
    let mut keep = components.len();
    let mut tail = Vec::new();
    loop {
        let probe: PathBuf = components[..keep]
            .iter()
            .map(|component| component.as_os_str())
            .collect();
        match fs::metadata(&probe) {
            Ok(metadata) => {
                if !tail.is_empty() && !metadata.is_dir() {
                    return Err(invalid_path_error("an existing path component is not a directory"));
                }
                let mut resolved = fs::canonicalize(&probe)?;
                for component in tail.iter().rev() {
                    match component {
                        Component::Normal(name) => resolved.push(name),
                        Component::CurDir => {}
                        Component::ParentDir => {
                            let _ = resolved.pop();
                        }
                        _ => return Err(invalid_path_error("cannot normalize path suffix")),
                    }
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let last = components[keep - 1].clone();
                if matches!(last, Component::RootDir | Component::Prefix(_)) {
                    return Err(error);
                }
                keep -= 1;
                tail.push(last);
            }
            Err(error) => return Err(error),
        }
    }
}

fn resolved_paths_overlap(first: &Path, second: &Path) -> bool {
    first == second || first.starts_with(second) || second.starts_with(first)
}

pub fn prepare_output_root(input_root: &Path, output_root: &Path) -> io::Result<PathBuf> {
    let real_input = fs::canonicalize(input_root)?;
    if !fs::metadata(&real_input)?.is_dir() {
        return Err(invalid_path_error("input root is not a directory"));
    }
    if output_root.as_os_str().is_empty() {
        return Err(invalid_path_error("output root path must not be empty"));
    }
    let predicted = resolve_real_location(output_root)?;
    if resolved_paths_overlap(&real_input, &predicted) {
        return Err(invalid_path_error("input root and output root must not overlap"));
    }
    fs::create_dir_all(output_root)?;
    if !fs::metadata(output_root)?.is_dir() {
        return Err(invalid_path_error("output root is not a directory"));
    }
    let established = fs::canonicalize(output_root)?;
    if resolved_paths_overlap(&real_input, &established) {
        return Err(invalid_path_error("input root and output root must not overlap"));
    }
    Ok(established)
}

#[derive(Debug)]
pub enum TargetError {
    OutsideRoot,
    NotDirectory,
    Io(io::Error),
}
impl fmt::Display for TargetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideRoot => f.write_str("target path escapes the output root through a link"),
            Self::NotDirectory => f.write_str("a target path component is not a directory"),
            Self::Io(error) => error.fmt(f),
        }
    }
}
impl Error for TargetError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}
impl From<io::Error> for TargetError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetStatus {
    Missing,
    Exists,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreparedTarget {
    Exists,
    Ready(PathBuf),
}

fn resolve_target(
    root: &Path,
    target: &SourceRel,
    create: bool,
) -> Result<Option<PathBuf>, TargetError> {
    let name = target.as_path().file_name().ok_or(TargetError::NotDirectory)?;
    let parent = resolve_parent(root, target, create)?;
    let path = parent.join(name);
    match fs::symlink_metadata(&path) {
        Ok(_) => Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Some(path)),
        Err(error) => Err(error.into()),
    }
}

pub fn inspect_target(root: &Path, target: &SourceRel) -> Result<TargetStatus, TargetError> {
    match resolve_target(root, target, false)? {
        Some(_) => Ok(TargetStatus::Missing),
        None => Ok(TargetStatus::Exists),
    }
}

pub fn prepare_target_parent(
    root: &Path,
    target: &SourceRel,
) -> Result<PreparedTarget, TargetError> {
    match resolve_target(root, target, true)? {
        Some(path) => Ok(PreparedTarget::Ready(path)),
        None => Ok(PreparedTarget::Exists),
    }
}

fn resolve_parent(root: &Path, target: &SourceRel, create: bool) -> Result<PathBuf, TargetError> {
    let root = fs::canonicalize(root)?;
    if !fs::metadata(&root)?.is_dir() {
        return Err(TargetError::NotDirectory);
    }
    let parent = target.as_path().parent().unwrap_or(Path::new(""));
    let resolved = resolve_real_location(&root.join(parent)).map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidInput {
            TargetError::NotDirectory
        } else {
            TargetError::Io(error)
        }
    })?;
    if !resolved.starts_with(&root) {
        return Err(TargetError::OutsideRoot);
    }
    match fs::metadata(&resolved) {
        Ok(metadata) if metadata.is_dir() => return Ok(resolved),
        Ok(_) => return Err(TargetError::NotDirectory),
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        Err(_) if !create => return Ok(resolved),
        Err(_) => {}
    }
    fs::create_dir_all(&resolved)?;
    Ok(fs::canonicalize(&resolved)?)
}
