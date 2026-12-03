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

/// Output of deterministic greedy word wrapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrappedText {
    pub lines: Vec<String>,
    pub width: i32,
    pub height: i32,
    pub widened: bool,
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
                    // Break oversized unbroken token by character so it does not explode box width.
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
