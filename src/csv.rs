use crate::encoding::decode_text;
use crate::limits::push_markdown_str;
use crate::markdown::escape_text;
use crate::model::{ConversionResult, Converted, FailureCode, WarningCode, Warnings};
use crate::paths::encode_location_path;

const MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum CsvDelimiter {
    #[default]
    Comma,
    Semicolon,
    Tab,
    Pipe,
}
impl CsvDelimiter {
    pub const fn as_byte(self) -> u8 {
        match self {
            Self::Comma => b',',
            Self::Semicolon => b';',
            Self::Tab => b'\t',
            Self::Pipe => b'|',
        }
    }
}
impl From<CsvDelimiter> for u8 {
    fn from(value: CsvDelimiter) -> Self {
        value.as_byte()
    }
}
pub use self::CsvDelimiter as Delimiter;

fn validate_quotes(input: &str, delimiter: u8) -> Result<(), FailureCode> {
    let bytes = input.as_bytes();
    let mut index = 0_usize;
    while index < bytes.len() {
        if bytes[index] == b'"' {
            index += 1;
            loop {
                if index >= bytes.len() {
                    return Err(FailureCode::InvalidCsv);
                }
                if bytes[index] == b'"' {
                    if index + 1 < bytes.len() && bytes[index + 1] == b'"' {
                        index += 2;
                    } else {
                        index += 1;
                        break;
                    }
                } else {
                    index += 1;
                }
            }
            if index < bytes.len() && bytes[index] != delimiter && bytes[index] != b'\n' {
                return Err(FailureCode::InvalidCsv);
            }
        } else {
            while index < bytes.len() && bytes[index] != delimiter && bytes[index] != b'\n' {
                if bytes[index] == b'"' {
                    return Err(FailureCode::InvalidCsv);
                }
                index += 1;
            }
        }
        if index < bytes.len() && (bytes[index] == delimiter || bytes[index] == b'\n') {
            index += 1;
        }
    }
    Ok(())
}

fn build_reader(input: &str, delimiter: u8) -> csv::Reader<&[u8]> {
    csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(input.as_bytes())
}

fn push(out: &mut String, part: &str) -> Result<(), FailureCode> {
    push_markdown_str(out, part).map_err(|_| FailureCode::Limit)
}

fn write_cell(out: &mut String, value: &str) -> Result<(), FailureCode> {
    let escaped = escape_text(value).map_err(|_| FailureCode::Limit)?;
    for (index, part) in escaped.split('|').enumerate() {
        if index > 0 {
            push(out, "\\|")?;
        }
        push(out, part)?;
    }
    Ok(())
}

fn write_separator(out: &mut String, columns: usize) -> Result<(), FailureCode> {
    push(out, "|")?;
    for _ in 0..columns {
        push(out, " --- |")?;
    }
    push(out, "\n")
}

fn run(
    input: &[u8],
    source_file: &str,
    include_source: bool,
    delimiter: u8,
) -> Result<Converted, FailureCode> {
    if input.len() > MAX_BYTES {
        return Err(FailureCode::Limit);
    }
    if !matches!(delimiter, b',' | b';' | b'\t' | b'|') {
        return Err(FailureCode::InvalidCsv);
    }
    let text = decode_text(input).map_err(|_| FailureCode::Encoding)?;
    validate_quotes(text.as_str(), delimiter)?;
    let mut reader = build_reader(text.as_str(), delimiter);
    let mut total_records = 0_usize;
    let mut max_columns = 0_usize;
    let mut first_columns = None;
    let mut ragged = false;
    for result in reader.records() {
        let record = result.map_err(|_| FailureCode::InvalidCsv)?;
        total_records += 1;
        max_columns = max_columns.max(record.len());
        match first_columns {
            Some(columns) => {
                if record.len() != columns {
                    ragged = true;
                }
            }
            None => first_columns = Some(record.len()),
        }
    }
    let mut warnings = Warnings::new();
    if total_records == 0 {
        warnings.insert(WarningCode::Empty);
        return Ok(Converted::new(String::new(), warnings));
    }
    if ragged {
        warnings.insert(WarningCode::Ragged);
    }
    let mut out = String::new();
    if include_source {
        let encoded = encode_location_path(source_file);
        let comment = format!("<!-- mf file={encoded} records=1:{total_records} -->\n");
        push(&mut out, &comment)?;
    }
    let mut reader = build_reader(text.as_str(), delimiter);
    for (record_index, result) in reader.records().enumerate() {
        let record = result.map_err(|_| FailureCode::InvalidCsv)?;
        push(&mut out, "|")?;
        for field in record.iter() {
            push(&mut out, " ")?;
            write_cell(&mut out, field)?;
            push(&mut out, " |")?;
        }
        for _ in record.len()..max_columns {
            push(&mut out, "  |")?;
        }
        push(&mut out, "\n")?;
        if record_index == 0 {
            write_separator(&mut out, max_columns)?;
        }
    }
    Ok(Converted::new(out, warnings))
}

pub fn convert(
    input: &[u8],
    source_file: &str,
    include_source: bool,
    delimiter: impl Into<u8>,
) -> ConversionResult {
    run(input, source_file, include_source, delimiter.into())
}
pub use self::convert as convert_csv;
