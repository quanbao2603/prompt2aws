use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read};

use p2a_schema::catalog::{
    CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
};
use p2a_schema::CatalogEntryKind;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::acronym::{display_name, service_acronym, slugify};
use crate::error::{catalog_error_codes, CatalogError};
use crate::svg_clean::clean_category_svg;

pub const OFFICIAL_AWS_ICONS_PAGE_URL: &str = "https://aws.amazon.com/architecture/icons/";
pub const GENERATED_CATALOG_SCHEMA_VERSION: u32 = 2;

/// Security and resource bounds for in-memory ZIP archive extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveParseOptions {
    pub max_entries: usize,
    pub max_single_svg_bytes: u64,
    pub max_total_svg_bytes: u64,
}

impl Default for ArchiveParseOptions {
    fn default() -> Self {
        Self {
            max_entries: 20_000,
            max_single_svg_bytes: 2 * 1024 * 1024,
            max_total_svg_bytes: 128 * 1024 * 1024,
        }
    }
}

/// Optional provenance metadata supplied by the caller (pure crate never touches wall clock).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArchiveProvenance {
    pub page_url: Option<String>,
    pub archive_url: Option<String>,
    pub retrieved_at: Option<String>,
}

/// Output of parsing an official AWS Architecture Icons ZIP archive in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedCatalogOutput {
    pub catalog: GeneratedCatalog,
    /// Relative normalized forward-slash asset paths -> canonical SVG bytes.
    pub assets: BTreeMap<String, Vec<u8>>,
}

/// Validates an archive member path against Unix/Windows traversal, drive letters, UNC paths,
/// null bytes, and control characters.
pub fn validate_archive_entry_path(raw_path: &str) -> Result<String, CatalogError> {
    if raw_path.is_empty() {
        return Err(CatalogError::Archive {
            code: catalog_error_codes::PATH_TRAVERSAL,
            message: "archive entry path must not be empty".to_string(),
        });
    }
    if raw_path.contains('\0') || raw_path.chars().any(|c| c.is_control()) {
        return Err(CatalogError::Archive {
            code: catalog_error_codes::PATH_TRAVERSAL,
            message: format!("archive entry contains forbidden control character: '{raw_path}'"),
        });
    }
    if raw_path.starts_with('/') || raw_path.starts_with('\\') {
        return Err(CatalogError::Archive {
            code: catalog_error_codes::PATH_TRAVERSAL,
            message: format!("archive entry must not be absolute or UNC path: '{raw_path}'"),
        });
    }
    if raw_path.contains('\\') {
        return Err(CatalogError::Archive {
            code: catalog_error_codes::PATH_TRAVERSAL,
            message: format!("archive entry must not contain backslash separator: '{raw_path}'"),
        });
    }
    // Windows drive letter prefix such as `C:` or `c:/...`
    let bytes = raw_path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(CatalogError::Archive {
            code: catalog_error_codes::PATH_TRAVERSAL,
            message: format!("archive entry must not contain Windows drive prefix: '{raw_path}'"),
        });
    }

    for segment in raw_path.split('/') {
        if segment == ".." || segment == "." {
            return Err(CatalogError::Archive {
                code: catalog_error_codes::PATH_TRAVERSAL,
                message: format!("archive entry contains traversal segment: '{raw_path}'"),
            });
        }
        if segment.contains(':') {
            return Err(CatalogError::Archive {
                code: catalog_error_codes::PATH_TRAVERSAL,
                message: format!("archive entry segment contains forbidden ':': '{raw_path}'"),
            });
        }
    }

    Ok(raw_path.to_string())
}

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

/// Computes deterministic SHA-256 over canonical catalog metadata (excluding volatile timestamps)
/// and all canonical SVG asset bytes.
pub fn compute_catalog_content_hash(
    catalog: &GeneratedCatalog,
    assets: &BTreeMap<String, Vec<u8>>,
) -> Result<String, CatalogError> {
    #[derive(serde::Serialize)]
    struct HashProjection<'a> {
        schema_version: u32,
        counts: &'a CatalogCounts,
        categories: &'a [CatalogCategory],
        icons: &'a [CatalogIconEntry],
    }

    let projection = HashProjection {
        schema_version: catalog.schema_version,
        counts: &catalog.counts,
        categories: &catalog.categories,
        icons: &catalog.icons,
    };

    let meta_bytes = serde_json::to_vec(&projection).map_err(|err| CatalogError::Parse {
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

/// Parses an official AWS Architecture Icons ZIP archive completely in memory.
pub fn parse_aws_icon_zip(
    bytes: &[u8],
    provenance: ArchiveProvenance,
    options: ArchiveParseOptions,
) -> Result<SyncedCatalogOutput, CatalogError> {
    let archive_sha256 = {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        format!("sha256:{}", hex::encode(hasher.finalize()))
    };

    let cursor = Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor).map_err(|err| CatalogError::Archive {
        code: catalog_error_codes::ARCHIVE_INVALID,
        message: err.to_string(),
    })?;

    if archive.len() > options.max_entries {
        return Err(CatalogError::Archive {
            code: catalog_error_codes::ZIP_BOMB_LIMIT,
            message: format!(
                "archive contains {} entries, exceeding max_entries {}",
                archive.len(),
                options.max_entries
            ),
        });
    }

    let mut raw_categories: BTreeMap<String, (String, Vec<u8>)> = BTreeMap::new();
    let mut service_best: BTreeMap<String, ParsedService> = BTreeMap::new();
    let mut raw_resources: Vec<ParsedResource> = Vec::new();
    let mut dark_resources: HashMap<String, Vec<u8>> = HashMap::new();
    let mut raw_groups: Vec<ParsedGroup> = Vec::new();
    let mut dark_groups: HashMap<String, Vec<u8>> = HashMap::new();

    let mut total_svg_bytes: u64 = 0;

    for idx in 0..archive.len() {
        let entry = archive.by_index(idx).map_err(|err| CatalogError::Archive {
            code: catalog_error_codes::ARCHIVE_INVALID,
            message: err.to_string(),
        })?;

        let raw_name = entry
            .name()
            .map_err(|err| CatalogError::Archive {
                code: catalog_error_codes::ARCHIVE_INVALID,
                message: err.to_string(),
            })?
            .into_owned();
        if entry.is_dir() {
            // Still validate directory path so malicious dirs cannot slip through.
            let trimmed = raw_name.trim_end_matches('/');
            if !trimmed.is_empty() {
                validate_archive_entry_path(trimmed)?;
            }
            continue;
        }

        // Reject Unix symlinks (via zip's symlink check or S_IFMT == 0o120000)
        if entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|mode| (mode & 0o170000) == 0o120000)
        {
            return Err(CatalogError::Archive {
                code: catalog_error_codes::PATH_TRAVERSAL,
                message: format!("symlink entry is forbidden in archive: '{raw_name}'"),
            });
        }

        let safe_path = validate_archive_entry_path(&raw_name)?;

        let parts: Vec<&str> = safe_path.split('/').collect();
        let Some(&file_name) = parts.last() else {
            continue;
        };

        if parts.first().is_some_and(|p| *p == "__MACOSX") || file_name.starts_with('.') {
            continue;
        }
        if !file_name.to_ascii_lowercase().ends_with(".svg") {
            continue;
        }

        if entry.size() > options.max_single_svg_bytes {
            return Err(CatalogError::Archive {
                code: catalog_error_codes::ZIP_BOMB_LIMIT,
                message: format!(
                    "SVG entry '{safe_path}' declares {} bytes (max {})",
                    entry.size(),
                    options.max_single_svg_bytes
                ),
            });
        }

        // Read bounded bytes regardless of header size to defeat spoofed zip headers.
        let mut buf = Vec::new();
        let mut limited = entry.take(options.max_single_svg_bytes.saturating_add(1));
        limited
            .read_to_end(&mut buf)
            .map_err(|err| CatalogError::Archive {
                code: catalog_error_codes::ARCHIVE_INVALID,
                message: format!("failed reading '{safe_path}': {err}"),
            })?;

        if buf.len() as u64 > options.max_single_svg_bytes {
            return Err(CatalogError::Archive {
                code: catalog_error_codes::ZIP_BOMB_LIMIT,
                message: format!(
                    "SVG entry '{safe_path}' exceeded max_single_svg_bytes {}",
                    options.max_single_svg_bytes
                ),
            });
        }

        total_svg_bytes = total_svg_bytes.saturating_add(buf.len() as u64);
        if total_svg_bytes > options.max_total_svg_bytes {
            return Err(CatalogError::Archive {
                code: catalog_error_codes::ZIP_BOMB_LIMIT,
                message: format!(
                    "archive SVG payload exceeded max_total_svg_bytes {}",
                    options.max_total_svg_bytes
                ),
            });
        }

        let stem = &file_name[..file_name.len().saturating_sub(4)];
        let root_dir = parts[0];

        if root_dir.starts_with("Category-Icons") {
            if let Some((raw_cat, size)) = parse_prefixed_sized(stem, "Arch-Category_") {
                if size == 64 {
                    let slug = slugify(raw_cat);
                    let name = category_display_name(&slug);
                    let cleaned = clean_category_svg(&buf);
                    if raw_categories.contains_key(&slug) {
                        return Err(CatalogError::DuplicateEntryId {
                            code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                            entry_id: format!("category:{slug}"),
                        });
                    }
                    raw_categories.insert(slug, (name, cleaned));
                }
            }
        } else if root_dir.starts_with("Architecture-Service-Icons") && parts.len() >= 2 {
            if let Some((raw_svc, size)) = parse_prefixed_sized(stem, "Arch_") {
                let raw_cat = parts[1].strip_prefix("Arch_").unwrap_or(parts[1]);
                let category = slugify(raw_cat);
                let slug = slugify(raw_svc);
                let key = format!("{category}/{slug}");
                let should_replace = match service_best.get(&key) {
                    None => true,
                    Some(prev) if size > prev.size => true,
                    Some(prev) if size == prev.size => {
                        return Err(CatalogError::DuplicateEntryId {
                            code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                            entry_id: format!("service:{category}:{slug}"),
                        });
                    }
                    Some(_) => false,
                };
                if should_replace {
                    service_best.insert(
                        key,
                        ParsedService {
                            slug,
                            name: display_name(raw_svc),
                            category,
                            size,
                            content: buf,
                        },
                    );
                }
            }
        } else if root_dir.starts_with("Resource-Icons") && parts.len() >= 2 {
            if let Some((raw_res, is_dark)) = parse_resource_stem(stem) {
                let slug = slugify(raw_res);
                if is_dark {
                    dark_resources.insert(slug, buf);
                } else {
                    let raw_cat = parts[1].strip_prefix("Res_").unwrap_or(parts[1]);
                    let raw_cat_slug = slugify(raw_cat);
                    let category = canonical_resource_category(&raw_cat_slug);
                    raw_resources.push(ParsedResource {
                        raw: raw_res.to_string(),
                        slug,
                        category,
                        content: buf,
                    });
                }
            }
        } else if root_dir.starts_with("Architecture-Group-Icons") {
            if let Some((raw_grp, is_dark)) = parse_group_stem(stem) {
                let slug = slugify(raw_grp);
                if is_dark {
                    dark_groups.insert(slug, buf);
                } else {
                    raw_groups.push(ParsedGroup {
                        slug,
                        name: display_name(raw_grp),
                        content: buf,
                    });
                }
            }
        }
    }

    build_catalog(
        raw_categories,
        service_best.into_values().collect(),
        raw_resources,
        dark_resources,
        raw_groups,
        dark_groups,
        provenance,
        archive_sha256,
    )
}

#[derive(Debug)]
struct ParsedService {
    slug: String,
    name: String,
    category: String,
    size: u32,
    content: Vec<u8>,
}

#[derive(Debug)]
struct ParsedResource {
    raw: String,
    slug: String,
    category: String,
    content: Vec<u8>,
}

#[derive(Debug)]
struct ParsedGroup {
    slug: String,
    name: String,
    content: Vec<u8>,
}

#[allow(clippy::too_many_arguments)]
fn build_catalog(
    raw_categories: BTreeMap<String, (String, Vec<u8>)>,
    mut services: Vec<ParsedService>,
    mut resources: Vec<ParsedResource>,
    dark_resources: HashMap<String, Vec<u8>>,
    mut groups: Vec<ParsedGroup>,
    dark_groups: HashMap<String, Vec<u8>>,
    provenance: ArchiveProvenance,
    archive_sha256: String,
) -> Result<SyncedCatalogOutput, CatalogError> {
    services.sort_by(|a, b| (&a.category, &a.slug).cmp(&(&b.category, &b.slug)));
    resources.sort_by(|a, b| (&a.category, &a.slug).cmp(&(&b.category, &b.slug)));
    groups.sort_by(|a, b| a.slug.cmp(&b.slug));

    let mut assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut icons: Vec<CatalogIconEntry> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();

    // Service slug -> canonical service entry_id lookup for resource resolution.
    let mut service_slug_to_id: BTreeMap<String, String> = BTreeMap::new();
    for svc in &services {
        let entry_id = format!("service:{}:{}", svc.category, svc.slug);
        service_slug_to_id.insert(svc.slug.clone(), entry_id);
    }
    for &(alias, target_slug) in service_aliases() {
        if let Some(target_id) = service_slug_to_id.get(target_slug).cloned() {
            service_slug_to_id
                .entry(alias.to_string())
                .or_insert(target_id);
        }
    }

    // 1. Categories
    for (slug, (name, content)) in &raw_categories {
        let id = format!("category:{slug}");
        if !seen_ids.insert(id.clone()) {
            return Err(CatalogError::DuplicateEntryId {
                code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                entry_id: id,
            });
        }
        let asset_path = format!("icons/categories/{slug}.svg");
        assets.insert(asset_path.clone(), content.clone());
        icons.push(CatalogIconEntry {
            id,
            kind: CatalogEntryKind::Category,
            name: name.clone(),
            full_name: None,
            slug: slug.clone(),
            category: Some(slug.clone()),
            service_entry_id: None,
            aka: None,
            asset: asset_path,
            asset_dark: None,
        });
    }

    // 2. Services
    for svc in &services {
        let id = format!("service:{}:{}", svc.category, svc.slug);
        if !seen_ids.insert(id.clone()) {
            return Err(CatalogError::DuplicateEntryId {
                code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                entry_id: id,
            });
        }
        let asset_path = format!("icons/services/{}/{}.svg", svc.category, svc.slug);
        assets.insert(asset_path.clone(), svc.content.clone());
        let aka = service_acronym(&svc.name).filter(|a| {
            !svc.name
                .to_ascii_lowercase()
                .contains(&a.to_ascii_lowercase())
        });

        icons.push(CatalogIconEntry {
            id,
            kind: CatalogEntryKind::Service,
            name: svc.name.clone(),
            full_name: None,
            slug: svc.slug.clone(),
            category: Some(svc.category.clone()),
            service_entry_id: None,
            aka,
            asset: asset_path,
            asset_dark: None,
        });
    }

    // 3. Resources (nullable service_entry_id — never drop unmapped resources!)
    for res in &resources {
        let id = format!("resource:{}:{}", res.category, res.slug);
        if !seen_ids.insert(id.clone()) {
            return Err(CatalogError::DuplicateEntryId {
                code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                entry_id: id,
            });
        }
        let (service_entry_id, short_name) =
            resolve_resource_service(&res.raw, &res.slug, &service_slug_to_id);
        let asset_path = format!("icons/resources/{}/{}.svg", res.category, res.slug);
        assets.insert(asset_path.clone(), res.content.clone());

        let asset_dark = if let Some(dark_bytes) = dark_resources.get(&res.slug) {
            let dark_path = format!("icons/resources/{}/{}_dark.svg", res.category, res.slug);
            assets.insert(dark_path.clone(), dark_bytes.clone());
            Some(dark_path)
        } else {
            None
        };

        icons.push(CatalogIconEntry {
            id,
            kind: CatalogEntryKind::Resource,
            name: short_name,
            full_name: Some(display_name(&res.raw)),
            slug: res.slug.clone(),
            category: Some(res.category.clone()),
            service_entry_id,
            aka: None,
            asset: asset_path,
            asset_dark,
        });
    }

    // 4. Groups
    for grp in &groups {
        let id = format!("group:{}", grp.slug);
        if !seen_ids.insert(id.clone()) {
            return Err(CatalogError::DuplicateEntryId {
                code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                entry_id: id,
            });
        }
        let asset_path = format!("icons/groups/{}.svg", grp.slug);
        assets.insert(asset_path.clone(), grp.content.clone());
        let asset_dark = if let Some(dark_bytes) = dark_groups.get(&grp.slug) {
            let dark_path = format!("icons/groups/{}_dark.svg", grp.slug);
            assets.insert(dark_path.clone(), dark_bytes.clone());
            Some(dark_path)
        } else {
            None
        };

        icons.push(CatalogIconEntry {
            id,
            kind: CatalogEntryKind::Group,
            name: grp.name.clone(),
            full_name: None,
            slug: grp.slug.clone(),
            category: None,
            service_entry_id: None,
            aka: None,
            asset: asset_path,
            asset_dark,
        });
    }

    let mut all_category_slugs: BTreeMap<String, String> = BTreeMap::new();
    for (slug, (name, _)) in &raw_categories {
        all_category_slugs.insert(slug.clone(), name.clone());
    }
    for svc in &services {
        all_category_slugs
            .entry(svc.category.clone())
            .or_insert_with(|| category_display_name(&svc.category));
    }
    for res in &resources {
        all_category_slugs
            .entry(res.category.clone())
            .or_insert_with(|| category_display_name(&res.category));
    }

    let mut categories: Vec<CatalogCategory> = all_category_slugs
        .into_iter()
        .map(|(slug, name)| CatalogCategory { slug, name })
        .collect();
    categories.sort_by(|a, b| a.name.cmp(&b.name));

    let release_date = provenance
        .archive_url
        .as_deref()
        .and_then(release_date_from_url);

    let mut catalog = GeneratedCatalog {
        schema_version: GENERATED_CATALOG_SCHEMA_VERSION,
        source: CatalogSource {
            page_url: provenance
                .page_url
                .unwrap_or_else(|| OFFICIAL_AWS_ICONS_PAGE_URL.to_string()),
            archive_url: provenance.archive_url,
            archive_sha256,
            release_date,
            retrieved_at: provenance.retrieved_at,
        },
        content_hash: String::new(),
        counts: CatalogCounts {
            categories: raw_categories.len(),
            services: services.len(),
            resources: resources.len(),
            groups: groups.len(),
        },
        categories,
        icons,
    };

    catalog.content_hash = compute_catalog_content_hash(&catalog, &assets)?;

    Ok(SyncedCatalogOutput { catalog, assets })
}

fn parse_prefixed_sized<'a>(stem: &'a str, prefix: &str) -> Option<(&'a str, u32)> {
    let rest = stem.strip_prefix(prefix)?;
    let (name_part, size_part) = rest.rsplit_once('_')?;
    let size: u32 = size_part.parse().ok()?;
    if name_part.is_empty() {
        return None;
    }
    Some((name_part, size))
}

fn parse_resource_stem(stem: &str) -> Option<(&str, bool)> {
    let rest = stem.strip_prefix("Res_")?;
    let (without_theme, is_dark) = if let Some(r) = strip_suffix_ci(rest, "_Dark") {
        (r, true)
    } else if let Some(r) = strip_suffix_ci(rest, "_Light") {
        (r, false)
    } else {
        (rest, false)
    };
    let (name_part, size_part) = without_theme.rsplit_once('_')?;
    let _size: u32 = size_part.parse().ok()?;
    if name_part.is_empty() {
        return None;
    }
    Some((name_part, is_dark))
}

fn parse_group_stem(stem: &str) -> Option<(&str, bool)> {
    let (without_theme, is_dark) = if let Some(r) = strip_suffix_ci(stem, "_Dark") {
        (r, true)
    } else {
        (stem, false)
    };
    let (name_part, size_part) = without_theme.rsplit_once('_')?;
    let _size: u32 = size_part.parse().ok()?;
    if name_part.is_empty() {
        return None;
    }
    Some((name_part, is_dark))
}

fn strip_suffix_ci<'a>(value: &'a str, suffix: &str) -> Option<&'a str> {
    if value.len() < suffix.len() {
        return None;
    }
    let split_at = value.len() - suffix.len();
    if value.is_char_boundary(split_at) && value[split_at..].eq_ignore_ascii_case(suffix) {
        Some(&value[..split_at])
    } else {
        None
    }
}

fn resolve_resource_service(
    raw: &str,
    slug: &str,
    service_slug_to_id: &BTreeMap<String, String>,
) -> (Option<String>, String) {
    let segments: Vec<&str> = raw.split('_').collect();
    if segments.len() >= 2 {
        for i in (1..segments.len()).rev() {
            let candidate = slugify(&segments[..i].join("-"));
            if let Some(target_id) = service_slug_to_id.get(&candidate) {
                let rest = segments[i..].join(" ");
                let short = if rest.is_empty() {
                    display_name(raw)
                } else {
                    display_name(&rest)
                };
                return (Some(target_id.clone()), short);
            }
        }
    }

    // Fallback: longest hyphen-prefix match
    let mut best: Option<(&str, &str)> = None;
    for (alias, target_id) in service_slug_to_id {
        let matches = slug == alias
            || slug
                .strip_prefix(alias.as_str())
                .is_some_and(|tail| tail.starts_with('-'));
        if matches && best.is_none_or(|(best_alias, _)| alias.len() > best_alias.len()) {
            best = Some((alias.as_str(), target_id.as_str()));
        }
    }

    (best.map(|(_, id)| id.to_string()), display_name(raw))
}

fn canonical_resource_category(raw_slug: &str) -> String {
    match raw_slug {
        "iot" => "internet-of-things".to_string(),
        "management-governance" => "management-tools".to_string(),
        other => other.to_string(),
    }
}

fn service_aliases() -> &'static [(&'static str, &'static str)] {
    &[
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
    ]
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
        other => display_name(other)
            .split_whitespace()
            .map(|word| {
                let mut chars = word.chars();
                match chars.next() {
                    Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}
