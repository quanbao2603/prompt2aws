//! Bounded RFC4180 reader and canonical AWS SKU selection for public Price List CSV.
use p2a_ports::{BulkSkuRate, PriceUnit};
use std::io::{self, BufRead};

const MAX_CSV_RECORD_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvRecord(pub Vec<String>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Start,
    Unquoted,
    Quoted,
    AfterQuote,
}

fn csv_error(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Delivers one logical record at a time; at most 1 MiB of record data is retained.
pub fn read_records<R: BufRead>(
    mut reader: R,
    mut row: impl FnMut(CsvRecord) -> io::Result<()>,
) -> io::Result<()> {
    let mut fields = Vec::new();
    let mut field = Vec::new();
    let mut state = State::Start;
    let mut pending_cr = false;
    let mut record_bytes = 0usize;
    loop {
        let (consumed, done) = {
            let buf = reader.fill_buf()?;
            if buf.is_empty() {
                (0, true)
            } else {
                let mut consumed = 0;
                let mut ended = false;
                while consumed < buf.len() {
                    let b = buf[consumed];
                    consumed += 1;
                    if pending_cr {
                        pending_cr = false;
                        if b == b'\n' {
                            continue;
                        }
                    }
                    record_bytes = record_bytes.saturating_add(1);
                    if record_bytes > MAX_CSV_RECORD_BYTES {
                        return Err(csv_error("CSV record exceeds 1 MiB"));
                    }
                    match state {
                        State::Start => match b {
                            b'"' => state = State::Quoted,
                            b',' => fields.push(String::new()),
                            b'\r' | b'\n' => {
                                if b == b'\r' {
                                    pending_cr = true;
                                }
                                if !fields.is_empty() {
                                    fields.push(String::new());
                                    row(CsvRecord(std::mem::take(&mut fields)))?;
                                }
                                record_bytes = 0;
                                ended = true;
                            }
                            other => {
                                field.push(other);
                                state = State::Unquoted;
                            }
                        },
                        State::Unquoted => match b {
                            b'"' => return Err(csv_error("quote inside unquoted field")),
                            b',' => {
                                fields.push(String::from_utf8_lossy(&field).into_owned());
                                field.clear();
                                state = State::Start;
                            }
                            b'\r' | b'\n' => {
                                fields.push(String::from_utf8_lossy(&field).into_owned());
                                field.clear();
                                if b == b'\r' {
                                    pending_cr = true;
                                }
                                row(CsvRecord(std::mem::take(&mut fields)))?;
                                state = State::Start;
                                record_bytes = 0;
                                ended = true;
                            }
                            other => field.push(other),
                        },
                        State::Quoted => {
                            if b == b'"' {
                                state = State::AfterQuote;
                            } else {
                                field.push(b);
                            }
                        }
                        State::AfterQuote => match b {
                            b'"' => {
                                field.push(b'"');
                                state = State::Quoted;
                            }
                            b',' => {
                                fields.push(String::from_utf8_lossy(&field).into_owned());
                                field.clear();
                                state = State::Start;
                            }
                            b'\r' | b'\n' => {
                                fields.push(String::from_utf8_lossy(&field).into_owned());
                                field.clear();
                                if b == b'\r' {
                                    pending_cr = true;
                                }
                                row(CsvRecord(std::mem::take(&mut fields)))?;
                                state = State::Start;
                                record_bytes = 0;
                                ended = true;
                            }
                            _ => return Err(csv_error("unexpected data after closing quote")),
                        },
                    }
                    if ended {
                        break;
                    }
                }
                (consumed, false)
            }
        };
        reader.consume(consumed);
        if done {
            break;
        }
    }
    if state == State::Quoted {
        return Err(csv_error("unterminated quoted field"));
    }
    if !field.is_empty()
        || !fields.is_empty()
        || state == State::AfterQuote
        || state == State::Unquoted
    {
        fields.push(String::from_utf8_lossy(&field).into_owned());
        row(CsvRecord(fields))?;
    }
    Ok(())
}

/// Extract metadata rows emitted before AWS's CSV header row.
pub fn parse_preamble_meta(record: &CsvRecord) -> Option<(&str, String)> {
    if record.0.len() >= 2 {
        let key = record.0[0].trim();
        if key.eq_ignore_ascii_case("PublicationDate") {
            return Some(("publication_date", record.0[1].trim().to_string()));
        }
        if key.eq_ignore_ascii_case("Version") {
            return Some(("version", record.0[1].trim().to_string()));
        }
    }
    let one = record.0.first()?.trim();
    let (key, value) = one.split_once(':')?;
    if key.trim().eq_ignore_ascii_case("Publication Date")
        || key.trim().eq_ignore_ascii_case("PublicationDate")
    {
        return Some(("publication_date", value.trim().to_string()));
    }
    if key.trim().eq_ignore_ascii_case("Version") {
        return Some(("version", value.trim().to_string()));
    }
    None
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Clone, Debug)]
pub struct CsvColMap {
    sku: usize,
    term: usize,
    currency: Option<usize>,
    unit: usize,
    price: usize,
    description: Option<usize>,
    family: Option<usize>,
    os: Option<usize>,
    tenancy: Option<usize>,
    pre_sw: Option<usize>,
    capacity: Option<usize>,
    deployment: Option<usize>,
    storage: Option<usize>,
    usage: Option<usize>,
    engine: Option<usize>,
    instance: Option<usize>,
    starting_range: Option<usize>,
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

pub type CsvScore = (u8, u8, u8, u8, u8);

fn val(v: &[String], i: Option<usize>) -> &str {
    i.and_then(|n| v.get(n)).map(String::as_str).unwrap_or("")
}

fn is_first_tier_range(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty() || trimmed == "0" || trimmed.parse::<f64>().is_ok_and(|value| value == 0.0)
}

fn service_family_rank(
    service: &str,
    family: &str,
    storage: &str,
    usage: &str,
    description: &str,
    unit: PriceUnit,
    first_tier: bool,
) -> u8 {
    let service = service.trim().to_ascii_lowercase();
    let family = family.trim().to_ascii_lowercase();
    let storage = storage.trim().to_ascii_lowercase();
    let description = description.to_ascii_lowercase();
    match service.as_str() {
        "amazonec2" => {
            if family.contains("data transfer") || family.contains("storage") {
                0
            } else {
                u8::from(family == "compute instance") * 4
                    + u8::from(unit == PriceUnit::PerHour) * 2
                    + u8::from(usage.contains("boxusage") && !usage.contains("host")) * 2
            }
        }
        "amazons3" => {
            if family.contains("data transfer")
                || family.contains("fee")
                || family.contains("request")
            {
                0
            } else {
                u8::from(family == "storage") * 4
                    + u8::from(storage == "general purpose" || storage == "standard") * 3
                    + u8::from(unit == PriceUnit::PerGbMonth) * 2
                    + u8::from(usage.contains("timedstorage-bytehrs")) * 2
                    + u8::from(first_tier)
            }
        }
        "amazonrds" => {
            u8::from(family == "database instance") * 4 + u8::from(unit == PriceUnit::PerHour) * 2
        }
        "amazonelasticache" => {
            u8::from(family.contains("cache")) * 4 + u8::from(unit == PriceUnit::PerHour) * 2
        }
        "amazonvpc" => {
            u8::from(family == "nat gateway") * 4
                + u8::from(unit == PriceUnit::PerHour) * 2
                + u8::from(usage.contains("natgateway-hours")) * 2
        }
        "awselb" => {
            if family.contains("data transfer") {
                0
            } else {
                u8::from(family.contains("load balancer")) * 3
                    + u8::from(family.contains("application"))
                    + u8::from(unit == PriceUnit::PerHour) * 2
            }
        }
        "amazoneks" => {
            u8::from(unit == PriceUnit::PerHour) * 3
                + u8::from(usage.contains("cluster") || description.contains("cluster")) * 3
        }
        "amazonecs" => {
            u8::from(family.contains("compute")) * 3
                + u8::from(unit == PriceUnit::PerHour) * 2
                + u8::from(usage.contains("fargate")) * 2
        }
        "awslambda" => {
            u8::from(family == "serverless") * 3
                + u8::from(unit == PriceUnit::PerMillionRequests || usage.contains("request")) * 2
                + u8::from(first_tier)
        }
        "amazondynamodb" => {
            if family.contains("data transfer") {
                0
            } else {
                u8::from(matches!(
                    unit,
                    PriceUnit::PerGbMonth | PriceUnit::PerMillionRequests
                )) * 3
                    + u8::from(first_tier)
            }
        }
        "amazoncloudfront" => {
            u8::from(family == "data transfer") * 3
                + u8::from(unit == PriceUnit::PerGb) * 2
                + u8::from(first_tier)
        }
        "amazonapigateway" => {
            u8::from(family == "api calls") * 3
                + u8::from(unit == PriceUnit::PerMillionRequests) * 2
                + u8::from(first_tier)
        }
        "amazonbedrock" => u8::from(unit == PriceUnit::Per1kTokens) * 3 + u8::from(first_tier),
        _ => {
            if family.contains("data transfer") {
                0
            } else {
                2 + u8::from(storage == "general purpose" || storage == "standard") * 2
                    + u8::from(first_tier)
            }
        }
    }
}

pub fn parse_scored_rate_row(
    service: &str,
    cols: &CsvColMap,
    values: &[String],
) -> Option<(CsvScore, BulkSkuRate)> {
    let sku = values.get(cols.sku)?.trim();
    if sku.is_empty() || !val(values, Some(cols.term)).eq_ignore_ascii_case("ondemand") {
        return None;
    }
    let currency = val(values, cols.currency).trim();
    if !currency.is_empty() && !currency.eq_ignore_ascii_case("usd") {
        return None;
    }
    let allowed = [
        (cols.os, &["Linux", "NA"][..]),
        (cols.tenancy, &["Shared", "NA"][..]),
        (cols.pre_sw, &["NA"][..]),
        (cols.capacity, &["Used", "NA"][..]),
        (cols.deployment, &["Single-AZ", "NA"][..]),
    ];
    if allowed.iter().any(|(i, a)| {
        let x = val(values, *i).trim();
        !x.is_empty() && !a.iter().any(|y| x.eq_ignore_ascii_case(y))
    }) {
        return None;
    }
    let usage = val(values, cols.usage).to_ascii_lowercase();
    if [
        "spot",
        "reserved",
        "unused",
        "outpost",
        "wavelength",
        "localzone",
    ]
    .iter()
    .any(|excluded| usage.contains(excluded))
    {
        return None;
    }
    let storage = val(values, cols.storage);
    let engine = val(values, cols.engine);
    let engine_rank: u8 = if engine.is_empty()
        || ["postgresql", "mysql", "redis", "valkey", "na"]
            .iter()
            .any(|e| engine.eq_ignore_ascii_case(e))
    {
        2
    } else {
        1
    };
    let unit_raw = val(values, Some(cols.unit));
    let unit = PriceUnit::from_raw_unit(unit_raw)?;
    let usd = val(values, Some(cols.price)).trim().parse::<f64>().ok()?;
    if !usd.is_finite() || usd < 0.0 {
        return None;
    }
    let (price, unit_rank) = super::parser::normalize_unit_price(usd, unit, unit_raw);
    let description = {
        let d = val(values, cols.description).trim();
        if d.is_empty() {
            val(values, cols.family).to_string()
        } else {
            d.to_string()
        }
    };
    let family_rank = service_family_rank(
        service,
        val(values, cols.family),
        storage,
        &usage,
        &description,
        unit,
        is_first_tier_range(val(values, cols.starting_range)),
    );
    let score = (
        u8::from(price > 0.0),
        family_rank,
        super::parser::instance_type_score(Some(val(values, cols.instance))),
        engine_rank.saturating_mul(4) + unit_rank,
        super::parser::score_desc(&description).saturating_mul(2)
            + u8::from(is_first_tier_range(val(values, cols.starting_range))),
    );
    let rate = BulkSkuRate {
        unit,
        unit_price_usd: price,
        sku_code: Some(sku.to_string()),
        description,
    };
    Some((score, rate))
}

pub fn csv_offer_candidates(base: &str, service: &str, region: &str) -> [String; 2] {
    [
        format!("{base}/offers/v1.0/aws/{service}/current/{region}/index.csv"),
        format!("{base}/offers/v1.0/aws/{service}/current/index.csv"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn rfc4180_and_unix_line_endings() -> Result<(), Box<dyn std::error::Error>> {
        let mut rows = Vec::new();
        read_records(
            Cursor::new(b"a,b\r\n1,\"x,\"\"y\"\"\"\n2,\"multi\r\nline\"\n"),
            |r| {
                rows.push(r);
                Ok(())
            },
        )?;
        assert_eq!(rows[1].0[1], "x,\"y\"");
        assert_eq!(rows[2].0[1], "multi\r\nline");
        Ok(())
    }
    #[test]
    fn rejects_bad_quotes() {
        for raw in [&b"a\"b,c\n"[..], &b"\"x\"z,c\n"[..], &b"\"unfinished"[..]] {
            assert!(read_records(Cursor::new(raw), |_| Ok(())).is_err());
        }
    }
    #[test]
    fn parses_real_aws_headers_and_selects_baseline() -> Result<(), Box<dyn std::error::Error>> {
        let raw = b"\"FormatVersion\",\"v1.0\"\n\"PublicationDate\",\"2026-12-15\"\n\"Version\",\"v1\"\n\"SKU\",\"OfferCode\",\"TermType\",\"Product Family\",\"UsageType\",\"PriceDescription\",\"Unit\",\"PricePerUnit\",\"Currency\",\"Operating System\",\"Tenancy\",\"Pre Installed S/W\",\"CapacityStatus\",\"Deployment Option\",\"Instance Type\"\n\"S0\",\"AmazonEC2\",\"OnDemand\",\"Compute Instance\",\"BoxUsage:t3.micro\",\"t3 micro\",\"Hrs\",\"0.0104\",\"USD\",\"Linux\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"t3.micro\"\n\"S1\",\"AmazonEC2\",\"OnDemand\",\"Compute Instance\",\"BoxUsage:t3.medium\",\"t3 medium\",\"Hrs\",\"0.0416\",\"USD\",\"Linux\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"t3.medium\"\n\"S2\",\"AmazonEC2\",\"OnDemand\",\"Compute Instance\",\"BoxUsage:u-24tb1.metal\",\"metal\",\"Hrs\",\"218\",\"USD\",\"Linux\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"u-24tb1.metal\"\n\"S3\",\"AmazonEC2\",\"OnDemand\",\"Compute Instance\",\"BoxUsage:t3.medium\",\"windows\",\"Hrs\",\"0.145\",\"USD\",\"Windows\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"t3.medium\"\n\"S4\",\"AmazonEC2\",\"Reserved\",\"Compute Instance\",\"BoxUsage:t3.medium\",\"linux\",\"Hrs\",\"0.01\",\"USD\",\"Linux\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"t3.medium\"\n\"S5\",\"AmazonEC2\",\"OnDemand\",\"Compute Instance\",\"BoxUsage:t3.medium\",\"eur\",\"Hrs\",\"0.04\",\"EUR\",\"Linux\",\"Shared\",\"NA\",\"Used\",\"Single-AZ\",\"t3.medium\"\n";
        let mut rows = Vec::new();
        read_records(Cursor::new(raw), |r| {
            rows.push(r);
            Ok(())
        })?;
        let meta = parse_preamble_meta(&rows[1])
            .ok_or_else(|| std::io::Error::other("publication date metadata missing"))?;
        assert_eq!(meta.0, "publication_date");
        let cols =
            find_header(&rows[3]).ok_or_else(|| std::io::Error::other("CSV header missing"))?;
        let best = rows[4..]
            .iter()
            .filter_map(|r| parse_scored_rate_row("AmazonEC2", &cols, &r.0))
            .max_by_key(|x| x.0)
            .ok_or_else(|| std::io::Error::other("baseline SKU missing"))?;
        assert_eq!(best.1.sku_code.as_deref(), Some("S1"));
        assert!((best.1.unit_price_usd - 0.0416).abs() < 1e-9);
        Ok(())
    }

    #[test]
    fn selects_s3_standard_storage_over_data_transfer_and_higher_tiers(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let raw = b"\"SKU\",\"TermType\",\"Product Family\",\"Storage Class\",\"UsageType\",\"StartingRange\",\"PriceDescription\",\"Unit\",\"PricePerUnit\",\"Currency\"\n\"TRANSFER\",\"OnDemand\",\"Data Transfer\",\"\",\"DataTransfer-Out-Bytes\",\"0\",\"EU Stockholm transfer\",\"GB\",\"0.015\",\"USD\"\n\"HIGHER\",\"OnDemand\",\"Storage\",\"General Purpose\",\"TimedStorage-ByteHrs\",\"51200\",\"S3 Standard storage\",\"GB-Mo\",\"0.022\",\"USD\"\n\"STANDARD\",\"OnDemand\",\"Storage\",\"General Purpose\",\"TimedStorage-ByteHrs\",\"0\",\"S3 Standard storage\",\"GB-Mo\",\"0.023\",\"USD\"\n";
        let mut rows = Vec::new();
        read_records(Cursor::new(raw), |record| {
            rows.push(record);
            Ok(())
        })?;
        let cols =
            find_header(&rows[0]).ok_or_else(|| std::io::Error::other("CSV header missing"))?;
        let best = rows[1..]
            .iter()
            .filter_map(|record| parse_scored_rate_row("AmazonS3", &cols, &record.0))
            .max_by_key(|candidate| candidate.0)
            .ok_or_else(|| std::io::Error::other("S3 storage rate missing"))?;
        assert_eq!(best.1.unit, PriceUnit::PerGbMonth);
        assert_eq!(best.1.sku_code.as_deref(), Some("STANDARD"));
        assert!((best.1.unit_price_usd - 0.023).abs() < 1e-9);
        Ok(())
    }
    #[test]
    fn parses_more_than_35_mib_stream_incrementally() -> Result<(), Box<dyn std::error::Error>> {
        let row = format!("{},{}\n", "x".repeat(96), "y".repeat(24));
        let mut input = Vec::with_capacity(40 * 1024 * 1024);
        input.extend_from_slice(b"a,b\n");
        for _ in 0..340_000 {
            input.extend_from_slice(row.as_bytes());
        }
        let mut count = 0;
        read_records(std::io::BufReader::new(Cursor::new(input)), |_| {
            count += 1;
            Ok(())
        })?;
        assert_eq!(count, 340_001);
        Ok(())
    }
}
