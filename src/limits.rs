use std::fmt;
use std::io::{self, Read};

use crate::model::FailureCode;

pub const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_XML_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_PACKAGE_READ_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_SHEET_CELLS: u64 = 1_000_000;
pub const MAX_MARKDOWN_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_RECURSION_DEPTH: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitExceeded;
impl fmt::Display for LimitExceeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("size or depth limit exceeded")
    }
}
impl std::error::Error for LimitExceeded {}
impl From<LimitExceeded> for FailureCode {
    fn from(_: LimitExceeded) -> Self {
        FailureCode::Limit
    }
}
pub type LimitResult<T> = Result<T, LimitExceeded>;

fn add_count(used: &mut u64, bytes: u64, limit: u64) -> LimitResult<()> {
    *used = (*used).checked_add(bytes).ok_or(LimitExceeded)?;
    (*used <= limit).then_some(()).ok_or(LimitExceeded)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PackageBudget(u64, u64);
impl PackageBudget {
    pub const fn new() -> Self {
        Self(0, 0)
    }
    fn record(&mut self, bytes: u64) -> LimitResult<()> {
        let total = self.0.checked_add(bytes).ok_or(LimitExceeded)?;
        let part = self.1.checked_add(bytes).ok_or(LimitExceeded)?;
        if total > MAX_PACKAGE_READ_BYTES || part > MAX_XML_BYTES {
            return Err(LimitExceeded);
        }
        self.0 = total;
        self.1 = part;
        Ok(())
    }
}

pub fn checked_sheet_cells(rows: u64, columns: u64) -> LimitResult<u64> {
    rows.checked_mul(columns)
        .filter(|&cells| cells <= MAX_SHEET_CELLS)
        .ok_or(LimitExceeded)
}

pub fn check_markdown_len(len: usize) -> LimitResult<()> {
    match u64::try_from(len) {
        Ok(bytes) if bytes <= MAX_MARKDOWN_BYTES => Ok(()),
        _ => Err(LimitExceeded),
    }
}

pub fn push_markdown_str(output: &mut String, text: &str) -> LimitResult<()> {
    let next = output.len().checked_add(text.len()).ok_or(LimitExceeded)?;
    check_markdown_len(next)?;
    output.push_str(text);
    Ok(())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Depth(usize);
impl Depth {
    pub const fn new() -> Self {
        Self(0)
    }
    pub fn descend(self) -> LimitResult<Self> {
        if self.0 < MAX_RECURSION_DEPTH {
            Ok(Self(self.0 + 1))
        } else {
            Err(LimitExceeded)
        }
    }
}

#[derive(Debug)]
pub enum CountedReadError {
    Io(io::Error),
    Limit,
}
impl fmt::Display for CountedReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "I/O error: {error}"),
            Self::Limit => f.write_str("size limit exceeded"),
        }
    }
}
impl std::error::Error for CountedReadError {}
impl From<io::Error> for CountedReadError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
impl From<LimitExceeded> for CountedReadError {
    fn from(_: LimitExceeded) -> Self {
        Self::Limit
    }
}
type ReadResult<T> = Result<T, CountedReadError>;

fn read_counted<R: Read + ?Sized>(
    reader: &mut R,
    mut count: impl FnMut(u64) -> LimitResult<()>,
) -> ReadResult<Vec<u8>> {
    let mut buffer = [0_u8; 16 * 1024];
    let mut bytes = Vec::new();
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => return Ok(bytes),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        count(read as u64).map_err(CountedReadError::from)?;
        bytes.extend_from_slice(&buffer[..read]);
    }
}

pub fn read_input<R: Read + ?Sized>(reader: &mut R) -> ReadResult<Vec<u8>> {
    let mut used = 0_u64;
    read_counted(reader, |bytes| add_count(&mut used, bytes, MAX_INPUT_BYTES))
}

pub fn read_xml_part<R: Read + ?Sized>(
    reader: &mut R,
    budget: &mut PackageBudget,
) -> ReadResult<Vec<u8>> {
    budget.1 = 0;
    read_counted(reader, |bytes| budget.record(bytes))
}
