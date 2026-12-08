use std::collections::BTreeMap;

use p2a_schema::catalog::{CatalogCategory, CatalogCounts, CatalogIconEntry, GeneratedCatalog};
use sha2::{Digest, Sha256};

use crate::error::{catalog_error_codes, CatalogError};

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

#[cfg(feature = "archive")]
mod archive_builder {
    use std::collections::{BTreeMap, HashMap, HashSet};

    use p2a_schema::catalog::{
        CatalogCategory, CatalogCounts, CatalogIconEntry, CatalogSource, GeneratedCatalog,
    };
    use p2a_schema::CatalogEntryKind;

    use super::compute_catalog_content_hash;
    use crate::acronym::{display_name, service_acronym, slugify};
    use crate::archive::discovery::release_date_from_url;
    use crate::archive::extract::{ParsedArchiveData, ParsedGroup, ParsedResource, ParsedService};
    use crate::archive::{
        ArchiveProvenance, SyncedCatalogOutput, GENERATED_CATALOG_SCHEMA_VERSION,
        OFFICIAL_AWS_ICONS_PAGE_URL,
    };
    use crate::error::{catalog_error_codes, CatalogError};

    #[derive(Default)]
    struct CatalogBuildSink {
        assets: BTreeMap<String, Vec<u8>>,
        icons: Vec<CatalogIconEntry>,
        seen_ids: HashSet<String>,
    }

    impl CatalogBuildSink {
        fn register_id(&mut self, id: &str) -> Result<(), CatalogError> {
            if !self.seen_ids.insert(id.to_string()) {
                return Err(CatalogError::DuplicateEntryId {
                    code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                    entry_id: id.to_string(),
                });
            }
            Ok(())
        }
    }

    pub(crate) fn build_catalog(
        data: ParsedArchiveData,
        provenance: ArchiveProvenance,
        archive_sha256: String,
    ) -> Result<SyncedCatalogOutput, CatalogError> {
        let mut services: Vec<ParsedService> = data.service_best.into_values().collect();
        let mut resources = data.raw_resources;
        let mut groups = data.raw_groups;

        services.sort_by(|a, b| (&a.category, &a.slug).cmp(&(&b.category, &b.slug)));
        resources.sort_by(|a, b| (&a.category, &a.slug).cmp(&(&b.category, &b.slug)));
        groups.sort_by(|a, b| a.slug.cmp(&b.slug));

        let service_slug_to_id = build_service_slug_index(&services);
        let mut sink = CatalogBuildSink::default();

        append_categories(&data.raw_categories, &mut sink)?;
        append_services(&services, &mut sink)?;
        append_resources(
            &resources,
            &data.dark_resources,
            &service_slug_to_id,
            &mut sink,
        )?;
        append_groups(&groups, &data.dark_groups, &mut sink)?;

        let categories = collect_sorted_categories(&data.raw_categories, &services, &resources);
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
                categories: data.raw_categories.len(),
                services: services.len(),
                resources: resources.len(),
                groups: groups.len(),
            },
            categories,
            icons: sink.icons,
        };

        catalog.content_hash = compute_catalog_content_hash(&catalog, &sink.assets)?;

        Ok(SyncedCatalogOutput {
            catalog,
            assets: sink.assets,
        })
    }

    fn build_service_slug_index(services: &[ParsedService]) -> BTreeMap<String, String> {
        let mut index: BTreeMap<String, String> = BTreeMap::new();
        for svc in services {
            let entry_id = format!("service:{}:{}", svc.category, svc.slug);
            index.insert(svc.slug.clone(), entry_id);
        }
        for &(alias, target_slug) in service_aliases() {
            if let Some(target_id) = index.get(target_slug).cloned() {
                index.entry(alias.to_string()).or_insert(target_id);
            }
        }
        index
    }

    fn append_categories(
        raw_categories: &BTreeMap<String, (String, Vec<u8>)>,
        sink: &mut CatalogBuildSink,
    ) -> Result<(), CatalogError> {
        for (slug, (name, content)) in raw_categories {
            let id = format!("category:{slug}");
            sink.register_id(&id)?;
            let asset_path = format!("icons/categories/{slug}.svg");
            sink.assets.insert(asset_path.clone(), content.clone());
            sink.icons.push(CatalogIconEntry {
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
        Ok(())
    }

    fn append_services(
        services: &[ParsedService],
        sink: &mut CatalogBuildSink,
    ) -> Result<(), CatalogError> {
        for svc in services {
            let id = format!("service:{}:{}", svc.category, svc.slug);
            sink.register_id(&id)?;
            let asset_path = format!("icons/services/{}/{}.svg", svc.category, svc.slug);
            sink.assets.insert(asset_path.clone(), svc.content.clone());
            let aka = service_acronym(&svc.name).filter(|a| {
                !svc.name
                    .to_ascii_lowercase()
                    .contains(&a.to_ascii_lowercase())
            });

            sink.icons.push(CatalogIconEntry {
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
        Ok(())
    }

    fn append_resources(
        resources: &[ParsedResource],
        dark_resources: &HashMap<String, Vec<u8>>,
        service_slug_to_id: &BTreeMap<String, String>,
        sink: &mut CatalogBuildSink,
    ) -> Result<(), CatalogError> {
        // Nullable service_entry_id — never drop unmapped resources.
        for res in resources {
            let id = format!("resource:{}:{}", res.category, res.slug);
            sink.register_id(&id)?;
            let (service_entry_id, short_name) =
                resolve_resource_service(&res.raw, &res.slug, service_slug_to_id);
            let asset_path = format!("icons/resources/{}/{}.svg", res.category, res.slug);
            sink.assets.insert(asset_path.clone(), res.content.clone());

            let asset_dark = if let Some(dark_bytes) = dark_resources.get(&res.slug) {
                let dark_path = format!("icons/resources/{}/{}_dark.svg", res.category, res.slug);
                sink.assets.insert(dark_path.clone(), dark_bytes.clone());
                Some(dark_path)
            } else {
                None
            };

            sink.icons.push(CatalogIconEntry {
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
        Ok(())
    }

    fn append_groups(
        groups: &[ParsedGroup],
        dark_groups: &HashMap<String, Vec<u8>>,
        sink: &mut CatalogBuildSink,
    ) -> Result<(), CatalogError> {
        for grp in groups {
            let id = format!("group:{}", grp.slug);
            sink.register_id(&id)?;
            let asset_path = format!("icons/groups/{}.svg", grp.slug);
            sink.assets.insert(asset_path.clone(), grp.content.clone());
            let asset_dark = if let Some(dark_bytes) = dark_groups.get(&grp.slug) {
                let dark_path = format!("icons/groups/{}_dark.svg", grp.slug);
                sink.assets.insert(dark_path.clone(), dark_bytes.clone());
                Some(dark_path)
            } else {
                None
            };

            sink.icons.push(CatalogIconEntry {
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
        Ok(())
    }

    fn collect_sorted_categories(
        raw_categories: &BTreeMap<String, (String, Vec<u8>)>,
        services: &[ParsedService],
        resources: &[ParsedResource],
    ) -> Vec<CatalogCategory> {
        let mut all_category_slugs: BTreeMap<String, String> = BTreeMap::new();
        for (slug, (name, _)) in raw_categories {
            all_category_slugs.insert(slug.clone(), name.clone());
        }
        for svc in services {
            all_category_slugs
                .entry(svc.category.clone())
                .or_insert_with(|| category_display_name(&svc.category));
        }
        for res in resources {
            all_category_slugs
                .entry(res.category.clone())
                .or_insert_with(|| category_display_name(&res.category));
        }

        let mut categories: Vec<CatalogCategory> = all_category_slugs
            .into_iter()
            .map(|(slug, name)| CatalogCategory { slug, name })
            .collect();
        categories.sort_by(|a, b| a.name.cmp(&b.name));
        categories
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

    pub(crate) fn category_display_name(slug: &str) -> String {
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
}

#[cfg(feature = "archive")]
pub(crate) use archive_builder::{build_catalog, category_display_name};
