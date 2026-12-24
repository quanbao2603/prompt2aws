//! Bounded RFC4180 CSV stream reader (`<= 1 MiB` per logical record).

use std::io::{self, BufRead};

const MAX_CSV_RECORD_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvRecord(pub Vec<String>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Start,
    Unquoted,
    Quoted,
    AfterQuote,
}

fn csv_error(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Delivers one logical record at a time; at most 1 MiB of record data is retained.
pub fn read_records<R: BufRead>(
    mut reader: R,
    mut row: impl FnMut(CsvRecord) -> io::Result<()>,
) -> io::Result<()> {
    let mut fields = Vec::new();
    let mut field = Vec::new();
    let mut state = State::Start;
    let mut pending_cr = false;
    let mut record_bytes = 0usize;
    loop {
        let (consumed, done) = {
            let buf = reader.fill_buf()?;
            if buf.is_empty() {
                (0, true)
            } else {
                let mut consumed = 0;
                let mut ended = false;
                while consumed < buf.len() {
                    let b = buf[consumed];
                    consumed += 1;
                    if pending_cr {
                        pending_cr = false;
                        if b == b'\n' {
                            continue;
                        }
                    }
                    record_bytes = record_bytes.saturating_add(1);
                    if record_bytes > MAX_CSV_RECORD_BYTES {
                        return Err(csv_error("CSV record exceeds 1 MiB"));
                    }
                    match state {
                        State::Start => match b {
                            b'"' => state = State::Quoted,
                            b',' => fields.push(String::new()),
                            b'\r' | b'\n' => {
                                if b == b'\r' {
                                    pending_cr = true;
                                }
                                if !fields.is_empty() {
                                    fields.push(String::new());
                                    row(CsvRecord(std::mem::take(&mut fields)))?;
                                }
                                record_bytes = 0;
                                ended = true;
                            }
                            other => {
                                field.push(other);
                                state = State::Unquoted;
                            }
                        },
                        State::Unquoted => match b {
                            b'"' => return Err(csv_error("quote inside unquoted field")),
                            b',' => {
                                fields.push(String::from_utf8_lossy(&field).into_owned());
                                field.clear();
                                state = State::Start;
                            }
                            b'\r' | b'\n' => {
                                fields.push(String::from_utf8_lossy(&field).into_owned());
                                field.clear();
                                if b == b'\r' {
                                    pending_cr = true;
                                }
                                row(CsvRecord(std::mem::take(&mut fields)))?;
                                state = State::Start;
                                record_bytes = 0;
                                ended = true;
                            }
                            other => field.push(other),
                        },
                        State::Quoted => {
                            if b == b'"' {
                                state = State::AfterQuote;
                            } else {
                                field.push(b);
                            }
                        }
                        State::AfterQuote => match b {
                            b'"' => {
                                field.push(b'"');
                                state = State::Quoted;
                            }
                            b',' => {
                                fields.push(String::from_utf8_lossy(&field).into_owned());
                                field.clear();
                                state = State::Start;
                            }
                            b'\r' | b'\n' => {
                                fields.push(String::from_utf8_lossy(&field).into_owned());
                                field.clear();
                                if b == b'\r' {
                                    pending_cr = true;
                                }
                                row(CsvRecord(std::mem::take(&mut fields)))?;
                                state = State::Start;
                                record_bytes = 0;
                                ended = true;
                            }
                            _ => return Err(csv_error("unexpected data after closing quote")),
                        },
                    }
                    if ended {
                        break;
                    }
                }
                (consumed, false)
            }
        };
        reader.consume(consumed);
        if done {
            break;
        }
    }
    if state == State::Quoted {
        return Err(csv_error("unterminated quoted field"));
    }
    if !field.is_empty()
        || !fields.is_empty()
        || state == State::AfterQuote
        || state == State::Unquoted
    {
        fields.push(String::from_utf8_lossy(&field).into_owned());
        row(CsvRecord(fields))?;
    }
    Ok(())
}

/// Extract metadata rows emitted before AWS's CSV header row.
pub fn parse_preamble_meta(record: &CsvRecord) -> Option<(&str, String)> {
    if record.0.len() >= 2 {
        let key = record.0[0].trim();
        if key.eq_ignore_ascii_case("PublicationDate") {
            return Some(("publication_date", record.0[1].trim().to_string()));
        }
        if key.eq_ignore_ascii_case("Version") {
            return Some(("version", record.0[1].trim().to_string()));
        }
    }
    let one = record.0.first()?.trim();
    let (key, value) = one.split_once(':')?;
    if key.trim().eq_ignore_ascii_case("Publication Date")
        || key.trim().eq_ignore_ascii_case("PublicationDate")
    {
        return Some(("publication_date", value.trim().to_string()));
    }
    if key.trim().eq_ignore_ascii_case("Version") {
        return Some(("version", value.trim().to_string()));
    }
    None
}
