use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;

macro_rules! code_enums {
    ($($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? })+) => {$(
        $(#[$meta])* pub enum $name { $($variant),+ }
        impl $name { pub const fn as_str(self) -> &'static str { match self { $(Self::$variant => $text),+ } } }
        impl fmt::Display for $name { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) } }
    )+};
}
code_enums! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    WarningCode { Empty => "EMPTY", Style => "STYLE", Numbering => "NUMBERING", Link => "LINK", NoCache => "NO_CACHE", SharedString => "SHARED_STRING", Notes => "NOTES", Ragged => "RAGGED" }
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    FailureCode { InvalidOoxml => "INVALID_OOXML", InvalidHtml => "INVALID_HTML", InvalidCsv => "INVALID_CSV", Encoding => "ENCODING", Limit => "LIMIT", Io => "IO", Internal => "INTERNAL", Path => "PATH", Collision => "COLLISION" }
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    SkipCode { Exists => "EXISTS", Unsupported => "UNSUPPORTED", Special => "SPECIAL" }
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    DiagnosticLevel { Warn => "WARN", Skip => "SKIP", Fail => "FAIL" }
}
impl std::error::Error for FailureCode {}

macro_rules! diag_code {
    ($($variant:ident($ty:ident) => $level:ident),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum DiagnosticCode { $($variant($ty)),+ }
        impl DiagnosticCode {
            pub const fn level(self) -> DiagnosticLevel { match self { $(Self::$variant(_) => DiagnosticLevel::$level),+ } }
            pub const fn as_str(self) -> &'static str { match self { $(Self::$variant(code) => code.as_str()),+ } }
        }
        impl fmt::Display for DiagnosticCode { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) } }
    };
}
diag_code! { Warning(WarningCode) => Warn, Skip(SkipCode) => Skip, Failure(FailureCode) => Fail }

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DiagnosticPath(String, Vec<u8>);

macro_rules! path_from {
    ($($ty:ty),+) => { $(impl From<$ty> for DiagnosticPath {
        fn from(value: $ty) -> Self { Self::from_utf8_path(value) }
    })+ };
}
path_from!(&str, String);

impl DiagnosticPath {
    pub fn new(display: impl Into<String>, sort_key: impl Into<Vec<u8>>) -> Self {
        Self(display.into(), sort_key.into())
    }
    pub fn from_utf8_path(path: impl Into<String>) -> Self {
        let display = path.into();
        let sort_key = display.as_bytes().to_vec();
        Self(display, sort_key)
    }
    pub fn display(&self) -> &str {
        &self.0
    }
    pub fn sort_key(&self) -> &[u8] {
        &self.1
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Diagnostic(DiagnosticCode, DiagnosticPath);

impl Diagnostic {
    pub fn new(code: DiagnosticCode, path: DiagnosticPath) -> Self {
        Self(code, path)
    }
    pub fn code(&self) -> DiagnosticCode {
        self.0
    }
    pub fn level(&self) -> DiagnosticLevel {
        self.0.level()
    }
    pub fn path(&self) -> &DiagnosticPath {
        &self.1
    }
}

impl Ord for Diagnostic {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.path().sort_key(), self.code().as_str(), self.path().display())
            .cmp(&(other.path().sort_key(), other.code().as_str(), other.path().display()))
    }
}
impl PartialOrd for Diagnostic {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} {}", self.level(), self.code(), self.path().display())
    }
}

pub fn sort_diagnostics(diagnostics: &mut [Diagnostic]) {
    diagnostics.sort();
}

pub type Warnings = BTreeSet<WarningCode>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    pub markdown: String,
    pub warnings: Warnings,
}
impl Converted {
    pub fn new(markdown: impl Into<String>, warnings: Warnings) -> Self {
        Self { markdown: markdown.into(), warnings }
    }
}
pub type ConversionResult = Result<Converted, FailureCode>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileResult {
    Ok(Warnings),
    Skipped(SkipCode),
    Failed(FailureCode),
}
impl FileResult {
    pub fn ok(warnings: Warnings) -> Self {
        Self::Ok(warnings)
    }
    pub fn skipped(code: SkipCode) -> Self {
        Self::Skipped(code)
    }
    pub fn failed(code: FailureCode) -> Self {
        Self::Failed(code)
    }
    pub fn is_warned(&self) -> bool {
        matches!(self, Self::Ok(warnings) if !warnings.is_empty())
    }
    pub fn diagnostics(&self, path: DiagnosticPath) -> Vec<Diagnostic> {
        match self {
            Self::Ok(warnings) => warnings
                .iter()
                .map(|&code| Diagnostic::new(DiagnosticCode::Warning(code), path.clone()))
                .collect(),
            Self::Skipped(code) => vec![Diagnostic::new(DiagnosticCode::Skip(*code), path)],
            Self::Failed(code) => vec![Diagnostic::new(DiagnosticCode::Failure(*code), path)],
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub ok: usize,
    pub warned: usize,
    pub skipped: usize,
    pub failed: usize,
}
impl Summary {
    pub const fn total(&self) -> usize {
        self.ok + self.skipped + self.failed
    }
    pub fn record(&mut self, result: &FileResult) {
        match result {
            FileResult::Ok(_) => {
                self.ok += 1;
                self.warned += result.is_warned() as usize;
            }
            FileResult::Skipped(_) => self.skipped += 1,
            FileResult::Failed(_) => self.failed += 1,
        }
    }
    pub const fn exit_status(&self) -> ExitStatus {
        ExitStatus::for_summary(self)
    }
}
impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "summary total={} ok={} warned={} skipped={} failed={}",
            self.total(),
            self.ok,
            self.warned,
            self.skipped,
            self.failed
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ExitStatus {
    Success = 0,
    FileIssues = 1,
    UsageOrFatal = 2,
}
impl ExitStatus {
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
    pub const fn for_summary(summary: &Summary) -> Self {
        match (summary.skipped, summary.failed) {
            (0, 0) => Self::Success,
            _ => Self::FileIssues,
        }
    }
}
impl fmt::Display for ExitStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_u8())
    }
}
impl From<ExitStatus> for std::process::ExitCode {
    fn from(value: ExitStatus) -> Self {
        Self::from(value.as_u8())
    }
}
