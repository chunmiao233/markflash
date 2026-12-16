use std::error::Error;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use clap::{Parser, ValueEnum};

use crate::paths;

const HELP_AFTER: &str = "Exit codes:\n  0  All files succeeded (warnings allowed); also help and version\n  1  At least one file was skipped or failed\n  2  Invocation error or fatal setup error\n\nDefaults:\n  jobs: min(logical cores, 8), fallback 1 (single files use one)\n  delimiter: comma\n  source comments and Excel helpers: included\n  PowerPoint speaker notes: included\n\nExamples:\n  markflash report.docx\n  markflash report.docx -o out/report.md\n  markflash inbox -o out -j 4";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, ValueEnum)]
pub enum Delimiter {
    Comma,
    Semicolon,
    Tab,
    Pipe,
}
impl Delimiter {
    pub const fn byte(self) -> u8 {
        [b',', b';', b'\t', b'|'][self as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputMode {
    File,
    Directory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    message: String,
}
impl CliError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
    pub fn message(&self) -> &str {
        &self.message
    }
}
impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl Error for CliError {}

#[derive(Debug, Clone, Parser)]
#[command(name = "markflash", version, about = "Convert local DOCX, XLSX, PPTX, HTML, and CSV files to Markdown", after_help = HELP_AFTER)]
pub struct Cli {
    /// Local input file or directory (dispatched by the final extension)
    #[arg(value_name = "INPUT")]
    pub input: PathBuf,
    /// Complete .md target file for one input, or output root directory for a batch
    #[arg(short = 'o', long = "output", value_name = "PATH")]
    pub output: Option<PathBuf>,
    /// Worker threads, 1-32 (default: min(available logical cores, 8); fallback 1; single files use one worker)
    #[arg(short = 'j', long = "jobs", value_name = "N", value_parser = parse_jobs)]
    pub jobs: Option<u8>,
    /// Omit all source comments and Excel helper coordinates (default: source locations included)
    #[arg(long = "no-source")]
    pub no_source: bool,
    /// Skip PowerPoint speaker notes and their headings/locations (default: notes included)
    #[arg(long = "no-notes")]
    pub no_notes: bool,
    /// CSV delimiter applied to every CSV in this invocation
    #[arg(long = "delimiter", value_name = "KIND", value_enum, default_value = "comma")]
    pub delimiter: Delimiter,
}

#[derive(Debug, Clone)]
pub struct Invocation {
    pub input: PathBuf,
    pub mode: InputMode,
    pub output: Option<PathBuf>,
    pub jobs: usize,
    pub no_source: bool,
    pub no_notes: bool,
    pub delimiter: Delimiter,
}

impl Cli {
    pub fn parse_invocation() -> Result<Invocation, CliError> {
        <Self as Parser>::parse().validate()
    }
    pub fn validate(self) -> Result<Invocation, CliError> {
        let Cli { input, output, jobs, no_source, no_notes, delimiter } = self;
        let lookup: PathBuf = input.components().map(|component| component.as_os_str()).collect();
        let metadata = fs::symlink_metadata(&lookup)
            .map_err(|error| CliError::new(format!("invalid input: {error}")))?;
        if metadata.file_type().is_symlink() {
            return Err(CliError::new("input must not be a symbolic link"));
        }
        let mode = if metadata.is_dir() {
            InputMode::Directory
        } else if metadata.is_file() {
            InputMode::File
        } else {
            return Err(CliError::new("input must be a regular file or directory"));
        };
        let real = fs::canonicalize(&lookup)
            .map_err(|error| CliError::new(format!("cannot resolve input: {error}")))?;
        if mode == InputMode::Directory {
            drop(fs::read_dir(&real).map_err(|error| {
                CliError::new(format!("input directory is not accessible: {error}"))
            })?);
        }
        let (output, jobs) = match mode {
            InputMode::File => {
                if let Some(path) = output.as_deref() {
                    validate_single_output(path)?;
                }
                (output, 1)
            }
            InputMode::Directory => {
                let jobs = jobs.map(usize::from).unwrap_or_else(default_jobs);
                let raw = output.ok_or_else(|| {
                    CliError::new("directory mode requires -o/--output <PATH>")
                })?;
                let root = paths::prepare_output_root(&real, &raw)
                    .map_err(|error| CliError::new(format!("invalid output root: {error}")))?;
                (Some(root), jobs)
            }
        };
        Ok(Invocation { input: real, mode, output, jobs, no_source, no_notes, delimiter })
    }
}

fn validate_single_output(path: &Path) -> Result<(), CliError> {
    let is_md = path.extension() == Some(OsStr::new("md"))
        || path.file_name() == Some(OsStr::new(".md"));
    if path.as_os_str().is_empty() || !is_md {
        return Err(CliError::new("single-file -o/--output must end in .md"));
    }
    Ok(())
}

fn parse_jobs(raw: &str) -> Result<u8, String> {
    raw.parse::<u8>()
        .ok()
        .filter(|value| (1..=32).contains(value))
        .ok_or_else(|| "jobs must be an integer from 1 to 32".to_owned())
}

pub fn default_jobs() -> usize {
    std::thread::available_parallelism()
        .map(|parallelism| parallelism.get().min(8))
        .unwrap_or(1)
}
