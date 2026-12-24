//! Canonical AWS Price List CSV header mapping, preamble delegation, and URL candidate ordering.

pub use super::rfc4180_reader::{parse_preamble_meta, read_records, CsvRecord};
pub use super::sku_scoring::{parse_scored_rate_row, CsvScore};

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Clone, Debug)]
pub struct CsvColMap {
    pub(super) sku: usize,
    pub(super) term: usize,
    pub(super) currency: Option<usize>,
    pub(super) unit: usize,
    pub(super) price: usize,
    pub(super) description: Option<usize>,
    pub(super) family: Option<usize>,
    pub(super) os: Option<usize>,
    pub(super) tenancy: Option<usize>,
    pub(super) pre_sw: Option<usize>,
    pub(super) capacity: Option<usize>,
    pub(super) deployment: Option<usize>,
    pub(super) storage: Option<usize>,
    pub(super) usage: Option<usize>,
    pub(super) engine: Option<usize>,
    pub(super) instance: Option<usize>,
    pub(super) starting_range: Option<usize>,
}

pub(super) fn val(v: &[String], i: Option<usize>) -> &str {
    i.and_then(|n| v.get(n)).map(String::as_str).unwrap_or("")
}

fn idx(headers: &[String], aliases: &[&str]) -> Option<usize> {
    let aliases: Vec<String> = aliases.iter().map(|v| norm(v)).collect();
    headers.iter().position(|h| aliases.contains(&norm(h)))
}

pub fn find_header(record: &CsvRecord) -> Option<CsvColMap> {
    let h = &record.0;
    let sku = idx(h, &["SKU"])?;
    let term = idx(h, &["TermType"])?;
    let unit = idx(h, &["Unit"])?;
    let price = idx(h, &["PricePerUnit", "pricePerUnit/USD", "pricePerUnit.USD"])?;
    Some(CsvColMap {
        sku,
        term,
        currency: idx(h, &["Currency"]),
        unit,
        price,
        description: idx(h, &["PriceDescription", "Description"]),
        family: idx(h, &["Product Family", "productFamily"]),
        os: idx(h, &["Operating System", "operatingSystem"]),
        tenancy: idx(h, &["Tenancy", "tenancy"]),
        pre_sw: idx(h, &["Pre Installed S/W", "preInstalledSw"]),
        capacity: idx(h, &["CapacityStatus", "capacitystatus"]),
        deployment: idx(h, &["Deployment Option", "deploymentOption"]),
        storage: idx(h, &["Storage Class", "storageClass"]),
        usage: idx(h, &["UsageType", "usagetype"]),
        engine: idx(h, &["Database Engine", "databaseEngine"]),
        instance: idx(h, &["Instance Type", "instanceType"]),
        starting_range: idx(h, &["StartingRange", "beginRange"]),
    })
}

pub fn csv_offer_candidates(base: &str, service: &str, region: &str) -> [String; 2] {
    let regional = format!("{base}/offers/v1.0/aws/{service}/current/{region}/index.csv");
    let global = format!("{base}/offers/v1.0/aws/{service}/current/index.csv");
    if service.eq_ignore_ascii_case("AmazonCloudFront") {
        [global, regional]
    } else {
        [regional, global]
    }
}

#[cfg(test)]
#[path = "csv_parser_tests.rs"]
mod tests;
