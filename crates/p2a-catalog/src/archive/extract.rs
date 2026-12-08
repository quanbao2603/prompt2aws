use crate::error::{catalog_error_codes, CatalogError};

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

#[cfg(feature = "archive")]
mod zip_extract {
    use std::collections::{BTreeMap, HashMap};
    use std::io::{Cursor, Read};

    use sha2::{Digest, Sha256};
    use zip::read::ZipFile;
    use zip::ZipArchive;

    use crate::acronym::{display_name, slugify};
    use crate::archive::builder::{build_catalog, category_display_name};
    use crate::archive::validate_archive_entry_path;
    use crate::archive::{ArchiveParseOptions, ArchiveProvenance, SyncedCatalogOutput};
    use crate::error::{catalog_error_codes, CatalogError};
    use crate::svg_clean::clean_category_svg;

    #[derive(Debug)]
    pub(crate) struct ParsedService {
        pub slug: String,
        pub name: String,
        pub category: String,
        pub size: u32,
        pub content: Vec<u8>,
    }

    #[derive(Debug)]
    pub(crate) struct ParsedResource {
        pub raw: String,
        pub slug: String,
        pub category: String,
        pub content: Vec<u8>,
    }

    #[derive(Debug)]
    pub(crate) struct ParsedGroup {
        pub slug: String,
        pub name: String,
        pub content: Vec<u8>,
    }

    #[derive(Debug, Default)]
    pub(crate) struct ParsedArchiveData {
        pub raw_categories: BTreeMap<String, (String, Vec<u8>)>,
        pub service_best: BTreeMap<String, ParsedService>,
        pub raw_resources: Vec<ParsedResource>,
        pub dark_resources: HashMap<String, Vec<u8>>,
        pub raw_groups: Vec<ParsedGroup>,
        pub dark_groups: HashMap<String, Vec<u8>>,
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

        let extracted = extract_archive_entries(&mut archive, options)?;
        build_catalog(extracted, provenance, archive_sha256)
    }

    fn extract_archive_entries(
        archive: &mut ZipArchive<Cursor<&[u8]>>,
        options: ArchiveParseOptions,
    ) -> Result<ParsedArchiveData, CatalogError> {
        let mut data = ParsedArchiveData::default();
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
                let trimmed = raw_name.trim_end_matches('/');
                if !trimmed.is_empty() {
                    validate_archive_entry_path(trimmed)?;
                }
                continue;
            }

            reject_symlink_entry(&entry, &raw_name)?;

            let safe_path = validate_archive_entry_path(&raw_name)?;
            let parts: Vec<&str> = safe_path.split('/').collect();
            let Some(&file_name) = parts.last() else {
                continue;
            };

            if parts.first().is_some_and(|p| *p == "__MACOSX")
                || file_name.starts_with('.')
                || !file_name.to_ascii_lowercase().ends_with(".svg")
            {
                continue;
            }

            let buf = read_bounded_svg(entry, &safe_path, options, &mut total_svg_bytes)?;
            let stem = &file_name[..file_name.len().saturating_sub(4)];
            classify_svg_entry(&parts, stem, buf, &mut data)?;
        }

        Ok(data)
    }

    fn reject_symlink_entry<R: Read>(
        entry: &ZipFile<'_, R>,
        raw_name: &str,
    ) -> Result<(), CatalogError> {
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
        Ok(())
    }

    fn read_bounded_svg<R: Read>(
        entry: ZipFile<'_, R>,
        safe_path: &str,
        options: ArchiveParseOptions,
        total_svg_bytes: &mut u64,
    ) -> Result<Vec<u8>, CatalogError> {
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

        *total_svg_bytes = total_svg_bytes.saturating_add(buf.len() as u64);
        if *total_svg_bytes > options.max_total_svg_bytes {
            return Err(CatalogError::Archive {
                code: catalog_error_codes::ZIP_BOMB_LIMIT,
                message: format!(
                    "archive SVG payload exceeded max_total_svg_bytes {}",
                    options.max_total_svg_bytes
                ),
            });
        }

        Ok(buf)
    }

    fn classify_svg_entry(
        parts: &[&str],
        stem: &str,
        buf: Vec<u8>,
        data: &mut ParsedArchiveData,
    ) -> Result<(), CatalogError> {
        let root_dir = parts[0];

        if root_dir.starts_with("Category-Icons") {
            if let Some((raw_cat, size)) = parse_prefixed_sized(stem, "Arch-Category_") {
                if size == 64 {
                    let slug = slugify(raw_cat);
                    let name = category_display_name(&slug);
                    let cleaned = clean_category_svg(&buf);
                    if data.raw_categories.contains_key(&slug) {
                        return Err(CatalogError::DuplicateEntryId {
                            code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                            entry_id: format!("category:{slug}"),
                        });
                    }
                    data.raw_categories.insert(slug, (name, cleaned));
                }
            }
        } else if root_dir.starts_with("Architecture-Service-Icons") && parts.len() >= 2 {
            if let Some((raw_svc, size)) = parse_prefixed_sized(stem, "Arch_") {
                let raw_cat = parts[1].strip_prefix("Arch_").unwrap_or(parts[1]);
                let category = slugify(raw_cat);
                let slug = slugify(raw_svc);
                let key = format!("{category}/{slug}");
                let should_replace = match data.service_best.get(&key) {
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
                    data.service_best.insert(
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
                    data.dark_resources.insert(slug, buf);
                } else {
                    let raw_cat = parts[1].strip_prefix("Res_").unwrap_or(parts[1]);
                    let raw_cat_slug = slugify(raw_cat);
                    let category = canonical_resource_category(&raw_cat_slug);
                    data.raw_resources.push(ParsedResource {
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
                    data.dark_groups.insert(slug, buf);
                } else {
                    data.raw_groups.push(ParsedGroup {
                        slug,
                        name: display_name(raw_grp),
                        content: buf,
                    });
                }
            }
        }

        Ok(())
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

    fn canonical_resource_category(raw_slug: &str) -> String {
        match raw_slug {
            "iot" => "internet-of-things".to_string(),
            "management-governance" => "management-tools".to_string(),
            other => other.to_string(),
        }
    }
}

#[cfg(feature = "archive")]
pub use zip_extract::parse_aws_icon_zip;
#[cfg(feature = "archive")]
pub(crate) use zip_extract::{ParsedArchiveData, ParsedGroup, ParsedResource, ParsedService};
