use std::collections::HashMap;
use std::io::{self, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use anyhow::Context;
use rayon::prelude::*;
use walkdir::WalkDir;

use crate::cli::{CliError, InputMode, Invocation};
use crate::io::{
    output_exists, read_file_limited, write_file_noclobber, write_stdout, WriteOutcome,
};
use crate::limits::check_markdown_len;
use crate::model::{
    sort_diagnostics, Converted, DiagnosticPath, ExitStatus, FailureCode, FileResult, SkipCode,
    Summary, WarningCode,
};
use crate::paths::{
    diagnostic_path_for_file, diagnostic_path_for_relative, inspect_target,
    prepare_target_parent, InputFormat, PreparedTarget, SourceRel, TargetFile, TargetStatus,
};

#[derive(Debug, Clone, Copy)]
enum RawKind {
    File,
    Special,
    WalkError,
}
struct Raw {
    abs: PathBuf,
    rel: PathBuf,
    key: Vec<u8>,
    kind: RawKind,
}
struct Job {
    input: PathBuf,
    file: TargetFile,
    diag: DiagnosticPath,
}
type Outcome = (FileResult, DiagnosticPath);

pub fn run(invocation: Invocation) -> Result<ExitStatus, CliError> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(invocation.jobs)
        .build()
        .map_err(|error| CliError::new(format!("cannot initialize worker pool: {error}")))?;
    let previous_hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let outcome = match invocation.mode {
        InputMode::File => Ok(pool.install(|| run_single(&invocation))),
        InputMode::Directory => run_batch(&invocation, &pool),
    };
    panic::set_hook(previous_hook);
    outcome
}

fn run_single(invocation: &Invocation) -> ExitStatus {
    let (name, path) = single_path(invocation);
    let result = panic::catch_unwind(AssertUnwindSafe(|| match name.as_deref() {
        Some(label) => process_single(invocation, label),
        None => FileResult::failed(FailureCode::Path),
    }))
    .unwrap_or_else(|_| FileResult::failed(FailureCode::Internal));
    report(std::iter::once((result, path)))
}

fn single_path(invocation: &Invocation) -> (Option<String>, DiagnosticPath) {
    let path = diagnostic_path_for_file(&invocation.input);
    let name = invocation.input.file_name().and_then(|name| name.to_str()).map(str::to_owned);
    (name, path)
}

fn process_single(invocation: &Invocation, label: &str) -> FileResult {
    let Some(format) = InputFormat::from_path(&invocation.input) else {
        return FileResult::skipped(SkipCode::Unsupported);
    };
    if let Some(target) = invocation.output.as_deref() {
        match output_exists(target) {
            Ok(true) => return FileResult::skipped(SkipCode::Exists),
            Err(code) => return FileResult::failed(code),
            Ok(false) => {}
        }
    }
    let Converted { markdown, warnings } =
        match load_convert(&invocation.input, format, label, invocation) {
            Ok(converted) => converted,
            Err(error) => return FileResult::failed(failure_code(&error)),
        };
    if let Some(target) = invocation.output.as_deref() {
        match write_file_noclobber(target, markdown.as_bytes()) {
            Ok(WriteOutcome::Written) => FileResult::ok(warnings),
            Ok(WriteOutcome::Exists) => FileResult::skipped(SkipCode::Exists),
            Err(code) => FileResult::failed(code),
        }
    } else {
        match write_stdout(markdown.as_bytes()) {
            Ok(()) => FileResult::ok(warnings),
            Err(code) => FileResult::failed(code),
        }
    }
}

fn run_batch(invocation: &Invocation, pool: &rayon::ThreadPool) -> Result<ExitStatus, CliError> {
    let root = invocation
        .output
        .as_deref()
        .ok_or_else(|| CliError::new("directory mode requires -o/--output <PATH>"))?;
    let raw = enumerate_input(&invocation.input);
    let (mut outcomes, work) = precheck(raw, root);
    let completed: Vec<Outcome> = pool.install(|| {
        work.into_par_iter()
            .map(|job| {
                let result = panic::catch_unwind(AssertUnwindSafe(|| {
                    process_batch_item(&job, invocation, root)
                }))
                .unwrap_or_else(|_| FileResult::failed(FailureCode::Internal));
                (result, job.diag)
            })
            .collect()
    });
    outcomes.extend(completed);
    Ok(report(outcomes))
}

fn enumerate_input(root: &Path) -> Vec<Raw> {
    let mut entries = Vec::new();
    for entry in WalkDir::new(root).follow_links(false) {
        let (abs, kind) = match entry {
            Ok(entry) => {
                let file_type = entry.file_type();
                if file_type.is_dir() {
                    continue;
                }
                let kind = if file_type.is_file() {
                    RawKind::File
                } else {
                    RawKind::Special
                };
                (entry.into_path(), kind)
            }
            Err(error) => {
                let abs = error.path().map(Path::to_path_buf).unwrap_or_else(|| root.to_path_buf());
                (abs, RawKind::WalkError)
            }
        };
        let rel = abs.strip_prefix(root).map(Path::to_path_buf).unwrap_or_default();
        let key = SourceRel::new(&rel)
            .map(|source| source.as_slash().as_bytes().to_vec())
            .unwrap_or_else(|_| rel.to_string_lossy().into_owned().into_bytes());
        entries.push(Raw { abs, rel, key, kind });
    }
    entries.sort_by(|first, second| first.key.cmp(&second.key));
    entries
}

fn precheck(raw: Vec<Raw>, root: &Path) -> (Vec<Outcome>, Vec<Job>) {
    let (mut outcomes, mut jobs) = (Vec::new(), Vec::new());
    for Raw { abs, rel, key, kind } in raw {
        if rel.as_os_str().is_empty() {
            outcomes.push((
                FileResult::failed(FailureCode::Io),
                DiagnosticPath::new(".", key),
            ));
            continue;
        }
        let source = match SourceRel::new(&rel) {
            Ok(source) => source,
            Err(_) => {
                outcomes.push((
                    FileResult::failed(FailureCode::Path),
                    diagnostic_path_for_relative(&rel),
                ));
                continue;
            }
        };
        let diag = source.diagnostic_path();
        match kind {
            RawKind::WalkError => {
                outcomes.push((FileResult::failed(FailureCode::Io), diag));
                continue;
            }
            RawKind::Special => {
                outcomes.push((FileResult::skipped(SkipCode::Special), diag));
                continue;
            }
            RawKind::File => {}
        }
        let Some(format) = InputFormat::from_path(&abs) else {
            outcomes.push((FileResult::skipped(SkipCode::Unsupported), diag));
            continue;
        };
        let Ok(file) = TargetFile::new(source, format) else {
            outcomes.push((FileResult::failed(FailureCode::Path), diag));
            continue;
        };
        jobs.push(Job { input: abs, file, diag });
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for job in &jobs {
        *counts.entry(job.file.target.as_slash().to_ascii_lowercase()).or_default() += 1;
    }
    let mut work = Vec::new();
    for job in jobs {
        let key = job.file.target.as_slash().to_ascii_lowercase();
        if counts.get(&key).copied().unwrap_or(0) > 1 {
            outcomes.push((FileResult::failed(FailureCode::Collision), job.diag));
            continue;
        }
        match inspect_target(root, &job.file.target) {
            Ok(TargetStatus::Exists) => {
                outcomes.push((FileResult::skipped(SkipCode::Exists), job.diag));
            }
            Ok(TargetStatus::Missing) => work.push(job),
            Err(_) => outcomes.push((FileResult::failed(FailureCode::Io), job.diag)),
        }
    }
    (outcomes, work)
}

fn process_batch_item(job: &Job, invocation: &Invocation, root: &Path) -> FileResult {
    let label = job.file.source.as_slash();
    let Converted { markdown, warnings } =
        match load_convert(&job.input, job.file.format, label, invocation) {
            Ok(converted) => converted,
            Err(error) => return FileResult::failed(failure_code(&error)),
        };
    match prepare_target_parent(root, &job.file.target) {
        Ok(PreparedTarget::Exists) => FileResult::skipped(SkipCode::Exists),
        Ok(PreparedTarget::Ready(path)) => match write_file_noclobber(&path, markdown.as_bytes()) {
            Ok(WriteOutcome::Written) => FileResult::ok(warnings),
            Ok(WriteOutcome::Exists) => FileResult::skipped(SkipCode::Exists),
            Err(code) => FileResult::failed(code),
        },
        Err(_) => FileResult::failed(FailureCode::Io),
    }
}

fn load_convert(
    input: &Path,
    format: InputFormat,
    label: &str,
    invocation: &Invocation,
) -> anyhow::Result<Converted> {
    let bytes = read_file_limited(input)
        .with_context(|| format!("reading input file {}", input.display()))?;
    let include_source = !invocation.no_source;
    let converted = match format {
        InputFormat::Docx => crate::docx::convert(&bytes, label, include_source)
            .with_context(|| format!("converting DOCX document {label}"))?,
        InputFormat::Xlsx => crate::xlsx::convert(&bytes, label, include_source)
            .with_context(|| format!("converting XLSX workbook {label}"))?,
        InputFormat::Pptx => {
            crate::pptx::convert(&bytes, label, include_source, invocation.no_notes)
                .with_context(|| format!("converting PPTX presentation {label}"))?
        }
        InputFormat::Html => crate::html::convert(&bytes, label, include_source)
            .with_context(|| format!("converting HTML document {label}"))?,
        InputFormat::Csv => crate::csv::convert(
            &bytes,
            label,
            include_source,
            invocation.delimiter.byte(),
        )
        .with_context(|| format!("converting CSV file {label}"))?,
    };
    finalize(converted).with_context(|| format!("finalizing Markdown for {label}"))
}

fn finalize(mut converted: Converted) -> Result<Converted, FailureCode> {
    check_markdown_len(converted.markdown.len()).map_err(|_| FailureCode::Limit)?;
    if converted.markdown.is_empty() {
        converted.warnings.insert(WarningCode::Empty);
    }
    Ok(converted)
}

fn failure_code(error: &anyhow::Error) -> FailureCode {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<FailureCode>().copied())
        .unwrap_or(FailureCode::Internal)
}

fn report(outcomes: impl IntoIterator<Item = Outcome>) -> ExitStatus {
    let (mut summary, mut diagnostics) = (Summary::default(), Vec::new());
    for (result, path) in outcomes {
        summary.record(&result);
        diagnostics.extend(result.diagnostics(path));
    }
    sort_diagnostics(&mut diagnostics);
    for diagnostic in &diagnostics {
        write_stderr_line(&diagnostic.to_string());
    }
    write_stderr_line(&summary.to_string());
    summary.exit_status()
}

fn write_stderr_line(line: &str) {
    let _ = writeln!(io::stderr().lock(), "{line}");
}
