/// Discovers the latest official `Icon-package_*.zip` HTTPS link from AWS Icons page HTML.
/// Pure function over HTML text (no HTTP calls).
pub fn discover_aws_icon_archive_url(html: &str) -> Option<String> {
    let mut candidates: Vec<String> = Vec::new();
    let mut rest = html;

    while let Some(pos) = rest.find("https://") {
        let slice = &rest[pos..];
        let end = slice
            .find(['"', '\'', ')', '>', '<', ' ', '\t', '\n', '\r'])
            .unwrap_or(slice.len());
        let url = &slice[..end];
        let lower = url.to_ascii_lowercase();
        if lower.ends_with(".zip") && lower.contains("icon-package") {
            candidates.push(url.to_string());
        }
        rest = &slice[end.max(1)..];
    }

    candidates.sort();
    candidates.dedup();
    candidates.pop()
}

/// Extracts an ISO release date (`YYYY-MM-DD`) from `Icon-package_MMDDYYYY` URLs.
pub fn release_date_from_url(archive_url: &str) -> Option<String> {
    let lower = archive_url.to_ascii_lowercase();
    let marker = "icon-package_";
    let start = lower.find(marker)? + marker.len();
    let stamp = archive_url.get(start..start + 8)?;
    if !stamp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mm = &stamp[0..2];
    let dd = &stamp[2..4];
    let yyyy = &stamp[4..8];
    Some(format!("{yyyy}-{mm}-{dd}"))
}
