use std::collections::BTreeMap;

use super::{
    HclDiagnostic, HclSeverity, ParsedHclBlock, MAX_HCL_BLOCKS, MAX_HCL_BYTES, MAX_HCL_DEPTH,
};

struct LineBraceScan {
    opens: usize,
    closes: usize,
    unterminated_string: bool,
}

fn scan_line_braces(trimmed: &str) -> LineBraceScan {
    let mut in_str = false;
    let mut escaped = false;
    let mut opens = 0usize;
    let mut closes = 0usize;
    for ch in trimmed.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_str {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_str = !in_str;
            continue;
        }
        if !in_str {
            if ch == '{' {
                opens += 1;
            } else if ch == '}' {
                closes += 1;
            }
        }
    }
    LineBraceScan {
        opens,
        closes,
        unterminated_string: in_str,
    }
}

struct HclBlockParser<'a> {
    file_name: &'a str,
    blocks: Vec<ParsedHclBlock>,
    diags: Vec<HclDiagnostic>,
    depth: usize,
    current_header: Option<(usize, String, Vec<String>)>,
    current_body: String,
    current_attrs: BTreeMap<String, String>,
    in_block_comment: bool,
}

impl<'a> HclBlockParser<'a> {
    fn new(file_name: &'a str) -> Self {
        Self {
            file_name,
            blocks: Vec::new(),
            diags: Vec::new(),
            depth: 0,
            current_header: None,
            current_body: String::new(),
            current_attrs: BTreeMap::new(),
            in_block_comment: false,
        }
    }

    fn push_error(&mut self, code: &str, line: usize, message: impl Into<String>) {
        self.diags.push(HclDiagnostic {
            code: code.to_string(),
            severity: HclSeverity::Error,
            file: self.file_name.to_string(),
            line,
            message: message.into(),
        });
    }

    /// Returns `true` to abort parsing immediately after a hard resource-limit diagnostic.
    fn process_line(&mut self, line_no: usize, raw_line: &str) -> bool {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            return false;
        }
        if self.in_block_comment {
            if trimmed.contains("*/") {
                self.in_block_comment = false;
            }
            return false;
        }
        if trimmed.starts_with("/*") {
            if !trimmed.contains("*/") {
                self.in_block_comment = true;
            }
            return false;
        }

        let scan = scan_line_braces(trimmed);
        if scan.unterminated_string {
            self.push_error(
                "IAC_HCL_UNTERMINATED_STRING",
                line_no,
                "unterminated string literal in HCL",
            );
        }

        if self.depth == 0 && scan.opens > 0 {
            let before_brace = trimmed.split('{').next().unwrap_or_default().trim();
            let (btype, labels) = parse_block_header(before_brace);
            if btype.is_empty() {
                self.push_error(
                    "IAC_HCL_SYNTAX_ERROR",
                    line_no,
                    "expected HCL block keyword before '{'",
                );
            } else {
                self.current_header = Some((line_no, btype, labels));
                self.current_body.clear();
                self.current_attrs.clear();
            }
        } else if self.depth >= 1 {
            self.current_body.push_str(raw_line);
            self.current_body.push('\n');
            if self.depth == 1 {
                if let Some((k, v)) = parse_key_value(trimmed) {
                    self.current_attrs.insert(k, v);
                }
            }
        }

        self.update_depth_and_close(line_no, scan.opens, scan.closes)
    }

    fn update_depth_and_close(&mut self, line_no: usize, opens: usize, closes: usize) -> bool {
        if opens > 0 {
            self.depth = self.depth.saturating_add(opens);
            if self.depth > MAX_HCL_DEPTH {
                self.push_error(
                    "IAC_HCL_DEPTH_LIMIT",
                    line_no,
                    format!("HCL nesting depth exceeded {MAX_HCL_DEPTH}"),
                );
                return true;
            }
        }
        if closes > self.depth {
            self.push_error(
                "IAC_HCL_UNBALANCED_BRACES",
                line_no,
                "unexpected closing '}' in HCL",
            );
            self.depth = 0;
        } else {
            self.depth -= closes;
        }

        if self.depth == 0 {
            if let Some((start_line, block_type, labels)) = self.current_header.take() {
                if self.blocks.len() >= MAX_HCL_BLOCKS {
                    self.push_error(
                        "IAC_HCL_BLOCK_LIMIT",
                        line_no,
                        format!("HCL block count exceeded {MAX_HCL_BLOCKS}"),
                    );
                    return true;
                }
                self.blocks.push(ParsedHclBlock {
                    file: self.file_name.to_string(),
                    line: start_line,
                    block_type,
                    labels,
                    attributes: std::mem::take(&mut self.current_attrs),
                    raw_body: std::mem::take(&mut self.current_body),
                });
            }
        }
        false
    }
}

/// Parses top-level HCL blocks with strict byte/depth/block limits and balanced syntax checking.
pub fn parse_hcl_blocks(
    file_name: &str,
    source: &str,
) -> (Vec<ParsedHclBlock>, Vec<HclDiagnostic>) {
    let mut parser = HclBlockParser::new(file_name);
    if source.len() > MAX_HCL_BYTES {
        parser.push_error(
            "IAC_HCL_SIZE_LIMIT",
            1,
            format!(
                "HCL input exceeds max budget ({} > {MAX_HCL_BYTES} bytes)",
                source.len()
            ),
        );
        return (parser.blocks, parser.diags);
    }

    for (idx, raw_line) in source.lines().enumerate() {
        if parser.process_line(idx + 1, raw_line) {
            return (parser.blocks, parser.diags);
        }
    }

    if parser.depth != 0 {
        parser.push_error(
            "IAC_HCL_UNBALANCED_BRACES",
            source.lines().count().max(1),
            format!(
                "unclosed HCL block(s): {} brace(s) still open at EOF",
                parser.depth
            ),
        );
    }

    (parser.blocks, parser.diags)
}

fn parse_block_header(header: &str) -> (String, Vec<String>) {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in header.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
            continue;
        }
        if ch.is_whitespace() && !in_quotes {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    if tokens.is_empty() {
        return (String::new(), Vec::new());
    }
    let btype = tokens.remove(0);
    (btype, tokens)
}

fn parse_key_value(line: &str) -> Option<(String, String)> {
    let (left, right) = line.split_once('=')?;
    let key = left.trim();
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    let val = right.trim().trim_end_matches(',').trim();
    Some((key.to_string(), val.to_string()))
}
