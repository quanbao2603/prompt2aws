//! Atomic/verified persistence helpers for the bulk pricing snapshot.
use p2a_ports::{port_error_codes, BulkPricingSnapshotData, PortError, PortErrorCategory};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
use crate::cloud::pricing_sync::adapter::compute_bulk_snapshot_hash;
fn invalid(msg: impl Into<String>) -> PortError {
    PortError::new(
        port_error_codes::INVALID_RESPONSE,
        PortErrorCategory::InvalidResponse,
        msg,
        false,
    )
}

pub fn load_verified(path: &Path) -> Result<Option<BulkPricingSnapshotData>, PortError> {
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(path).map_err(|e| {
        PortError::new(
            port_error_codes::INTERNAL,
            PortErrorCategory::Internal,
            format!("failed reading cached pricing snapshot: {e}"),
            false,
        )
    })?;
    let parsed: BulkPricingSnapshotData = serde_json::from_str(&raw)
        .map_err(|e| invalid(format!("cached pricing snapshot JSON invalid: {e}")))?;
    let expected = compute_bulk_snapshot_hash(
        &parsed.publication_date,
        &parsed.offer_version,
        &parsed.region_rates,
    );
    if parsed.content_hash != expected {
        return Err(invalid(format!(
            "cached pricing snapshot content_hash mismatch (stored '{}', computed '{expected}')",
            parsed.content_hash
        )));
    }
    Ok(Some(parsed))
}

pub fn write_atomic(path: &Path, snapshot: &BulkPricingSnapshotData) -> Result<bool, PortError> {
    if let Some(existing) = load_verified(path).ok().flatten() {
        if existing.content_hash == snapshot.content_hash {
            return Ok(true);
        }
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| {
        invalid(format!(
            "failed creating pricing snapshot directory '{}': {e}",
            parent.display()
        ))
    })?;
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(
        ".aws-pricing-stage-{}-{seq}.json",
        std::process::id()
    ));
    let json = serde_json::to_string_pretty(snapshot)
        .map_err(|e| invalid(format!("failed serializing pricing snapshot: {e}")))?;
    fs::write(&tmp, &json).map_err(|e| invalid(format!("failed writing staged snapshot: {e}")))?;
    let verify = fs::read_to_string(&tmp).and_then(|raw| {
        serde_json::from_str::<BulkPricingSnapshotData>(&raw)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    });
    match verify {
        Ok(staged)
            if staged.content_hash
                == compute_bulk_snapshot_hash(
                    &staged.publication_date,
                    &staged.offer_version,
                    &staged.region_rates,
                ) => {}
        Ok(_) => {
            let _ = fs::remove_file(&tmp);
            return Err(invalid("staged pricing snapshot hash mismatch"));
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(invalid(format!("staged pricing snapshot invalid: {e}")));
        }
    }
    if path.exists() {
        let backup = parent.join(format!(
            ".aws-pricing-backup-{}-{seq}.json",
            std::process::id()
        ));
        fs::rename(path, &backup).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            invalid(format!(
                "failed staging existing snapshot for replacement: {e}"
            ))
        })?;
        if let Err(e) = fs::rename(&tmp, path) {
            let restore = fs::rename(&backup, path);
            let _ = fs::remove_file(&tmp);
            return Err(invalid(match restore { Ok(()) => format!("snapshot promotion failed; previous snapshot restored: {e}"), Err(r) => format!("snapshot promotion failed ({e}); restoration failed ({r}); backup retained at {}", backup.display()) }));
        }
        let _ = fs::remove_file(backup);
    } else {
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            invalid(format!("failed promoting snapshot: {e}"))
        })?;
    }
    Ok(false)
}
