//! Pure-Rust deterministic Unicode Extended Grapheme Cluster segmentation (UAX #29 subset).
//!
//! Ensures Vietnamese NFC/NFD combining sequences, variation selectors, regional indicators,
//! Hangul Jamo, and emoji ZWJ sequences are never split when wrapping or ellipsizing labels.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gcb {
    Cr,
    Lf,
    Control,
    Extend,
    Zwj,
    RegionalIndicator,
    Prepend,
    L,
    V,
    T,
    Lv,
    Lvt,
    Other,
}

/// Returns `true` for combining marks and zero-width joiners/selectors that contribute `0`
/// advance width in `ApproxTextMeasurer`.
pub(crate) const fn is_zero_width_in_cluster(ch: char) -> bool {
    matches!(ch, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}') || is_extend_or_vs(ch)
}

const fn is_extend_or_vs(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0900..=0x0903
            | 0x093A..=0x094F
            | 0x0951..=0x0957
            | 0x0962..=0x0963
            | 0x0E31
            | 0x0E34..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0x3099..=0x309A
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0x1F3FB..=0x1F3FF
            | 0xE0020..=0xE007F
            | 0xE0100..=0xE01EF
    )
}

const fn is_extended_pictographic(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x203C
            | 0x2049
            | 0x2122
            | 0x2139
            | 0x2194..=0x21AA
            | 0x231A..=0x23FA
            | 0x25AA..=0x25FE
            | 0x2600..=0x27BF
            | 0x2B05..=0x2B55
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
            | 0x1F000..=0x1FAFF
    )
}

const fn classify(ch: char) -> Gcb {
    if ch == '\r' {
        return Gcb::Cr;
    }
    if ch == '\n' {
        return Gcb::Lf;
    }
    if ch == '\u{200D}' {
        return Gcb::Zwj;
    }
    if ch == '\u{200C}' || is_extend_or_vs(ch) {
        return Gcb::Extend;
    }
    let cp = ch as u32;
    if matches!(cp, 0x0000..=0x001F | 0x007F..=0x009F | 0x2028 | 0x2029) {
        return Gcb::Control;
    }
    if matches!(cp, 0x1F1E6..=0x1F1FF) {
        return Gcb::RegionalIndicator;
    }
    if matches!(cp, 0x0600..=0x0605 | 0x06DD | 0x070F | 0x08E2) {
        return Gcb::Prepend;
    }
    if matches!(cp, 0x1100..=0x115F | 0xA960..=0xA97C) {
        return Gcb::L;
    }
    if matches!(cp, 0x1160..=0x11A7 | 0xD7B0..=0xD7C6) {
        return Gcb::V;
    }
    if matches!(cp, 0x11A8..=0x11FF | 0xD7CB..=0xD7FB) {
        return Gcb::T;
    }
    if matches!(cp, 0xAC00..=0xD7A3) {
        if (cp - 0xAC00).is_multiple_of(28) {
            return Gcb::Lv;
        }
        return Gcb::Lvt;
    }
    Gcb::Other
}

/// Splits `s` into Extended Grapheme Cluster slices (`&str`) deterministically.
pub fn grapheme_clusters(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut iter = s.char_indices();
    let Some((mut cluster_start, first_ch)) = iter.next() else {
        return out;
    };
    let mut prev_gcb = classify(first_ch);
    let mut saw_ext_pic = is_extended_pictographic(first_ch);
    let mut ri_run = usize::from(prev_gcb == Gcb::RegionalIndicator);

    for (idx, ch) in iter {
        let cur_gcb = classify(ch);
        let cur_ext_pic = is_extended_pictographic(ch);

        let no_break = match (prev_gcb, cur_gcb) {
            // GB3: CR x LF
            (Gcb::Cr, Gcb::Lf) => true,
            // GB4 & GB5: break around Control / CR / LF
            (Gcb::Cr | Gcb::Lf | Gcb::Control, _) | (_, Gcb::Cr | Gcb::Lf | Gcb::Control) => false,
            // GB6-GB8: Hangul syllable sequences
            (Gcb::L, Gcb::L | Gcb::V | Gcb::Lv | Gcb::Lvt)
            | (Gcb::Lv | Gcb::V, Gcb::V | Gcb::T)
            | (Gcb::Lvt | Gcb::T, Gcb::T) => true,
            // GB9: x (Extend | ZWJ)
            (_, Gcb::Extend | Gcb::Zwj) => true,
            // GB9a/b: Prepend x
            (Gcb::Prepend, _) => true,
            // GB11: ExtPic Extend* ZWJ x ExtPic
            (Gcb::Zwj, _) if saw_ext_pic && cur_ext_pic => true,
            // GB12/13: Regional Indicator pairs
            (Gcb::RegionalIndicator, Gcb::RegionalIndicator) if ri_run % 2 == 1 => true,
            _ => false,
        };

        if no_break {
            if cur_gcb == Gcb::RegionalIndicator {
                ri_run += 1;
            } else if cur_gcb != Gcb::Extend && cur_gcb != Gcb::Zwj {
                ri_run = 0;
            }
            if cur_ext_pic {
                saw_ext_pic = true;
            } else if cur_gcb != Gcb::Extend && cur_gcb != Gcb::Zwj {
                saw_ext_pic = false;
            }
        } else {
            out.push(&s[cluster_start..idx]);
            cluster_start = idx;
            saw_ext_pic = cur_ext_pic;
            ri_run = usize::from(cur_gcb == Gcb::RegionalIndicator);
        }
        prev_gcb = cur_gcb;
    }
    out.push(&s[cluster_start..]);
    out
}

/// Strips non-whitespace control characters and normalizes tabs/CRLF for safe edge label rendering.
pub(crate) fn sanitize_edge_label_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_cr = false;
    for ch in text.chars() {
        if ch == '\r' {
            out.push('\n');
            prev_cr = true;
            continue;
        }
        if ch == '\n' {
            if !prev_cr {
                out.push('\n');
            }
            prev_cr = false;
            continue;
        }
        prev_cr = false;
        if ch == '\t' {
            out.push(' ');
            continue;
        }
        if ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') {
            continue;
        }
        out.push(ch);
    }
    out.trim().to_string()
}
