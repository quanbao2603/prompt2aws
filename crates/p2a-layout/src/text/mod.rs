//! Deterministic integer text measurement, node/annotation `wrap_text` (ADR-001 D8),
//! and bounded edge-only chip wrapping (`wrap_edge_label_bounded`, ADR-014).

mod grapheme;

pub use self::grapheme::grapheme_clusters;
use self::grapheme::{is_zero_width_in_cluster, sanitize_edge_label_text};
use crate::geometry::{snap_up_to_grid, IntSize};

/// Shared edge-label chip typography & sizing contract (used by `p2a-layout`, `p2a-export` SVG, and Canvas).
pub const EDGE_LABEL_MAX_CONTENT_WIDTH: i32 = 160;
pub const EDGE_LABEL_MAX_LINES: usize = 2;
pub const EDGE_LABEL_PAD_X: i32 = 4;
pub const EDGE_LABEL_PAD_Y: i32 = 2;
pub const EDGE_LABEL_FONT_SIZE: i32 = 10;
pub const EDGE_LABEL_LINE_HEIGHT: i32 = 12;
pub const EDGE_LABEL_ASCENT: i32 = 9;
pub const EDGE_LABEL_CHIP_STROKE_CLEARANCE: i32 = 2;

/// Deterministic single-line text width measurement trait.
///
/// Implementations must be pure integer functions so native and WASM produce
/// identical line breaks and bounding boxes.
pub trait TextMeasurer {
    /// Returns the measured pixel width of `text` at `font_size` logical px.
    fn measure_line_width(&self, text: &str, font_size: i32) -> i32;
}

/// Conservative integer-table text measurer (hundredths of em per character).
///
/// CJK / full-width codepoints are treated as `1.00 em` (100 hundredths).
#[derive(Debug, Default, Clone, Copy)]
pub struct ApproxTextMeasurer;

impl ApproxTextMeasurer {
    const fn char_width_hundredths_em(ch: char) -> i32 {
        if is_zero_width_in_cluster(ch) {
            return 0;
        }
        if ch.is_ascii() {
            match ch {
                ' ' => 30,
                'i' | 'l' | 'I' | '1' | '.' | ',' | ';' | ':' | '\'' | '|' | '!' => 32,
                'f' | 'r' | 't' | 'j' | '(' | ')' | '[' | ']' | '{' | '}' | '"' | '-' | '/' => 42,
                'm' | 'w' | 'M' | 'W' | '@' | '#' | '%' | '&' => 86,
                'A'..='Z' => 68,
                '0'..='9' => 60,
                'a'..='z' => 56,
                _ => 60,
            }
        } else if is_wide_cjk_or_fullwidth(ch) {
            100
        } else {
            64
        }
    }
}

const fn is_wide_cjk_or_fullwidth(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
    )
}

impl TextMeasurer for ApproxTextMeasurer {
    fn measure_line_width(&self, text: &str, font_size: i32) -> i32 {
        if text.is_empty() || font_size <= 0 {
            return 0;
        }
        let mut total_hundredths: i64 = 0;
        for ch in text.chars() {
            total_hundredths =
                total_hundredths.saturating_add(i64::from(Self::char_width_hundredths_em(ch)));
        }
        // Conservative ceiling division: ceil(total_hundredths * font_size / 100)
        let scaled = total_hundredths.saturating_mul(i64::from(font_size));
        let px = (scaled.saturating_add(99)) / 100;
        i32::try_from(px).unwrap_or(i32::MAX / 4)
    }
}

/// Output of deterministic greedy word wrapping for nodes and annotations (ADR-001 D8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrappedText {
    pub lines: Vec<String>,
    pub width: i32,
    pub height: i32,
    pub widened: bool,
}

/// Output of bounded edge-only display wrapping (ADR-014).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrappedEdgeLabel {
    pub lines: Vec<String>,
    pub content_width: i32,
    pub content_height: i32,
    pub truncated: bool,
}

/// Computes the grid-snapped outer chip size from edge label content dimensions.
pub fn edge_label_chip_outer_size(content_w: i32, content_h: i32, grid: i32) -> IntSize {
    if content_w <= 0 || content_h <= 0 {
        return IntSize::ZERO;
    }
    IntSize::new(
        snap_up_to_grid(content_w.saturating_add(EDGE_LABEL_PAD_X * 2), grid),
        snap_up_to_grid(content_h.saturating_add(EDGE_LABEL_PAD_Y * 2), grid),
    )
}

/// Wraps `text` greedily within `max_width`. If line count exceeds `max_lines`,
/// progressively widens the target width rather than truncating text (sets `widened = true`).
pub fn wrap_text(
    text: &str,
    max_width: i32,
    font_size: i32,
    line_height: i32,
    max_lines: usize,
    measurer: &dyn TextMeasurer,
) -> WrappedText {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return WrappedText {
            lines: Vec::new(),
            width: 0,
            height: 0,
            widened: false,
        };
    }

    let safe_max_lines = max_lines.max(1);
    let mut target_width = max_width.max(font_size.max(8) * 2);
    let mut widened = false;
    let mut lines = greedy_wrap_once(trimmed, target_width, font_size, measurer);

    // Widen iteratively (capped at 12 doublings) until line count fits `max_lines`.
    for _ in 0..12 {
        if lines.len() <= safe_max_lines {
            break;
        }
        widened = true;
        target_width = target_width
            .saturating_add(target_width / 2)
            .max(target_width + 32);
        lines = greedy_wrap_once(trimmed, target_width, font_size, measurer);
    }

    let measured_w = lines
        .iter()
        .map(|line| measurer.measure_line_width(line, font_size))
        .max()
        .unwrap_or(0);
    let measured_h = i32::try_from(lines.len())
        .unwrap_or(i32::MAX / 4)
        .saturating_mul(line_height.max(1));

    WrappedText {
        lines,
        width: measured_w,
        height: measured_h,
        widened,
    }
}

/// Edge-only bounded display wrapping: clamps to `max_width` (default `160px`) and `max_lines`
/// (default `2`), breaking unbroken tokens by Extended Grapheme Cluster and appending `…`
/// when truncated without ever splitting combining marks (NFC/NFD) or ZWJ sequences.
pub fn wrap_edge_label_bounded(
    text: &str,
    max_width: i32,
    font_size: i32,
    line_height: i32,
    max_lines: usize,
    measurer: &dyn TextMeasurer,
) -> WrappedEdgeLabel {
    let sanitized = sanitize_edge_label_text(text);
    if sanitized.is_empty() {
        return WrappedEdgeLabel {
            lines: Vec::new(),
            content_width: 0,
            content_height: 0,
            truncated: false,
        };
    }

    let safe_max_width = max_width.max(font_size.max(8));
    let safe_max_lines = max_lines.max(1);
    let all_lines = greedy_wrap_grapheme_safe(&sanitized, safe_max_width, font_size, measurer);

    let (lines, truncated) = if all_lines.len() <= safe_max_lines {
        (all_lines, false)
    } else {
        let mut kept: Vec<String> = all_lines.into_iter().take(safe_max_lines).collect();
        if let Some(last) = kept.last_mut() {
            *last = ellipsize_line_grapheme_safe(last, safe_max_width, font_size, measurer);
        }
        (kept, true)
    };

    let content_width = lines
        .iter()
        .map(|line| measurer.measure_line_width(line, font_size))
        .max()
        .unwrap_or(0)
        .max(1);
    let content_height = i32::try_from(lines.len())
        .unwrap_or(1)
        .saturating_mul(line_height.max(1));

    WrappedEdgeLabel {
        lines,
        content_width,
        content_height,
        truncated,
    }
}

fn ellipsize_line_grapheme_safe(
    line: &str,
    max_width: i32,
    font_size: i32,
    measurer: &dyn TextMeasurer,
) -> String {
    let mut clusters = grapheme_clusters(line.trim_end());
    while !clusters.is_empty() {
        let mut candidate = clusters.concat();
        candidate.push('…');
        if measurer.measure_line_width(&candidate, font_size) <= max_width {
            return candidate;
        }
        clusters.pop();
        while clusters.last().is_some_and(|c| c.trim().is_empty()) {
            clusters.pop();
        }
    }
    "…".to_string()
}

fn greedy_wrap_grapheme_safe(
    text: &str,
    max_width: i32,
    font_size: i32,
    measurer: &dyn TextMeasurer,
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw_para in text.split('\n') {
        let words: Vec<&str> = raw_para.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let mut current = String::new();
        for word in words {
            if current.is_empty() {
                if measurer.measure_line_width(word, font_size) <= max_width {
                    current.push_str(word);
                } else {
                    push_broken_word_graphemes(
                        word,
                        max_width,
                        font_size,
                        measurer,
                        &mut lines,
                        &mut current,
                    );
                }
            } else {
                let candidate = format!("{current} {word}");
                if measurer.measure_line_width(&candidate, font_size) <= max_width {
                    current = candidate;
                } else {
                    lines.push(current);
                    current = String::new();
                    if measurer.measure_line_width(word, font_size) <= max_width {
                        current.push_str(word);
                    } else {
                        push_broken_word_graphemes(
                            word,
                            max_width,
                            font_size,
                            measurer,
                            &mut lines,
                            &mut current,
                        );
                    }
                }
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    lines
}

fn push_broken_word_graphemes(
    word: &str,
    max_width: i32,
    font_size: i32,
    measurer: &dyn TextMeasurer,
    lines: &mut Vec<String>,
    current: &mut String,
) {
    for cluster in grapheme_clusters(word) {
        let mut candidate = current.clone();
        candidate.push_str(cluster);
        if !current.is_empty() && measurer.measure_line_width(&candidate, font_size) > max_width {
            lines.push(core::mem::take(current));
        }
        current.push_str(cluster);
    }
}

fn greedy_wrap_once(
    text: &str,
    max_width: i32,
    font_size: i32,
    measurer: &dyn TextMeasurer,
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw_para in text.split('\n') {
        let words: Vec<&str> = raw_para.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let mut current = String::new();
        for word in words {
            if current.is_empty() {
                if measurer.measure_line_width(word, font_size) <= max_width {
                    current.push_str(word);
                } else {
                    push_broken_word(
                        word,
                        max_width,
                        font_size,
                        measurer,
                        &mut lines,
                        &mut current,
                    );
                }
            } else {
                let candidate = format!("{current} {word}");
                if measurer.measure_line_width(&candidate, font_size) <= max_width {
                    current = candidate;
                } else {
                    lines.push(current);
                    current = String::new();
                    if measurer.measure_line_width(word, font_size) <= max_width {
                        current.push_str(word);
                    } else {
                        push_broken_word(
                            word,
                            max_width,
                            font_size,
                            measurer,
                            &mut lines,
                            &mut current,
                        );
                    }
                }
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    lines
}

fn push_broken_word(
    word: &str,
    max_width: i32,
    font_size: i32,
    measurer: &dyn TextMeasurer,
    lines: &mut Vec<String>,
    current: &mut String,
) {
    for ch in word.chars() {
        let mut candidate = current.clone();
        candidate.push(ch);
        if !current.is_empty() && measurer.measure_line_width(&candidate, font_size) > max_width {
            lines.push(core::mem::take(current));
        }
        current.push(ch);
    }
}
