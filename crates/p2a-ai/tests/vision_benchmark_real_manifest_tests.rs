//! Offline integrity tests for the 20-image real Vision benchmark manifest and 18 ground truths.
//!
//! Strictly avoids reading `fixtures/vision-benchmark/images/` (gitignored binary images)
//! so CI passes cleanly in clean checkouts.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use p2a_ai::{BenchmarkTier, VisionBenchmarkCase, VisionBenchmarkManifest};
use p2a_schema::model::NodeKind;

fn real_fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("vision-benchmark")
        .join("real")
}

#[test]
fn real_manifest_has_expected_20_cases_and_tier_partition() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = real_fixtures_dir();
    let raw = fs::read_to_string(dir.join("manifest.json"))?;
    let manifest: VisionBenchmarkManifest = serde_json::from_str(&raw)?;

    assert_eq!(manifest.schema_version, 1);
    assert_eq!(manifest.suite_id, "vision-benchmark-real-v1");
    assert_eq!(manifest.cases.len(), 20);

    let tier_a: Vec<_> = manifest
        .cases
        .iter()
        .filter(|c| c.tier == BenchmarkTier::TierA)
        .collect();
    let tier_b: Vec<_> = manifest
        .cases
        .iter()
        .filter(|c| c.tier == BenchmarkTier::TierB)
        .collect();
    let tier_c: Vec<_> = manifest
        .cases
        .iter()
        .filter(|c| c.tier == BenchmarkTier::TierC)
        .collect();

    assert_eq!(tier_a.len(), 15, "Tier A must contain 15 cases");
    assert_eq!(tier_b.len(), 3, "Tier B must contain 3 cases");
    assert_eq!(tier_c.len(), 2, "Tier C must contain 2 cases");

    let preflight: Vec<_> = manifest.cases.iter().filter(|c| c.is_preflight).collect();
    assert_eq!(preflight.len(), 1, "exactly 1 preflight case expected");
    assert_eq!(preflight[0].image_file, "15.png");
    assert_eq!(preflight[0].tier, BenchmarkTier::TierA);

    let mut seen_case_ids = BTreeSet::new();
    let mut seen_images = BTreeSet::new();
    let mut seen_expected = BTreeSet::new();

    for entry in &manifest.cases {
        assert!(!entry.case_id.trim().is_empty());
        assert!(!entry.image_file.trim().is_empty());
        assert!(!entry.title.trim().is_empty());
        assert!(
            seen_case_ids.insert(entry.case_id.as_str()),
            "duplicate case_id '{}'",
            entry.case_id
        );
        assert!(
            seen_images.insert(entry.image_file.as_str()),
            "duplicate image_file '{}'",
            entry.image_file
        );

        match entry.tier {
            BenchmarkTier::TierA | BenchmarkTier::TierB => {
                let expected_file = entry.expected_file.as_deref().ok_or_else(|| {
                    format!(
                        "Tier {:?} entry '{}' must specify expected_file",
                        entry.tier, entry.case_id
                    )
                })?;
                assert!(
                    seen_expected.insert(expected_file),
                    "duplicate expected_file '{}'",
                    expected_file
                );
            }
            BenchmarkTier::TierC => {
                assert!(
                    entry.expected_file.is_none(),
                    "Tier C entry '{}' must have expected_file: null",
                    entry.case_id
                );
            }
        }
    }

    assert_eq!(seen_expected.len(), 18);
    Ok(())
}

#[test]
fn all_18_real_expected_ground_truths_are_valid_and_referentially_intact(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = real_fixtures_dir();
    let raw_manifest = fs::read_to_string(dir.join("manifest.json"))?;
    let manifest: VisionBenchmarkManifest = serde_json::from_str(&raw_manifest)?;

    let mut verified_count = 0usize;
    for entry in &manifest.cases {
        let Some(expected_file) = entry.expected_file.as_deref() else {
            continue;
        };

        let expected_path = dir.join(expected_file);
        assert!(
            expected_path.exists(),
            "missing expected file {}",
            expected_path.display()
        );
        let raw_case = fs::read_to_string(&expected_path)?;
        let case: VisionBenchmarkCase = serde_json::from_str(&raw_case)?;

        assert_eq!(
            case.id, entry.case_id,
            "case.id mismatch in {expected_file}"
        );
        assert_eq!(
            case.ground_truth.case_id, entry.case_id,
            "ground_truth.case_id mismatch in {expected_file}"
        );
        assert!(
            !case.description.trim().is_empty(),
            "empty description in {expected_file}"
        );

        let mut container_ids = BTreeSet::new();
        for c in &case.ground_truth.containers {
            let cid = c.id.as_deref().unwrap_or("").trim();
            assert!(!cid.is_empty(), "container missing id in {expected_file}");
            assert!(
                container_ids.insert(cid.to_string()),
                "duplicate container id '{cid}' in {expected_file}"
            );
            assert!(
                !c.label.trim().is_empty(),
                "container '{cid}' empty label in {expected_file}"
            );
        }
        for c in &case.ground_truth.containers {
            if let Some(parent) = c.parent.as_deref() {
                assert!(
                    container_ids.contains(parent),
                    "container '{:?}' references missing parent '{parent}' in {expected_file}",
                    c.id
                );
            }
        }

        let mut node_ids = BTreeSet::new();
        for n in &case.ground_truth.nodes {
            let nid = n.id.as_deref().unwrap_or("").trim();
            assert!(!nid.is_empty(), "node missing id in {expected_file}");
            assert!(
                node_ids.insert(nid.to_string()),
                "duplicate node id '{nid}' in {expected_file}"
            );
            assert!(
                !n.label.trim().is_empty(),
                "node '{nid}' empty label in {expected_file}"
            );
            let is_non_aws = matches!(
                n.kind.as_ref(),
                Some(NodeKind::ExternalSystem | NodeKind::Actor)
            );
            if !is_non_aws {
                assert!(
                    !n.slug.trim().is_empty(),
                    "AWS node '{nid}' must have non-empty slug in {expected_file}"
                );
            }
        }

        for (idx, e) in case.ground_truth.edges.iter().enumerate() {
            let src = e.source_id.as_deref().unwrap_or("").trim();
            let dst = e.target_id.as_deref().unwrap_or("").trim();
            assert!(
                !src.is_empty() && node_ids.contains(src),
                "edge[{idx}] in {expected_file} has invalid source_id '{src}'"
            );
            assert!(
                !dst.is_empty() && node_ids.contains(dst),
                "edge[{idx}] in {expected_file} has invalid target_id '{dst}'"
            );
            assert!(
                !e.source_label_or_slug.trim().is_empty(),
                "edge[{idx}] in {expected_file} has empty source_label_or_slug"
            );
            assert!(
                !e.target_label_or_slug.trim().is_empty(),
                "edge[{idx}] in {expected_file} has empty target_label_or_slug"
            );
        }

        verified_count += 1;
    }

    assert_eq!(verified_count, 18);
    Ok(())
}
