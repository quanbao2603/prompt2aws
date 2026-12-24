//! Bounded CSV-first price acquisition; JSON remains a narrow compatibility fallback.
use super::csv_parser::{
    csv_offer_candidates, find_header, parse_preamble_meta, parse_scored_rate_row, read_records,
    CsvScore,
};
use crate::shared::ureq_transport::{fetch_https_bounded_with_policy, stream_with_policy_bounded};
use p2a_ports::{BulkSkuRate, PortError, PortErrorCategory};
use p2a_security::OutboundNetPolicy;

pub const MAX_BULK_CSV_STREAM_BYTES: u64 = 1024 * 1024 * 1024;
#[derive(Debug)]
pub struct CsvRateResult {
    pub rate: Option<BulkSkuRate>,
    pub source: Option<String>,
    pub error: Option<PortError>,
    pub publication_date: Option<String>,
    pub offer_version: Option<String>,
}

pub fn fetch_csv_rate(
    policy: &OutboundNetPolicy,
    base: &str,
    service: &str,
    region: &str,
    cancel: &dyn p2a_ports::CancellationCheck,
) -> CsvRateResult {
    let urls = csv_offer_candidates(base, service, region);
    for (idx, url) in urls.iter().enumerate() {
        let mut columns = None;
        let mut publication_date = None;
        let mut offer_version = None;
        let mut best: Option<(CsvScore, BulkSkuRate)> = None;
        let result = stream_with_policy_bounded(
            policy,
            url,
            MAX_BULK_CSV_STREAM_BYTES,
            cancel,
            |_, content_type, reader| {
                if content_type
                    .to_ascii_lowercase()
                    .contains("application/json")
                {
                    return Err(PortError::invalid_input(
                        "endpoint returned JSON instead of CSV",
                    ));
                }
                read_records(
                    std::io::BufReader::with_capacity(64 * 1024, reader),
                    |record| {
                        if let Some((key, value)) = parse_preamble_meta(&record) {
                            match key {
                                "publication_date" => publication_date = Some(value),
                                "version" => offer_version = Some(value),
                                _ => {}
                            }
                            return Ok(());
                        }
                        if columns.is_none() {
                            columns = find_header(&record);
                            return Ok(());
                        }
                        if cancel.is_cancelled() {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::Interrupted,
                                "cancelled",
                            ));
                        }
                        if let Some(candidate) = columns
                            .as_ref()
                            .and_then(|col| parse_scored_rate_row(service, col, &record.0))
                        {
                            if best.as_ref().is_none_or(|old| candidate.0 > old.0) {
                                best = Some(candidate);
                            }
                        }
                        Ok(())
                    },
                )
                .map_err(|e| {
                    if e.kind() == std::io::ErrorKind::Interrupted {
                        PortError::cancelled()
                    } else {
                        PortError::invalid_input(format!("malformed CSV: {e}"))
                    }
                })?;
                if columns.is_none() {
                    return Err(PortError::invalid_input("CSV has no AWS offer header"));
                }
                Ok(())
            },
            |p, u| {
                p.validate_url_with_dns(u)
                    .map_err(|e| PortError::policy_denied(e.to_string()))
            },
        );
        match result {
            Ok(()) if best.is_some() => {
                return CsvRateResult {
                    rate: best.map(|(_, r)| r),
                    source: Some(url.clone()),
                    error: None,
                    publication_date,
                    offer_version,
                }
            }
            Ok(()) => {}
            Err(e)
                if idx + 1 < urls.len()
                    && (e.status_code == Some(404)
                        || e.category == PortErrorCategory::InvalidInput) =>
            {
                continue
            }
            Err(e) => {
                return CsvRateResult {
                    rate: None,
                    source: None,
                    error: Some(e),
                    publication_date: None,
                    offer_version: None,
                }
            }
        }
        if idx + 1 == urls.len() {
            return CsvRateResult {
                rate: None,
                source: None,
                error: Some(PortError::invalid_input("no matching OnDemand SKU in CSV")),
                publication_date: None,
                offer_version: None,
            };
        }
    }
    CsvRateResult {
        rate: None,
        source: None,
        error: Some(PortError::invalid_input("no usable AWS CSV index")),
        publication_date: None,
        offer_version: None,
    }
}

pub fn is_fallback_error(error: &PortError) -> bool {
    error.status_code == Some(404) || error.category == PortErrorCategory::InvalidInput
}
pub fn request_json_fallback(
    policy: &OutboundNetPolicy,
    url: &str,
    cap: u64,
    cancel: &dyn p2a_ports::CancellationCheck,
) -> Result<Vec<u8>, PortError> {
    fetch_https_bounded_with_policy(url, cap, Some(policy), cancel)
}
