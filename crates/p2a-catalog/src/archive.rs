use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

use p2a_schema::catalog::{
    CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
};
use p2a_schema::CatalogEntryKind;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::acronym::service_acronym;
use crate::error::{catalog_error_codes, CatalogError};
use crate::svg_clean::clean_category_svg;

pub const AWS_ICONS_PAGE_URL: &str = "https://aws.amazon.com/architecture/icons/";
pub const GENERATED_CATALOG_SCHEMA_VERSION: u32 = 2;

/// Safety limits enforced against ZIP bombs and malformed archives.
pub const DEFAULT_MAX_ARCHIVE_ENTRIES: usize = 20_000;
pub const DEFAULT_MAX_SINGLE_SVG_BYTES: u64 = 2 * 1024 * 1024; // 2 MiB
pub const DEFAULT_MAX_TOTAL_SVG_BYTES: u64 = 128 * 1024 * 1024; // 128 MiB

/// Options passed into pure in-memory archive parsing.
#[derive(Debug, Clone)]
pub struct ArchiveSyncOptions {
    pub page_url: String,
    pub archive_url: Option<String>,
    pub retrieved_at: Option<String>,
    pub max_entries: usize,
    pub max_single_svg_bytes: u64,
    pub max_total_svg_bytes: u64,
}

impl Default for ArchiveSyncOptions {
    fn default() -> Self {
        Self {
            page_url: AWS_ICONS_PAGE_URL.to_string(),
            archive_url: None,
            retrieved_at: None,
            max_entries: DEFAULT_MAX_ARCHIVE_ENTRIES,
            max_single_svg_bytes: DEFAULT_MAX_SINGLE_SVG_BYTES,
            max_total_svg_bytes: DEFAULT_MAX_TOTAL_SVG_BYTES,
        }
    }
}

/// Deterministic output produced by parsing an official AWS icon archive in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedCatalogOutput {
    pub catalog: GeneratedCatalog,
    /// Relative normalized asset paths (`icons/...`) mapped to canonical SVG bytes.
    pub assets: BTreeMap<String, Vec<u8>>,
}

/// Pure HTML parser that discovers the latest `Icon-package_*.zip` URL from the official AWS icons page.
pub fn discover_archive_url_from_html(html: &str) -> Result<String, CatalogError> {
    let mut candidates = BTreeSet::new();
    let mut rest = html;

    while let Some(pos) = rest.find("https://") {
        let slice = &rest[pos..];
        let end = slice
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | '<' | '>' | ';'))
            .unwrap_or(slice.len());
        let url = &slice[..end];
        let lower = url.to_ascii_lowercase();
        if lower.ends_with(".zip") && lower.contains("icon-package") {
            candidates.insert(url.to_string());
        }
        rest = &slice[end.max(1)..];
    }

    candidates
        .into_iter()
        .next_back()
        .ok_or_else(|| CatalogError::DiscoveryFailed {
            code: catalog_error_codes::DISCOVERY_LINK_NOT_FOUND,
            message: "no official AWS icon-package *.zip URL found in page HTML".to_string(),
        })
}

/// Validates a ZIP entry path against Windows & POSIX path traversal, drive prefixes,
/// UNC paths, null bytes, and leading slashes.
pub fn validate_archive_entry_path(raw_path: &str) -> Result<(), CatalogError> {
    if raw_path.is_empty() {
        return Err(CatalogError::UnsafeArchivePath {
            code: catalog_error_codes::ARCHIVE_UNSAFE_PATH,
            path: raw_path.to_string(),
            reason: "empty entry path".to_string(),
        });
    }
    if raw_path.contains('\0') {
        return Err(CatalogError::UnsafeArchivePath {
            code: catalog_error_codes::ARCHIVE_UNSAFE_PATH,
            path: raw_path.to_string(),
            reason: "null byte in archive path".to_string(),
        });
    }
    if raw_path.contains('\\') {
        return Err(CatalogError::UnsafeArchivePath {
            code: catalog_error_codes::ARCHIVE_UNSAFE_PATH,
            path: raw_path.to_string(),
            reason: "backslash path separator is forbidden in archive entries".to_string(),
        });
    }
    if raw_path.starts_with('/') {
        return Err(CatalogError::UnsafeArchivePath {
            code: catalog_error_codes::ARCHIVE_UNSAFE_PATH,
            path: raw_path.to_string(),
            reason: "absolute path is forbidden".to_string(),
        });
    }
    let bytes = raw_path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(CatalogError::UnsafeArchivePath {
            code: catalog_error_codes::ARCHIVE_UNSAFE_PATH,
            path: raw_path.to_string(),
            reason: "Windows drive letter prefix is forbidden".to_string(),
        });
    }
    for segment in raw_path.split('/') {
        if segment == ".." {
            return Err(CatalogError::UnsafeArchivePath {
                code: catalog_error_codes::ARCHIVE_UNSAFE_PATH,
                path: raw_path.to_string(),
                reason: "parent directory traversal ('..') is forbidden".to_string(),
            });
        }
    }
    Ok(())
}

/// Computes deterministic `content_hash` covering canonical catalog metadata (excluding volatile
/// `source` provenance such as `archive_sha256` / `retrieved_at` and `content_hash` itself)
/// plus all sorted `(asset_path, svg_bytes)`.
pub fn compute_catalog_content_hash(
    catalog: &GeneratedCatalog,
    assets: &BTreeMap<String, Vec<u8>>,
) -> Result<String, CatalogError> {
    let mut normalized = catalog.clone();
    normalized.content_hash.clear();
    normalized.source = CatalogSource {
        page_url: String::new(),
        archive_url: None,
        archive_sha256: String::new(),
        release_date: None,
        retrieved_at: None,
    };
    normalized.categories.sort_by(|a, b| a.slug.cmp(&b.slug));
    normalized.icons.sort_by(|a, b| a.id.cmp(&b.id));

    let meta_bytes =
        serde_json::to_vec(&normalized).map_err(|err| CatalogError::Serialization {
            code: catalog_error_codes::SERIALIZATION_FAILED,
            message: err.to_string(),
        })?;

    let mut hasher = Sha256::new();
    hasher.update(&meta_bytes);
    for (path, content) in assets {
        hasher.update(path.as_bytes());
        hasher.update([0u8]);
        hasher.update(content);
        hasher.update([0u8]);
    }
    Ok(format!("sha256:{}", hex::encode(hasher.finalize())))
}

/// Computes SHA-256 hex digest with `"sha256:"` prefix over raw bytes.
pub fn sha256_prefixed(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("sha256:{}", hex::encode(hasher.finalize()))
}

/// Pure-bytes parser for official AWS Architecture Icons ZIP archives.
/// Zero filesystem, network, or wall-clock I/O; safe for native CLI and WASM.
pub fn parse_aws_icon_zip(
    zip_bytes: &[u8],
    options: &ArchiveSyncOptions,
) -> Result<SyncedCatalogOutput, CatalogError> {
    let archive_sha256 = sha256_prefixed(zip_bytes);
    let cursor = Cursor::new(zip_bytes);
    let mut archive = ZipArchive::new(cursor).map_err(|err| CatalogError::ArchiveOpen {
        code: catalog_error_codes::ARCHIVE_OPEN_FAILED,
        message: err.to_string(),
    })?;

    if archive.len() > options.max_entries {
        return Err(CatalogError::ArchiveLimitExceeded {
            code: catalog_error_codes::ARCHIVE_LIMIT_EXCEEDED,
            message: format!(
                "archive contains {} entries, exceeding limit {}",
                archive.len(),
                options.max_entries
            ),
        });
    }

    let mut categories: BTreeMap<String, (String, Vec<u8>)> = BTreeMap::new();
    let mut services: BTreeMap<String, ParsedService> = BTreeMap::new();
    let mut resources: BTreeMap<String, ParsedResource> = BTreeMap::new();
    let mut dark_resources: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut groups: BTreeMap<String, (String, Vec<u8>)> = BTreeMap::new();
    let mut dark_groups: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    let mut total_svg_bytes: u64 = 0;

    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|err| CatalogError::ArchiveRead {
                code: catalog_error_codes::ARCHIVE_READ_FAILED,
                path: format!("entry#{idx}"),
                message: err.to_string(),
            })?;

        let raw_name = entry.name().to_string();
        validate_archive_entry_path(&raw_name)?;

        if entry.is_dir() {
            continue;
        }
        // Reject UNIX symlink entries inside ZIP archives.
        if let Some(mode) = entry.unix_mode() {
            if (mode & 0o170000) == 0o120000 {
                return Err(CatalogError::UnsafeArchivePath {
                    code: catalog_error_codes::ARCHIVE_UNSAFE_PATH,
                    path: raw_name,
                    reason: "symbolic link entries are forbidden".to_string(),
                });
            }
        }

        if raw_name.starts_with("__MACOSX/") {
            continue;
        }
        let parts: Vec<&str> = raw_name.split('/').collect();
        let Some(file_name) = parts.last().copied() else {
            continue;
        };
        if file_name.starts_with('.') || !file_name.to_ascii_lowercase().ends_with(".svg") {
            continue;
        }

        let declared_size = entry.size();
        if declared_size > options.max_single_svg_bytes {
            return Err(CatalogError::ArchiveLimitExceeded {
                code: catalog_error_codes::ARCHIVE_LIMIT_EXCEEDED,
                message: format!(
                    "entry '{raw_name}' declared size {declared_size} exceeds {} bytes",
                    options.max_single_svg_bytes
                ),
            });
        }

        // Bounded read protects against spoofed ZIP uncompressed headers.
        let mut content = Vec::new();
        let mut limited = entry.take(options.max_single_svg_bytes.saturating_add(1));
        limited
            .read_to_end(&mut content)
            .map_err(|err| CatalogError::ArchiveRead {
                code: catalog_error_codes::ARCHIVE_READ_FAILED,
                path: raw_name.clone(),
                message: err.to_string(),
            })?;

        if content.len() as u64 > options.max_single_svg_bytes {
            return Err(CatalogError::ArchiveLimitExceeded {
                code: catalog_error_codes::ARCHIVE_LIMIT_EXCEEDED,
                message: format!(
                    "entry '{raw_name}' decompressed size exceeds {} bytes",
                    options.max_single_svg_bytes
                ),
            });
        }

        total_svg_bytes = total_svg_bytes.saturating_add(content.len() as u64);
        if total_svg_bytes > options.max_total_svg_bytes {
            return Err(CatalogError::ArchiveLimitExceeded {
                code: catalog_error_codes::ARCHIVE_LIMIT_EXCEEDED,
                message: format!(
                    "total decompressed SVG bytes exceeded {} bytes",
                    options.max_total_svg_bytes
                ),
            });
        }

        let stem = &file_name[..file_name.len() - 4];
        let top = parts[0];

        if top.starts_with("Category-Icons") {
            if let Some((raw_cat, size)) = parse_prefixed_sized(stem, "Arch-Category_") {
                if size == 64 {
                    let slug = slugify(raw_cat);
                    let name = category_display_name(&slug);
                    let cleaned = clean_category_svg(&content);
                    if categories.contains_key(&slug) {
                        return Err(CatalogError::DuplicateEntryId {
                            code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                            entry_id: format!("category:{slug}"),
                        });
                    }
                    categories.insert(slug, (name, cleaned));
                }
            }
        } else if top.starts_with("Architecture-Service-Icons") && parts.len() >= 2 {
            if let Some((raw_svc, size)) = parse_prefixed_sized(stem, "Arch_") {
                let category = slugify(parts[1].strip_prefix("Arch_").unwrap_or(parts[1]));
                let slug = slugify(raw_svc);
                let key = format!("{category}/{slug}");
                let should_replace = match services.get(&key) {
                    None => true,
                    Some(prev) => size > prev.size,
                };
                if should_replace {
                    services.insert(
                        key,
                        ParsedService {
                            slug,
                            name: display_name(raw_svc),
                            category,
                            size,
                            content,
                        },
                    );
                }
            }
        } else if top.starts_with("Resource-Icons") && parts.len() >= 2 {
            if let Some((raw_res, _size, is_dark)) = parse_resource_stem(stem) {
                let slug = slugify(raw_res);
                let raw_cat = slugify(parts[1].strip_prefix("Res_").unwrap_or(parts[1]));
                let category = canonical_category_alias(&raw_cat);
                let key = format!("{category}/{slug}");
                if is_dark {
                    dark_resources.insert(key, content);
                } else {
                    if resources.contains_key(&key) {
                        return Err(CatalogError::DuplicateEntryId {
                            code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                            entry_id: format!("resource:{category}:{slug}"),
                        });
                    }
                    resources.insert(
                        key,
                        ParsedResource {
                            raw: raw_res.to_string(),
                            slug,
                            category,
                            content,
                        },
                    );
                }
            }
        } else if top.starts_with("Architecture-Group-Icons") {
            if let Some((raw_grp, _size, is_dark)) = parse_group_stem(stem) {
                let slug = slugify(raw_grp);
                if is_dark {
                    dark_groups.insert(slug, content);
                } else {
                    if groups.contains_key(&slug) {
                        return Err(CatalogError::DuplicateEntryId {
                            code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                            entry_id: format!("group:{slug}"),
                        });
                    }
                    groups.insert(slug, (display_name(raw_grp), content));
                }
            }
        }
    }

    if categories.is_empty() && services.is_empty() && resources.is_empty() && groups.is_empty() {
        return Err(CatalogError::EmptyArchive {
            code: catalog_error_codes::ARCHIVE_EMPTY,
        });
    }

    build_catalog_output(
        categories,
        services,
        resources,
        dark_resources,
        groups,
        dark_groups,
        archive_sha256,
        options,
    )
}

struct ParsedService {
    slug: String,
    name: String,
    category: String,
    size: u32,
    content: Vec<u8>,
}

struct ParsedResource {
    raw: String,
    slug: String,
    category: String,
    content: Vec<u8>,
}

#[allow(clippy::too_many_arguments)]
fn build_catalog_output(
    categories: BTreeMap<String, (String, Vec<u8>)>,
    services: BTreeMap<String, ParsedService>,
    resources: BTreeMap<String, ParsedResource>,
    dark_resources: BTreeMap<String, Vec<u8>>,
    groups: BTreeMap<String, (String, Vec<u8>)>,
    dark_groups: BTreeMap<String, Vec<u8>>,
    archive_sha256: String,
    options: &ArchiveSyncOptions,
) -> Result<SyncedCatalogOutput, CatalogError> {
    let mut assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut icons: Vec<CatalogIconEntry> = Vec::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();

    // Map service slug (and aliases) -> full stable service entry_id for resource linking.
    let mut service_lookup: BTreeMap<String, String> = BTreeMap::new();
    for svc in services.values() {
        let entry_id = format!("service:{}:{}", svc.category, svc.slug);
        service_lookup.insert(svc.slug.clone(), entry_id);
    }
    for (alias, target_slug) in SERVICE_PREFIX_ALIASES {
        if let Some(target_id) = service_lookup.get(*target_slug).cloned() {
            service_lookup
                .entry((*alias).to_string())
                .or_insert(target_id);
        }
    }

    // Categories
    for (slug, (name, bytes)) in &categories {
        let id = format!("category:{slug}");
        ensure_unique_id(&mut seen_ids, &id)?;
        let asset = format!("icons/categories/{slug}.svg");
        assets.insert(asset.clone(), bytes.clone());
        icons.push(CatalogIconEntry {
            id,
            kind: CatalogEntryKind::Category,
            name: name.clone(),
            full_name: None,
            slug: slug.clone(),
            category: Some(slug.clone()),
            service_entry_id: None,
            aka: None,
            asset,
            asset_dark: None,
        });
    }

    // Services
    for svc in services.values() {
        let id = format!("service:{}:{}", svc.category, svc.slug);
        ensure_unique_id(&mut seen_ids, &id)?;
        let asset = format!("icons/services/{}/{}.svg", svc.category, svc.slug);
        assets.insert(asset.clone(), svc.content.clone());
        let aka = service_acronym(&svc.name);
        icons.push(CatalogIconEntry {
            id,
            kind: CatalogEntryKind::Service,
            name: svc.name.clone(),
            full_name: None,
            slug: svc.slug.clone(),
            category: Some(svc.category.clone()),
            service_entry_id: None,
            aka,
            asset,
            asset_dark: None,
        });
    }

    // Resources (preserve even when service_entry_id is None)
    for (key, res) in &resources {
        let id = format!("resource:{}:{}", res.category, res.slug);
        ensure_unique_id(&mut seen_ids, &id)?;
        let (service_entry_id, short_name) =
            match_resource_to_service(&res.raw, &res.slug, &service_lookup);
        let asset = format!("icons/resources/{}/{}.svg", res.category, res.slug);
        assets.insert(asset.clone(), res.content.clone());
        let asset_dark = dark_resources.get(key).map(|dark_bytes| {
            let dark_path = format!("icons/resources/{}/{}_dark.svg", res.category, res.slug);
            assets.insert(dark_path.clone(), dark_bytes.clone());
            dark_path
        });
        icons.push(CatalogIconEntry {
            id,
            kind: CatalogEntryKind::Resource,
            name: short_name,
            full_name: Some(display_name(&res.raw)),
            slug: res.slug.clone(),
            category: Some(res.category.clone()),
            service_entry_id,
            aka: None,
            asset,
            asset_dark,
        });
    }

    // Groups
    for (slug, (name, bytes)) in &groups {
        let id = format!("group:{slug}");
        ensure_unique_id(&mut seen_ids, &id)?;
        let asset = format!("icons/groups/{slug}.svg");
        assets.insert(asset.clone(), bytes.clone());
        let asset_dark = dark_groups.get(slug).map(|dark_bytes| {
            let dark_path = format!("icons/groups/{slug}_dark.svg");
            assets.insert(dark_path.clone(), dark_bytes.clone());
            dark_path
        });
        icons.push(CatalogIconEntry {
            id,
            kind: CatalogEntryKind::Group,
            name: name.clone(),
            full_name: None,
            slug: slug.clone(),
            category: None,
            service_entry_id: None,
            aka: None,
            asset,
            asset_dark,
        });
    }

    icons.sort_by(|a, b| a.id.cmp(&b.id));

    let mut category_slugs: BTreeSet<String> = categories.keys().cloned().collect();
    for svc in services.values() {
        category_slugs.insert(svc.category.clone());
    }
    for res in resources.values() {
        category_slugs.insert(res.category.clone());
    }

    let mut category_list: Vec<CatalogCategory> = category_slugs
        .into_iter()
        .map(|slug| {
            let name = categories
                .get(&slug)
                .map(|(n, _)| n.clone())
                .unwrap_or_else(|| category_display_name(&slug));
            CatalogCategory { slug, name }
        })
        .collect();
    category_list.sort_by(|a, b| a.slug.cmp(&b.slug));

    let release_date = options
        .archive_url
        .as_deref()
        .and_then(release_date_from_url);

    let mut catalog = GeneratedCatalog {
        schema_version: GENERATED_CATALOG_SCHEMA_VERSION,
        source: CatalogSource {
            page_url: options.page_url.clone(),
            archive_url: options.archive_url.clone(),
            archive_sha256,
            release_date,
            retrieved_at: options.retrieved_at.clone(),
        },
        content_hash: String::new(),
        counts: CatalogCounts {
            categories: categories.len(),
            services: services.len(),
            resources: resources.len(),
            groups: groups.len(),
        },
        categories: category_list,
        icons,
    };

    catalog.content_hash = compute_catalog_content_hash(&catalog, &assets)?;

    Ok(SyncedCatalogOutput { catalog, assets })
}

fn ensure_unique_id(seen: &mut BTreeSet<String>, id: &str) -> Result<(), CatalogError> {
    if !seen.insert(id.to_string()) {
        return Err(CatalogError::DuplicateEntryId {
            code: catalog_error_codes::DUPLICATE_ENTRY_ID,
            entry_id: id.to_string(),
        });
    }
    Ok(())
}

fn match_resource_to_service(
    raw: &str,
    slug: &str,
    service_lookup: &BTreeMap<String, String>,
) -> (Option<String>, String) {
    let segments: Vec<&str> = raw.split('_').collect();
    for i in (1..segments.len()).rev() {
        let candidate = slugify(&segments[..i].join("-"));
        if let Some(service_id) = service_lookup.get(&candidate) {
            let rest = segments[i..].join(" ");
            let short_name = if rest.trim().is_empty() {
                display_name(raw)
            } else {
                display_name(&rest)
            };
            return (Some(service_id.clone()), short_name);
        }
    }

    // Fallback: longest hyphen-prefix match
    let mut best: Option<(&str, &str)> = None;
    for (alias, target_id) in service_lookup {
        if slug == alias.as_str()
            || slug
                .strip_prefix(alias.as_str())
                .is_some_and(|rest| rest.starts_with('-'))
        {
            let is_better = best.is_none() || best.is_some_and(|(b, _)| alias.len() > b.len());
            if is_better {
                best = Some((alias.as_str(), target_id.as_str()));
            }
        }
    }

    if let Some((_, target_id)) = best {
        (Some(target_id.to_string()), display_name(raw))
    } else {
        (None, display_name(raw))
    }
}

fn parse_prefixed_sized<'a>(stem: &'a str, prefix: &str) -> Option<(&'a str, u32)> {
    let rest = stem.strip_prefix(prefix)?;
    let (name_part, size_part) = rest.rsplit_once('_')?;
    let size = size_part.parse::<u32>().ok()?;
    if name_part.is_empty() {
        return None;
    }
    Some((name_part, size))
}

fn parse_resource_stem(stem: &str) -> Option<(&str, u32, bool)> {
    let rest = stem.strip_prefix("Res_")?;
    let (without_theme, is_dark) = if let Some(s) = rest
        .strip_suffix("_Dark")
        .or_else(|| rest.strip_suffix("_dark"))
    {
        (s, true)
    } else if let Some(s) = rest
        .strip_suffix("_Light")
        .or_else(|| rest.strip_suffix("_light"))
    {
        (s, false)
    } else {
        (rest, false)
    };
    let (name_part, size_part) = without_theme.rsplit_once('_')?;
    let size = size_part.parse::<u32>().ok()?;
    if name_part.is_empty() {
        return None;
    }
    Some((name_part, size, is_dark))
}

fn parse_group_stem(stem: &str) -> Option<(&str, u32, bool)> {
    let (without_theme, is_dark) = if let Some(s) = stem
        .strip_suffix("_Dark")
        .or_else(|| stem.strip_suffix("_dark"))
    {
        (s, true)
    } else {
        (stem, false)
    };
    let (name_part, size_part) = without_theme.rsplit_once('_')?;
    let size = size_part.parse::<u32>().ok()?;
    if name_part.is_empty() {
        return None;
    }
    Some((name_part, size, is_dark))
}

fn release_date_from_url(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    let idx = lower.find("icon-package_")?;
    let after = &url[idx + "icon-package_".len()..];
    if after.len() < 8 {
        return None;
    }
    let digits = &after[..8];
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mm = &digits[0..2];
    let dd = &digits[2..4];
    let yyyy = &digits[4..8];
    Some(format!("{yyyy}-{mm}-{dd}"))
}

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

pub fn display_name(raw: &str) -> String {
    raw.split(['-', '_'])
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn canonical_category_alias(raw_slug: &str) -> String {
    match raw_slug {
        "iot" => "internet-of-things".to_string(),
        "management-governance" => "management-tools".to_string(),
        other => other.to_string(),
    }
}

fn category_display_name(slug: &str) -> String {
    match slug {
        "application-integration" => "Application Integration".to_string(),
        "artificial-intelligence" => "Artificial Intelligence".to_string(),
        "business-applications" => "Business Applications".to_string(),
        "cloud-financial-management" => "Cloud Financial Management".to_string(),
        "customer-enablement" => "Customer Enablement".to_string(),
        "customer-experience" => "Customer Experience".to_string(),
        "developer-tools" => "Developer Tools".to_string(),
        "end-user-computing" => "End User Computing".to_string(),
        "front-end-web-mobile" => "Front-End Web & Mobile".to_string(),
        "general-icons" => "General Icons".to_string(),
        "internet-of-things" => "Internet of Things".to_string(),
        "management-tools" => "Management & Governance".to_string(),
        "media-services" => "Media Services".to_string(),
        "migration-modernization" => "Migration & Modernization".to_string(),
        "multicloud-and-hybrid" => "Multicloud & Hybrid".to_string(),
        "networking-content-delivery" => "Networking & Content Delivery".to_string(),
        "quantum-technologies" => "Quantum Technologies".to_string(),
        "security-identity" => "Security, Identity & Compliance".to_string(),
        other => other
            .split('-')
            .filter(|s| !s.is_empty())
            .map(|word| {
                let mut chars = word.chars();
                match chars.next() {
                    Some(first) => {
                        let mut s = first.to_ascii_uppercase().to_string();
                        s.push_str(chars.as_str());
                        s
                    }
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}

const SERVICE_PREFIX_ALIASES: &[(&str, &str)] = &[
    ("aws-iot", "aws-iot-core"),
    ("amazon-vpc", "amazon-virtual-private-cloud"),
    (
        "aws-identity-access-management",
        "aws-identity-and-access-management",
    ),
    ("amazon-elastic-file-system", "amazon-efs"),
    ("amazon-msk", "amazon-managed-streaming-for-apache-kafka"),
    ("amazon-s3", "amazon-simple-storage-service"),
    ("amazon-ec2-instance", "amazon-ec2"),
];
