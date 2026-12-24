//! Shared display-name resolution for AWS icon archive category slugs.

use crate::acronym::display_name;
use crate::descriptors::embedded_descriptor_document;

pub(crate) fn category_display_name(slug: &str) -> String {
    if let Ok(doc) = embedded_descriptor_document() {
        if let Some(name) = doc.classifier_rules.category_display_names.get(slug) {
            return name.clone();
        }
    }
    display_name(slug)
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
