use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use tempfile::Builder;

use crate::limits::{check_markdown_len, read_input, CountedReadError, MAX_INPUT_BYTES};
use crate::model::FailureCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOutcome {
    Written,
    Exists,
}

fn read_failure(error: CountedReadError) -> FailureCode {
    match error {
        CountedReadError::Io(_) => FailureCode::Io,
        CountedReadError::Limit => FailureCode::Limit,
    }
}

pub fn read_file_limited(path: &Path) -> Result<Vec<u8>, FailureCode> {
    let metadata = fs::symlink_metadata(path).map_err(|_| FailureCode::Io)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(FailureCode::Io);
    }
    if metadata.len() > MAX_INPUT_BYTES {
        return Err(FailureCode::Limit);
    }
    let mut file = File::open(path).map_err(|_| FailureCode::Io)?;
    let opened = file.metadata().map_err(|_| FailureCode::Io)?;
    if !opened.is_file() {
        return Err(FailureCode::Io);
    }
    if opened.len() > MAX_INPUT_BYTES {
        return Err(FailureCode::Limit);
    }
    read_input(&mut file).map_err(read_failure)
}

pub fn output_exists(path: &Path) -> Result<bool, FailureCode> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(FailureCode::Io),
    }
}

fn parent_directory(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

pub fn write_file_noclobber(target: &Path, bytes: &[u8]) -> Result<WriteOutcome, FailureCode> {
    if target.file_name().is_none() {
        return Err(FailureCode::Io);
    }
    if output_exists(target)? {
        return Ok(WriteOutcome::Exists);
    }
    check_markdown_len(bytes.len()).map_err(|_| FailureCode::Limit)?;
    let parent = parent_directory(target);
    fs::create_dir_all(parent).map_err(|_| FailureCode::Io)?;
    let mut temp = Builder::new()
        .prefix(".markflash-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(|_| FailureCode::Io)?;
    temp.as_file_mut().write_all(bytes).map_err(|_| FailureCode::Io)?;
    temp.as_file_mut().flush().map_err(|_| FailureCode::Io)?;
    match temp.persist_noclobber(target) {
        Ok(_) => Ok(WriteOutcome::Written),
        Err(error) => {
            let exists = error.error.kind() == io::ErrorKind::AlreadyExists
                || fs::symlink_metadata(target).is_ok();
            if exists { Ok(WriteOutcome::Exists) } else { Err(FailureCode::Io) }
        }
    }
}

pub fn write_stdout(bytes: &[u8]) -> Result<(), FailureCode> {
    check_markdown_len(bytes.len()).map_err(|_| FailureCode::Limit)?;
    let stdout = io::stdout();
    let mut handle = stdout.lock();
    handle.write_all(bytes).map_err(|_| FailureCode::Io)?;
    handle.flush().map_err(|_| FailureCode::Io)
}
