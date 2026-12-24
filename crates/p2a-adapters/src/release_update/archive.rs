//! Allowlisted archive extraction for `.zip` and `.tar.gz` release bundles (`v0.2.0`).
//!
//! Strictly extracts ONLY the 3 expected `prompt2aws*` binaries; rejects path traversal,
//! symlinks, absolute paths, oversized or zero-byte binaries.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use flate2::read::GzDecoder;
use p2a_ports::{port_error_codes, PortError, PortErrorCategory};

pub const MAX_SINGLE_BINARY_BYTES: usize = 128 * 1024 * 1024;

/// Returns allowlisted binary basenames for `bin_ext` (e.g. `""` or `".exe"`).
pub fn allowlisted_binary_names(bin_ext: &str) -> [String; 3] {
    [
        format!("prompt2aws{bin_ext}"),
        format!("prompt2aws-server{bin_ext}"),
        format!("prompt2aws-mcp{bin_ext}"),
    ]
}

fn is_safe_entry_path(path: &str) -> bool {
    if path.is_empty() || path.len() > 512 || path.starts_with('/') || path.starts_with('\\') {
        return false;
    }
    if path.contains('\0') || path.contains(':') || path.contains('\\') {
        return false;
    }
    !path.split('/').any(|seg| seg == "..")
}

fn match_allowlisted_basename(path: &str, bin_ext: &str) -> Option<String> {
    if !is_safe_entry_path(path) {
        return None;
    }
    let basename = path.rsplit('/').next()?;
    let allowed = allowlisted_binary_names(bin_ext);
    allowed.into_iter().find(|name| name == basename)
}

fn invalid_archive(msg: impl Into<String>) -> PortError {
    PortError::new(
        port_error_codes::INVALID_RESPONSE,
        PortErrorCategory::InvalidResponse,
        msg,
        false,
    )
}

/// Extracts allowlisted release binaries from `.zip` or `.tar.gz` archive bytes.
pub fn extract_release_binaries(
    archive_bytes: &[u8],
    archive_ext: &str,
    bin_ext: &str,
) -> Result<BTreeMap<String, Vec<u8>>, PortError> {
    let extracted = match archive_ext {
        "zip" => extract_from_zip(archive_bytes, bin_ext)?,
        "tar.gz" => extract_from_tar_gz(archive_bytes, bin_ext)?,
        other => {
            return Err(invalid_archive(format!(
                "unsupported release archive format '{other}'"
            )));
        }
    };
    if extracted.is_empty() {
        return Err(invalid_archive(
            "release archive did not contain any expected prompt2aws binaries",
        ));
    }
    Ok(extracted)
}

fn extract_from_zip(
    archive_bytes: &[u8],
    bin_ext: &str,
) -> Result<BTreeMap<String, Vec<u8>>, PortError> {
    let cursor = Cursor::new(archive_bytes);
    let mut zip = zip::ZipArchive::new(cursor)
        .map_err(|err| invalid_archive(format!("failed opening release zip: {err}")))?;
    let mut out = BTreeMap::new();
    for idx in 0..zip.len() {
        let mut entry = zip
            .by_index(idx)
            .map_err(|err| invalid_archive(format!("failed reading zip entry: {err}")))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|err| invalid_archive(format!("failed reading zip entry name: {err}")))?
            .into_owned();
        // Reject symlinks (unix mode S_IFLNK = 0o120000).
        if let Some(mode) = entry.unix_mode() {
            let ftype = mode & 0o170000;
            if ftype != 0 && ftype != 0o100000 {
                return Err(invalid_archive(format!(
                    "refusing non-regular file in release archive: '{raw_name}'"
                )));
            }
        }
        let Some(bin_name) = match_allowlisted_basename(&raw_name, bin_ext) else {
            continue;
        };
        if out.contains_key(&bin_name) {
            return Err(invalid_archive(format!(
                "duplicate binary '{bin_name}' in release archive"
            )));
        }
        let mut buf = Vec::new();
        let mut limited = (&mut entry).take((MAX_SINGLE_BINARY_BYTES + 1) as u64);
        limited
            .read_to_end(&mut buf)
            .map_err(|err| invalid_archive(format!("failed reading '{raw_name}': {err}")))?;
        if buf.len() > MAX_SINGLE_BINARY_BYTES || buf.is_empty() {
            return Err(invalid_archive(format!(
                "binary '{bin_name}' in release archive has invalid size ({} bytes)",
                buf.len()
            )));
        }
        out.insert(bin_name, buf);
    }
    Ok(out)
}

fn extract_from_tar_gz(
    archive_bytes: &[u8],
    bin_ext: &str,
) -> Result<BTreeMap<String, Vec<u8>>, PortError> {
    let gz = GzDecoder::new(Cursor::new(archive_bytes));
    let mut cursor = TarStreamReader::new(gz);
    let mut out = BTreeMap::new();
    let mut gnu_longname: Option<String> = None;

    while let Some(header) = cursor.read_block()? {
        if header.iter().all(|&b| b == 0) {
            break;
        }
        let entry_name = parse_tar_name(&header);
        let typeflag = header[156];
        let size = parse_tar_octal(&header[124..136])?;
        if typeflag == b'L' {
            if size > 1024 {
                return Err(invalid_archive("oversized GNU tar longname entry"));
            }
            let mut name_bytes = vec![0u8; size as usize];
            cursor.read_exact_checked(&mut name_bytes)?;
            cursor.skip_padding(size)?;
            let s = String::from_utf8_lossy(&name_bytes)
                .trim_end_matches('\0')
                .to_string();
            gnu_longname = Some(s);
            continue;
        }
        let full_name = gnu_longname.take().unwrap_or(entry_name);
        if typeflag == b'5' {
            cursor.skip_padding(size)?;
            continue;
        }
        if typeflag != b'0' && typeflag != 0 {
            return Err(invalid_archive(format!(
                "refusing non-regular tar entry '{full_name}' (typeflag {})",
                typeflag as char
            )));
        }
        if let Some(bin_name) = match_allowlisted_basename(&full_name, bin_ext) {
            if out.contains_key(&bin_name) {
                return Err(invalid_archive(format!(
                    "duplicate binary '{bin_name}' in release archive"
                )));
            }
            if size == 0 || size > MAX_SINGLE_BINARY_BYTES as u64 {
                return Err(invalid_archive(format!(
                    "binary '{bin_name}' in tar archive has invalid size ({size} bytes)"
                )));
            }
            let mut buf = vec![0u8; size as usize];
            cursor.read_exact_checked(&mut buf)?;
            cursor.skip_padding(size)?;
            out.insert(bin_name, buf);
        } else {
            cursor.skip_bytes_and_padding(size)?;
        }
    }
    Ok(out)
}

fn parse_tar_name(header: &[u8; 512]) -> String {
    let name = cstr_field(&header[0..100]);
    let prefix = cstr_field(&header[345..500]);
    if prefix.is_empty() {
        name
    } else if name.is_empty() {
        prefix
    } else {
        format!("{prefix}/{name}")
    }
}

fn cstr_field(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_string()
}

fn parse_tar_octal(bytes: &[u8]) -> Result<u64, PortError> {
    if bytes.first() == Some(&0x80) {
        // GNU base-256 big-endian size encoding.
        let mut value: u64 = 0;
        for &b in &bytes[1..] {
            value = value
                .checked_shl(8)
                .and_then(|v| v.checked_add(u64::from(b)))
                .ok_or_else(|| invalid_archive("tar numeric overflow"))?;
        }
        return Ok(value);
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| invalid_archive("invalid UTF-8 in tar octal size"))?;
    let trimmed = text.trim_matches(|c| c == ' ' || c == '\0');
    if trimmed.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(trimmed, 8)
        .map_err(|_| invalid_archive(format!("invalid tar octal size '{trimmed}'")))
}

struct TarStreamReader<R: Read> {
    inner: R,
}

impl<R: Read> TarStreamReader<R> {
    fn new(inner: R) -> Self {
        Self { inner }
    }

    fn read_block(&mut self) -> Result<Option<[u8; 512]>, PortError> {
        let mut buf = [0u8; 512];
        let mut filled = 0usize;
        while filled < 512 {
            let n = self
                .inner
                .read(&mut buf[filled..])
                .map_err(|err| invalid_archive(format!("failed reading gzip tar stream: {err}")))?;
            if n == 0 {
                if filled == 0 {
                    return Ok(None);
                }
                return Err(invalid_archive("truncated tar header block"));
            }
            filled += n;
        }
        Ok(Some(buf))
    }

    fn read_exact_checked(&mut self, dst: &mut [u8]) -> Result<(), PortError> {
        self.inner
            .read_exact(dst)
            .map_err(|err| invalid_archive(format!("truncated tar entry data: {err}")))
    }

    fn skip_padding(&mut self, size: u64) -> Result<(), PortError> {
        let rem = (size % 512) as usize;
        if rem == 0 {
            return Ok(());
        }
        let mut pad = [0u8; 512];
        self.read_exact_checked(&mut pad[..512 - rem])
    }

    fn skip_bytes_and_padding(&mut self, size: u64) -> Result<(), PortError> {
        let total = size.saturating_add((512 - (size % 512)) % 512);
        if total == 0 {
            return Ok(());
        }
        let mut buf = [0u8; 4096];
        let mut left = total;
        while left > 0 {
            let want = (left as usize).min(buf.len());
            self.read_exact_checked(&mut buf[..want])?;
            left -= want as u64;
        }
        Ok(())
    }
}
