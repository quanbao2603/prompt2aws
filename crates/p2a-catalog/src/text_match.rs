use std::cmp::Reverse;

use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::model::CatalogEntryKind;

pub(crate) fn update_best_phrase<'a>(
    best: &mut Option<(u8, Reverse<usize>, &'a CatalogIconEntry)>,
    cand: (u8, Reverse<usize>, &'a CatalogIconEntry),
) {
    let is_better = match *best {
        None => true,
        Some((bk, br, bent)) => (cand.0, cand.1, cand.2.id.as_str()) < (bk, br, bent.id.as_str()),
    };
    if is_better {
        *best = Some(cand);
    }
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

pub(crate) fn kind_from_entry_id_prefix(entry_id: &str) -> Option<CatalogEntryKind> {
    let prefix = entry_id.trim().split(':').next()?;
    match prefix.to_ascii_lowercase().as_str() {
        "service" => Some(CatalogEntryKind::Service),
        "resource" => Some(CatalogEntryKind::Resource),
        "group" => Some(CatalogEntryKind::Group),
        "category" => Some(CatalogEntryKind::Category),
        _ => None,
    }
}

pub(crate) fn kind_rank(kind: CatalogEntryKind, prefer_resource: bool) -> u8 {
    if prefer_resource {
        match kind {
            CatalogEntryKind::Resource => 0,
            CatalogEntryKind::Service => 1,
            CatalogEntryKind::Group => 2,
            CatalogEntryKind::Category => 3,
        }
    } else {
        match kind {
            CatalogEntryKind::Service => 0,
            CatalogEntryKind::Resource => 1,
            CatalogEntryKind::Group => 2,
            CatalogEntryKind::Category => 3,
        }
    }
}

pub(crate) fn is_container_image_hint(label: &str, subtitle: Option<&str>) -> bool {
    for raw in [Some(label), subtitle].into_iter().flatten() {
        let words = normalize_words(raw);
        if contains_whole_phrase(&words, "container image")
            || contains_whole_phrase(&words, "ecr image")
        {
            return true;
        }
    }
    false
}

pub(crate) fn is_explicit_resource_query(
    entry_id: Option<&str>,
    slug: Option<&str>,
    label: &str,
    subtitle: Option<&str>,
) -> bool {
    if entry_id
        .map(str::trim)
        .is_some_and(|eid| eid.to_ascii_lowercase().starts_with("resource:"))
    {
        return true;
    }

    const EXPLICIT_RESOURCE_PHRASES: &[&str] = &[
        "users",
        "user",
        "client",
        "clients",
        "container image",
        "ecr image",
        "nat gateway",
        "internet gateway",
        "vpc endpoint",
        "vpc endpoints",
        "alb",
        "nlb",
        "application load balancer",
        "network load balancer",
    ];

    for raw in [entry_id, slug, Some(label), subtitle]
        .into_iter()
        .flatten()
    {
        let words = normalize_words(raw);
        if words.is_empty() {
            continue;
        }
        for phrase in EXPLICIT_RESOURCE_PHRASES {
            if contains_whole_phrase(&words, phrase) {
                return true;
            }
        }
    }
    false
}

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

const NON_AWS_EXTERNAL_TOOLS: &[&str] = &[
    "git",
    "github",
    "github repository",
    "git repository",
    "github actions",
    "github action",
    "gitlab",
    "gitlab repository",
    "bitbucket",
    "test caller",
    "human reviewer",
    "packer",
    "hashicorp packer",
    "hashi corp packer",
    "email",
    "chats",
    "chat",
    "slack",
    "jira",
    "developer workstation",
    "simulated car",
    "simulated electric car",
    "simulated electric car data",
    "third party data",
    "saas partner data",
    "streaming data",
    "operational data",
    "others channels",
    "other channels",
    "external identity provider",
    "front end clients",
    "ci",
];

/// Returns `true` when `label` normalizes to a known non-AWS external tool, actor, or data source
/// (and is not explicitly prefixed with `"aws "` or `"amazon "`).
///
/// Prevents bare labels like `"Email"` or `"Chats"` from force-matching AWS SES or AWS Chatbot,
/// while allowing `"Amazon Simple Email Service"` and `"AWS Chatbot"` to resolve normally.
pub fn is_non_aws_external_tool(label: &str) -> bool {
    let norm = normalize_words(label);
    if norm.is_empty() || norm.starts_with("aws ") || norm.starts_with("amazon ") {
        return false;
    }
    NON_AWS_EXTERNAL_TOOLS.contains(&norm.as_str())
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

fn singular_multi_word(words: &str) -> Option<&str> {
    if words.contains(' ') && words.len() >= 5 {
        words.strip_suffix('s')
    } else {
        None
    }
}
