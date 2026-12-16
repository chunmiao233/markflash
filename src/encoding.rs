use std::fmt;

use crate::model::FailureCode;

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
const UTF16LE_BOM: &[u8] = &[0xFF, 0xFE];
const UTF16BE_BOM: &[u8] = &[0xFE, 0xFF];

/// Text encoding selected from an optional byte-order mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

/// Returned when input is not valid strict UTF-8/UTF-16 or contains U+0000.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodingError;

impl fmt::Display for EncodingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid or unsupported text encoding")
    }
}

impl std::error::Error for EncodingError {}

impl From<EncodingError> for FailureCode {
    fn from(_: EncodingError) -> Self {
        Self::Encoding
    }
}

fn split_bom(input: &[u8]) -> (TextEncoding, &[u8]) {
    if let Some(rest) = input.strip_prefix(UTF8_BOM) {
        (TextEncoding::Utf8, rest)
    } else if let Some(rest) = input.strip_prefix(UTF16LE_BOM) {
        (TextEncoding::Utf16Le, rest)
    } else if let Some(rest) = input.strip_prefix(UTF16BE_BOM) {
        (TextEncoding::Utf16Be, rest)
    } else {
        (TextEncoding::Utf8, input)
    }
}

fn decode_utf8(bytes: &[u8]) -> Result<String, EncodingError> {
    let text = std::str::from_utf8(bytes).map_err(|_| EncodingError)?;
    Ok(text.to_owned())
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Result<String, EncodingError> {
    if bytes.len() % 2 != 0 {
        return Err(EncodingError);
    }

    let units = bytes.chunks_exact(2).map(|pair| {
        let raw = [pair[0], pair[1]];
        if little_endian {
            u16::from_le_bytes(raw)
        } else {
            u16::from_be_bytes(raw)
        }
    });

    let mut text = String::with_capacity(bytes.len() / 2);
    for decoded in char::decode_utf16(units) {
        let character = decoded.map_err(|_| EncodingError)?;
        text.push(character);
    }
    Ok(text)
}

fn normalize_newlines(text: String) -> String {
    if !text.as_bytes().contains(&b'\r') {
        return text;
    }

    let mut normalized = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();

    while let Some(character) = characters.next() {
        if character == '\r' {
            if characters.peek().copied() == Some('\n') {
                characters.next();
            }
            normalized.push('\n');
        } else {
            normalized.push(character);
        }
    }

    normalized
}

/// Decodes strict UTF-8 or BOM-marked UTF-16 text, rejects NUL, and normalizes LF.
///
/// Without a BOM the input is always treated as UTF-8. A BOM is removed before
/// decoding. Invalid byte sequences, unpaired UTF-16 surrogates, odd-length
/// UTF-16 payloads, and decoded U+0000 characters are rejected.
pub fn decode_text(input: &[u8]) -> Result<String, EncodingError> {
    let (encoding, payload) = split_bom(input);

    let text = match encoding {
        TextEncoding::Utf8 => decode_utf8(payload)?,
        TextEncoding::Utf16Le => decode_utf16(payload, true)?,
        TextEncoding::Utf16Be => decode_utf16(payload, false)?,
    };

    if text.as_bytes().contains(&0) {
        return Err(EncodingError);
    }

    Ok(normalize_newlines(text))
}
