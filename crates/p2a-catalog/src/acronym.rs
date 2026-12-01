const ACRONYM_STOPWORDS: &[&str] = &["and", "for", "of", "the", "on", "with", "apache"];

/// Derives an AWS-style acronym from a service display name so searches like `S3` or `EC2`
/// match official names that spell words out.
///
/// Examples:
/// - `"Amazon Simple Storage Service"` -> `Some("S3")`
/// - `"Amazon Elastic Compute Cloud"` -> `Some("EC2")`
/// - `"Amazon Simple Queue Service"` -> `Some("SQS")`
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
    let mut i = 0;
    while i < letters.len() {
        let mut run = 1;
        while i + run < letters.len() && letters[i + run] == letters[i] {
            run += 1;
        }
        acronym.push(letters[i]);
        if run > 1 {
            acronym.push_str(&run.to_string());
        }
        i += run;
    }

    if (2..=4).contains(&acronym.len())
        && !name
            .to_ascii_lowercase()
            .contains(&acronym.to_ascii_lowercase())
    {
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

#[cfg(test)]
mod tests {
    use super::service_acronym;

    #[test]
    fn computes_standard_aws_acronyms() {
        assert_eq!(
            service_acronym("Amazon Simple Storage Service").as_deref(),
            Some("S3")
        );
        assert_eq!(
            service_acronym("Amazon Elastic Compute Cloud").as_deref(),
            Some("EC2")
        );
        assert_eq!(
            service_acronym("Amazon Simple Queue Service").as_deref(),
            Some("SQS")
        );
        assert_eq!(
            service_acronym("Amazon Simple Notification Service").as_deref(),
            Some("SNS")
        );
        assert_eq!(service_acronym("AWS Lambda"), None);
    }
}
