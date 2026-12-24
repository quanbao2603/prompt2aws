const ACRONYM_STOPWORDS: &[&str] = &["and", "for", "of", "the", "on", "with", "apache"];

/// Converts raw AWS archive folder/file tokens to canonical kebab-case slugs.
pub fn slugify(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut prev_dash = true;

    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }

    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Converts raw archive names (`Amazon-Simple-Storage-Service`) to display names.
pub fn display_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;

    for ch in raw.chars() {
        if ch == '-' || ch == '_' || ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }

    out.trim().to_string()
}

/// Derives AWS-style acronyms (`Simple Storage Service` -> `S3`, `Elastic Compute Cloud` -> `EC2`).
pub fn service_acronym(name: &str) -> Option<String> {
    let stripped = strip_aws_prefix(name);
    let words: Vec<&str> = stripped
        .split_whitespace()
        .filter(|w| {
            w.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && !ACRONYM_STOPWORDS.contains(&w.to_ascii_lowercase().as_str())
        })
        .collect();

    if words.len() < 3 {
        return None;
    }

    let letters: Vec<char> = words
        .iter()
        .filter_map(|w| w.chars().next().map(|c| c.to_ascii_uppercase()))
        .collect();

    let mut acronym = String::new();
    let mut idx = 0;
    while idx < letters.len() {
        let ch = letters[idx];
        let mut run = 1;
        while idx + run < letters.len() && letters[idx + run] == ch {
            run += 1;
        }
        acronym.push(ch);
        if run > 1 {
            acronym.push_str(&run.to_string());
        }
        idx += run;
    }

    if (2..=4).contains(&acronym.len()) {
        Some(acronym)
    } else {
        None
    }
}

fn strip_aws_prefix(name: &str) -> &str {
    let trimmed = name.trim();
    for prefix in ["AWS ", "aws ", "Amazon ", "amazon "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return rest;
        }
    }
    trimmed
}
