//! Leaf text normalization and how non-AWS external tools are recognized from classifier rules.

use p2a_schema::catalog::CatalogIconEntry;

use crate::descriptors::NonAwsExternalRules;

pub(crate) fn normalize_words(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        if ch == '&' {
            if !prev_space {
                out.push(' ');
            }
            out.push_str("and");
            out.push(' ');
            prev_space = true;
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

pub(crate) fn normalize_slug(input: &str) -> String {
    normalize_words(input).replace(' ', "-")
}

pub(crate) fn contains_whole_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let left_ok = abs == 0 || bytes[abs - 1] == b' ';
        let right_ok = abs + nlen == bytes.len() || bytes[abs + nlen] == b' ';
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

pub(crate) fn longest_icon_phrase_match(icon: &CatalogIconEntry, norm_label: &str) -> usize {
    let mut max_len = 0usize;

    let name_norm = normalize_words(&icon.name);
    if !name_norm.is_empty() && contains_whole_phrase(norm_label, &name_norm) {
        max_len = max_len.max(name_norm.len());
    }

    if let Some(full) = icon.full_name.as_deref() {
        let full_norm = normalize_words(full);
        if !full_norm.is_empty() && contains_whole_phrase(norm_label, &full_norm) {
            max_len = max_len.max(full_norm.len());
        } else if let Some(singular) = singular_multi_word(&full_norm) {
            if contains_whole_phrase(norm_label, singular) {
                max_len = max_len.max(singular.len());
            }
        }
    }

    if let Some(aka) = icon.aka.as_deref() {
        let aka_norm = normalize_words(aka);
        if aka_norm.len() >= 2 && contains_whole_phrase(norm_label, &aka_norm) {
            max_len = max_len.max(aka_norm.len());
        }
    }

    let slug_words = normalize_words(&icon.slug);
    if !slug_words.is_empty() && contains_whole_phrase(norm_label, &slug_words) {
        max_len = max_len.max(slug_words.len());
    }
    let stripped_slug = icon
        .slug
        .strip_prefix("aws-")
        .or_else(|| icon.slug.strip_prefix("amazon-"));
    if let Some(stripped) = stripped_slug {
        let stripped_words = normalize_words(stripped);
        if stripped_words.len() >= 2 && contains_whole_phrase(norm_label, &stripped_words) {
            max_len = max_len.max(stripped_words.len());
        } else if let Some(singular) = singular_multi_word(&stripped_words) {
            if contains_whole_phrase(norm_label, singular) {
                max_len = max_len.max(singular.len());
            }
        }
    }

    max_len
}

fn singular_multi_word(words: &str) -> Option<&str> {
    if words.contains(' ') && words.len() >= 5 {
        words.strip_suffix('s')
    } else {
        None
    }
}

pub(crate) fn is_non_aws_with_rules(label: &str, rules: &NonAwsExternalRules) -> bool {
    let norm = normalize_words(label);
    if norm.is_empty()
        || rules
            .aws_bypass_prefixes
            .iter()
            .any(|p| norm.starts_with(p.as_str()))
    {
        return false;
    }
    if rules.exact_tools.iter().any(|t| t == &norm)
        || rules
            .vcs_prefixes
            .iter()
            .any(|p| norm.starts_with(p.as_str()))
        || rules.synthetic_exact.iter().any(|t| t == &norm)
        || rules
            .synthetic_prefixes
            .iter()
            .any(|p| norm.starts_with(p.as_str()))
        || rules
            .synthetic_suffixes
            .iter()
            .any(|s| norm.ends_with(s.as_str()))
        || rules
            .external_prefixes
            .iter()
            .any(|p| norm.starts_with(p.as_str()))
        || rules
            .external_suffixes
            .iter()
            .any(|s| norm.ends_with(s.as_str()))
        || rules.external_exact.iter().any(|t| t == &norm)
    {
        return true;
    }
    if !rules.test_caller_prefix.is_empty()
        && !rules.test_caller_suffix.is_empty()
        && norm.starts_with(rules.test_caller_prefix.as_str())
        && norm.ends_with(rules.test_caller_suffix.as_str())
    {
        return true;
    }
    !rules.other_channels_suffix.is_empty()
        && rules
            .other_channels_prefixes
            .iter()
            .any(|p| norm.starts_with(p.as_str()))
        && norm.ends_with(rules.other_channels_suffix.as_str())
}
