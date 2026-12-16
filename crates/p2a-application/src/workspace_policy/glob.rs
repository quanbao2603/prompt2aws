//! Pure workspace-relative path validation and glob matching for `.prompt2aws/mcp-policy.yaml` (`CM-3`).
//!
//! Zero filesystem, OS, or runtime dependencies (Gate 1 pure core).

use crate::ApplicationError;

const MAX_POLICY_PATH_LEN: usize = 512;

/// Validates and normalizes a concrete workspace-relative file path (e.g. `default_waivers_file`
/// or an export target), rejecting traversal (`..`), absolute/drive/UNC prefixes, control chars,
/// tilde home prefixes, and glob wildcard characters when `forbid_globs` is `true`.
pub(crate) fn normalize_workspace_relative_path(
    raw: &str,
    label: &str,
    forbid_globs: bool,
) -> Result<String, ApplicationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_POLICY_PATH_LEN
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_POLICY_PATH",
            message: format!(
                "{label} must be a non-empty workspace-relative path (<= {MAX_POLICY_PATH_LEN} chars, no control chars)"
            ),
        });
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(ApplicationError::InvalidInput {
            code: "PATH_TRAVERSAL_BLOCKED",
            message: format!("{label} must be workspace-relative (leading slash/UNC rejected)"),
        });
    }
    if trimmed.as_bytes().get(1) == Some(&b':') || trimmed.contains(':') {
        return Err(ApplicationError::InvalidInput {
            code: "PATH_TRAVERSAL_BLOCKED",
            message: format!("{label} must be workspace-relative (drive prefix/colon rejected)"),
        });
    }
    if trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with("~\\") {
        return Err(ApplicationError::InvalidInput {
            code: "PATH_TRAVERSAL_BLOCKED",
            message: format!("{label} must be workspace-relative (home prefix '~' rejected)"),
        });
    }
    if trimmed.ends_with('/') || trimmed.ends_with('\\') {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_POLICY_PATH",
            message: format!("{label} must identify a file, not a trailing directory separator"),
        });
    }
    if forbid_globs && trimmed.contains(['*', '?', '[', ']', '{', '}']) {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_POLICY_PATH",
            message: format!("{label} must be a concrete file path, not a glob pattern"),
        });
    }

    let mut segments = Vec::new();
    for seg in trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(ApplicationError::InvalidInput {
                code: "PATH_TRAVERSAL_BLOCKED",
                message: format!("{label} must not contain '..' traversal segments"),
            });
        }
        segments.push(seg);
    }
    if segments.is_empty() {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_POLICY_PATH",
            message: format!("{label} must name a file inside the workspace"),
        });
    }
    Ok(segments.join("/"))
}

/// Validates a canonical POSIX-style workspace-relative export glob pattern
/// (e.g. `docs/diagrams/**` or `exports/*.svg`), failing closed on path traversal,
/// absolute/drive/UNC paths, backslashes, or malformed glob syntax.
pub(crate) fn validate_export_glob_pattern(glob: &str) -> Result<(), ApplicationError> {
    if glob.is_empty()
        || glob != glob.trim()
        || glob.len() > MAX_POLICY_PATH_LEN
        || glob.chars().any(|c| c.is_control())
    {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_POLICY_GLOB",
            message: "export glob must be non-empty, trimmed, <= 512 chars, without control chars"
                .to_string(),
        });
    }
    if glob.starts_with('/') || glob.starts_with('\\') {
        return Err(ApplicationError::InvalidInput {
            code: "PATH_TRAVERSAL_BLOCKED",
            message: format!(
                "export glob '{glob}' must be workspace-relative (leading slash/UNC rejected)"
            ),
        });
    }
    if glob.contains('\\') {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_POLICY_GLOB",
            message: format!("export glob '{glob}' must use POSIX '/' separators, not '\\'"),
        });
    }
    if glob.as_bytes().get(1) == Some(&b':') || glob.contains(':') {
        return Err(ApplicationError::InvalidInput {
            code: "PATH_TRAVERSAL_BLOCKED",
            message: format!("export glob '{glob}' must not contain drive prefixes or ':'"),
        });
    }
    if glob == "~" || glob.starts_with("~/") {
        return Err(ApplicationError::InvalidInput {
            code: "PATH_TRAVERSAL_BLOCKED",
            message: format!("export glob '{glob}' must not start with '~'"),
        });
    }
    if glob.contains(['{', '}']) {
        return Err(ApplicationError::InvalidInput {
            code: "INVALID_POLICY_GLOB",
            message: format!(
                "export glob '{glob}' uses unsupported brace syntax '{{}}'; list patterns explicitly"
            ),
        });
    }

    for seg in glob.split('/') {
        if seg.is_empty() || seg == "." {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_POLICY_GLOB",
                message: format!(
                    "export glob '{glob}' must not contain empty '//', trailing '/', or '.' segments"
                ),
            });
        }
        if seg == ".." {
            return Err(ApplicationError::InvalidInput {
                code: "PATH_TRAVERSAL_BLOCKED",
                message: format!("export glob '{glob}' must not contain '..' traversal segments"),
            });
        }
        if seg.contains("**") && seg != "**" {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_POLICY_GLOB",
                message: format!(
                    "export glob '{glob}' may only use '**' as a standalone path segment"
                ),
            });
        }
        validate_segment_brackets(glob, seg)?;
    }

    Ok(())
}

fn validate_segment_brackets(full_glob: &str, seg: &str) -> Result<(), ApplicationError> {
    let chars: Vec<char> = seg.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            let mut j = i + 1;
            if j < chars.len() && matches!(chars[j], '!' | '^') {
                j += 1;
            }
            if j >= chars.len() || chars[j] == ']' {
                return Err(ApplicationError::InvalidInput {
                    code: "INVALID_POLICY_GLOB",
                    message: format!(
                        "export glob '{full_glob}' contains empty or unclosed '[' class"
                    ),
                });
            }
            while j < chars.len() && chars[j] != ']' {
                j += 1;
            }
            if j >= chars.len() {
                return Err(ApplicationError::InvalidInput {
                    code: "INVALID_POLICY_GLOB",
                    message: format!("export glob '{full_glob}' contains unclosed '[' class"),
                });
            }
            i = j + 1;
        } else if chars[i] == ']' {
            return Err(ApplicationError::InvalidInput {
                code: "INVALID_POLICY_GLOB",
                message: format!("export glob '{full_glob}' contains unmatched ']'"),
            });
        } else {
            i += 1;
        }
    }
    Ok(())
}

/// Normalizes `rel_path` (rejecting traversal/absolute/drive/UNC) and returns `true` iff it
/// matches at least one validated glob pattern in `allowed_globs`.
///
/// An empty `allowed_globs` slice returns `Ok(false)` (fail-closed). Any invalid glob pattern
/// in `allowed_globs` or unsafe `rel_path` returns an `Err(ApplicationError)`.
pub fn export_path_matches_globs(
    rel_path: &str,
    allowed_globs: &[String],
) -> Result<bool, ApplicationError> {
    let normalized = normalize_workspace_relative_path(rel_path, "export path", true)?;
    for glob in allowed_globs {
        validate_export_glob_pattern(glob)?;
    }
    if allowed_globs.is_empty() {
        return Ok(false);
    }
    let path_segs: Vec<&str> = normalized.split('/').collect();
    for glob in allowed_globs {
        let glob_segs: Vec<&str> = glob.split('/').collect();
        if segments_match(&path_segs, &glob_segs) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn segments_match(path_segs: &[&str], glob_segs: &[&str]) -> bool {
    if glob_segs.is_empty() {
        return path_segs.is_empty();
    }
    if glob_segs[0] == "**" {
        if glob_segs.len() == 1 {
            // Trailing `**` requires at least one file/subdirectory segment under the prefix.
            return !path_segs.is_empty();
        }
        for skip in 0..=path_segs.len() {
            if segments_match(&path_segs[skip..], &glob_segs[1..]) {
                return true;
            }
        }
        return false;
    }
    if path_segs.is_empty() {
        return false;
    }
    segment_matches_pattern(path_segs[0], glob_segs[0])
        && segments_match(&path_segs[1..], &glob_segs[1..])
}

fn segment_matches_pattern(seg: &str, pat: &str) -> bool {
    let s: Vec<char> = seg.chars().collect();
    let p: Vec<char> = pat.chars().collect();
    match_chars(&s, &p)
}

fn match_chars(s: &[char], p: &[char]) -> bool {
    if p.is_empty() {
        return s.is_empty();
    }
    match p[0] {
        '*' => {
            let mut next_p = 1;
            while next_p < p.len() && p[next_p] == '*' {
                next_p += 1;
            }
            for i in 0..=s.len() {
                if match_chars(&s[i..], &p[next_p..]) {
                    return true;
                }
            }
            false
        }
        '?' => !s.is_empty() && match_chars(&s[1..], &p[1..]),
        '[' => {
            if s.is_empty() {
                return false;
            }
            let Some((matched, next_p)) = match_char_class(s[0], &p[1..]) else {
                return false;
            };
            matched && match_chars(&s[1..], &p[1 + next_p..])
        }
        ch => !s.is_empty() && s[0] == ch && match_chars(&s[1..], &p[1..]),
    }
}

fn match_char_class(ch: char, rest: &[char]) -> Option<(bool, usize)> {
    let mut idx = 0;
    let negated = if idx < rest.len() && matches!(rest[idx], '!' | '^') {
        idx += 1;
        true
    } else {
        false
    };
    let mut matched = false;
    while idx < rest.len() && rest[idx] != ']' {
        if idx + 2 < rest.len() && rest[idx + 1] == '-' && rest[idx + 2] != ']' {
            let lo = rest[idx];
            let hi = rest[idx + 2];
            if lo <= hi && (lo..=hi).contains(&ch) {
                matched = true;
            }
            idx += 3;
        } else {
            if rest[idx] == ch {
                matched = true;
            }
            idx += 1;
        }
    }
    if idx >= rest.len() || rest[idx] != ']' {
        return None;
    }
    Some((if negated { !matched } else { matched }, idx + 1))
}
