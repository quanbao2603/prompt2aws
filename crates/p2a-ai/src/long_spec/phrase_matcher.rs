//! Pure Rust Unicode tokenizer, Vietnamese accent-folding, 1..=7-gram bilingual VI/EN
//! AWS phrase dictionary, and round-robin section-spread catalog hint allocator (`B7-0`).

use std::collections::{BTreeSet, VecDeque};

use p2a_catalog::CatalogRegistry;

use crate::long_spec::analyzer::SpecSection;

pub const MAX_TOKEN_CHARS: usize = 64;
pub const MAX_TOKENS_PER_SECTION: usize = 4_096;
pub const MAX_NGRAMS_PER_SECTION: usize = 8_192;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogMatchHit {
    pub phrase: String,
    pub queries: Vec<String>,
    pub section_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionKeywordBucket {
    pub section_index: usize,
    pub queries: Vec<String>,
}

/// Folds Vietnamese precomposed/NFD diacritics and `đ`/`Đ` into ASCII matching keys ONLY.
/// Original prompt text is always preserved separately for evidence and redaction.
pub fn fold_vietnamese_accents(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if is_combining_mark(ch) || is_invisible_noise(ch) {
            continue;
        }
        out.push(fold_char(ch));
    }
    out
}

/// Normalizes text to lowercase accent-folded ASCII matching keys while preserving word boundaries.
pub fn normalize_for_matching(input: &str) -> String {
    tokenize_unicode_words(input).join(" ")
}

/// Pure Rust Unicode scalar tokenizer splitting on whitespace/punctuation/control noise,
/// preserving Vietnamese letters during accent-folding, and capping token length (`MAX_TOKEN_CHARS`).
pub fn tokenize_unicode_words(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut buf = String::new();
    let mut buf_chars = 0usize;
    let mut oversized = false;

    for ch in input.chars() {
        if is_combining_mark(ch) {
            continue;
        }
        if is_token_char(ch) {
            if !oversized {
                if buf_chars >= MAX_TOKEN_CHARS {
                    oversized = true;
                    buf.clear();
                } else {
                    buf.push(fold_char(ch).to_ascii_lowercase());
                    buf_chars += 1;
                }
            }
        } else {
            flush_token(&mut buf, &mut buf_chars, &mut oversized, &mut tokens);
            if tokens.len() >= MAX_TOKENS_PER_SECTION {
                break;
            }
        }
    }
    if tokens.len() < MAX_TOKENS_PER_SECTION {
        flush_token(&mut buf, &mut buf_chars, &mut oversized, &mut tokens);
    }
    tokens
}

fn flush_token(
    buf: &mut String,
    buf_chars: &mut usize,
    oversized: &mut bool,
    tokens: &mut Vec<String>,
) {
    if !*oversized && buf_chars_valid(buf, *buf_chars) {
        let trimmed = buf.trim_matches(|c| c == '-' || c == '_');
        if trimmed.len() >= 2 && trimmed.bytes().any(|b| b.is_ascii_alphanumeric()) {
            tokens.push(trimmed.to_string());
        }
    }
    buf.clear();
    *buf_chars = 0;
    *oversized = false;
}

fn buf_chars_valid(buf: &str, count: usize) -> bool {
    count >= 2 && !buf.is_empty()
}

fn is_token_char(ch: char) -> bool {
    if ch.is_control() || is_invisible_noise(ch) {
        return false;
    }
    ch.is_alphanumeric() || ch == '-' || ch == '_'
}

fn is_invisible_noise(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'
    )
}

fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{FE20}'..='\u{FE2F}'
    )
}

fn fold_char(ch: char) -> char {
    match ch {
        'đ' => 'd',
        'Đ' => 'D',
        'á' | 'à' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ấ' | 'ầ' | 'ẩ'
        | 'ẫ' | 'ậ' => 'a',
        'Á' | 'À' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ắ' | 'Ằ' | 'Ẳ' | 'Ẵ' | 'Ặ' | 'Â' | 'Ấ' | 'Ầ' | 'Ẩ'
        | 'Ẫ' | 'Ậ' => 'A',
        'é' | 'è' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' => 'e',
        'É' | 'È' | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ế' | 'Ề' | 'Ể' | 'Ễ' | 'Ệ' => 'E',
        'í' | 'ì' | 'ỉ' | 'ĩ' | 'ị' => 'i',
        'Í' | 'Ì' | 'Ỉ' | 'Ĩ' | 'Ị' => 'I',
        'ó' | 'ò' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ớ' | 'ờ' | 'ở'
        | 'ỡ' | 'ợ' => 'o',
        'Ó' | 'Ò' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ố' | 'Ồ' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ơ' | 'Ớ' | 'Ờ' | 'Ở'
        | 'Ỡ' | 'Ợ' => 'O',
        'ú' | 'ù' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' => 'u',
        'Ú' | 'Ù' | 'Ủ' | 'Ũ' | 'Ụ' | 'Ư' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự' => 'U',
        'ý' | 'ỳ' | 'ỷ' | 'ỹ' | 'ỵ' => 'y',
        'Ý' | 'Ỳ' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'Y',
        other => other,
    }
}

/// Generates deduplicated `1..=max_n`-word n-grams (typically `max_n = 7`) bounded by `MAX_NGRAMS_PER_SECTION`.
pub fn extract_ngrams(tokens: &[String], max_n: usize) -> Vec<String> {
    let n_cap = max_n.clamp(1, 7);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for width in (1..=n_cap).rev() {
        if tokens.len() < width {
            continue;
        }
        for win in tokens.windows(width) {
            if out.len() >= MAX_NGRAMS_PER_SECTION {
                return out;
            }
            let phrase = win.join(" ");
            if seen.insert(phrase.clone()) {
                out.push(phrase);
            }
        }
    }
    out
}

/// Matches bilingual VI/EN technical phrases against the AWS service dictionary.
pub fn match_bilingual_aws_services(text: &str) -> Vec<String> {
    let tokens = tokenize_unicode_words(text);
    let ngrams = extract_ngrams(&tokens, 7);
    let mut seen = BTreeSet::new();
    let mut queries = Vec::new();
    for ng in &ngrams {
        if let Some(mapped) = lookup_bilingual_phrase(ng) {
            for q in mapped {
                if seen.insert((*q).to_string()) {
                    queries.push((*q).to_string());
                }
            }
        }
    }
    queries
}

/// Allocates `CatalogHint`s fairly round-robin across every `SpecSection` (start, middle, end)
/// so dense early sections never starve services mentioned in later sections.
/// Returns `true` if `limit` (or `push_entry` cap) was reached.
pub fn select_section_spread_hints<F>(
    registry: &CatalogRegistry,
    prompt: &str,
    sections: &[SpecSection],
    limit: usize,
    mut push_entry: F,
) -> bool
where
    F: FnMut(&str) -> bool,
{
    let mut queues: Vec<VecDeque<String>> = Vec::with_capacity(sections.len());
    for sec in sections {
        let slice = sec.slice(prompt);
        let tokens = tokenize_unicode_words(slice);
        let ngrams = extract_ngrams(&tokens, 7);

        let mut sec_queries: Vec<String> = Vec::new();
        let mut q_seen = BTreeSet::new();
        for ng in &ngrams {
            if let Some(mapped) = lookup_bilingual_phrase(ng) {
                for &q in mapped {
                    if q_seen.insert(q.to_string()) {
                        sec_queries.push(q.to_string());
                    }
                }
            }
        }
        for ng in &ngrams {
            if ng.split(' ').count() <= 3 && q_seen.insert(ng.clone()) {
                sec_queries.push(ng.clone());
            }
        }

        let mut entry_queue = VecDeque::new();
        let mut e_seen = BTreeSet::new();
        for q in &sec_queries {
            if let Some(exact) = registry.resolve_smart(None, Some(q), q) {
                if e_seen.insert(exact.id.clone()) {
                    entry_queue.push_back(exact.id.clone());
                }
            }
            for hit in registry.search(q, 2) {
                if e_seen.insert(hit.id.clone()) {
                    entry_queue.push_back(hit.id.clone());
                }
            }
            if entry_queue.len() >= 24 {
                break;
            }
        }
        queues.push(entry_queue);
    }

    let mut seen_global = BTreeSet::new();
    let mut emitted = 0usize;
    loop {
        if emitted >= limit {
            break;
        }
        let mut progressed = false;
        for q in &mut queues {
            while let Some(entry_id) = q.pop_front() {
                if !seen_global.insert(entry_id.clone()) {
                    continue;
                }
                progressed = true;
                let reached_cap = push_entry(&entry_id);
                emitted += 1;
                if reached_cap || emitted >= limit {
                    return true;
                }
                break;
            }
        }
        if !progressed {
            break;
        }
    }
    emitted >= limit
}

fn lookup_bilingual_phrase(folded_phrase: &str) -> Option<&'static [&'static str]> {
    for &(key, targets) in BILINGUAL_PHRASE_MAP {
        if folded_phrase == key {
            return Some(targets);
        }
    }
    None
}

const BILINGUAL_PHRASE_MAP: &[(&str, &[&str])] = &[
    // Multi-word EN AWS service names
    ("api gateway", &["apigateway", "apigw"]),
    ("step functions", &["step functions"]),
    ("auto scaling", &["auto scaling"]),
    ("secrets manager", &["secrets manager"]),
    ("event bridge", &["eventbridge"]),
    ("cloud front", &["cloudfront"]),
    ("cloud watch", &["cloudwatch"]),
    ("cloud trail", &["cloudtrail"]),
    ("load balancer", &["alb", "nlb"]),
    ("application load balancer", &["alb"]),
    ("network load balancer", &["nlb"]),
    ("elastic cache", &["elasticache", "redis"]),
    ("relational database", &["rds", "aurora"]),
    ("object storage", &["s3"]),
    ("container registry", &["ecr"]),
    ("web application firewall", &["waf"]),
    ("identity and access management", &["iam"]),
    ("key management", &["kms"]),
    ("simple queue", &["sqs"]),
    ("simple notification", &["sns"]),
    ("parameter store", &["parameter store", "systems manager"]),
    ("systems manager", &["systems manager"]),
    ("certificate manager", &["acm"]),
    ("guard duty", &["guardduty"]),
    ("lake formation", &["lake formation"]),
    ("quick sight", &["quicksight"]),
    ("sage maker", &["sagemaker"]),
    ("nat gateway", &["nat"]),
    ("internet gateway", &["igw"]),
    ("vpc endpoint", &["vpce"]),
    ("data firehose", &["firehose"]),
    ("iot core", &["iot core"]),
    ("iot sitewise", &["iot sitewise"]),
    ("iot twinmaker", &["iot twinmaker"]),
    // Vietnamese -> AWS service mappings (accent-folded keys)
    ("can bang tai", &["alb", "nlb"]),
    ("can bang tai ung dung", &["alb"]),
    ("can bang tai mang", &["nlb"]),
    ("tuong lua", &["waf"]),
    ("tuong lua ung dung web", &["waf"]),
    ("hang doi", &["sqs"]),
    ("hang doi tin nhan", &["sqs"]),
    ("thong bao", &["sns"]),
    ("dich vu thong bao", &["sns"]),
    ("bo nho dem", &["elasticache", "redis"]),
    ("bo dem", &["elasticache", "redis"]),
    ("kho doi tuong", &["s3"]),
    ("luu tru doi tuong", &["s3"]),
    ("co so du lieu quan he", &["rds", "aurora"]),
    ("co so du lieu", &["rds", "dynamodb"]),
    ("co so du lieu phi quan he", &["dynamodb"]),
    ("co so du lieu nosql", &["dynamodb"]),
    ("may chu khong may chu", &["lambda"]),
    ("dien toan phi may chu", &["lambda"]),
    ("ham xu ly", &["lambda"]),
    ("mang phan phoi noi dung", &["cloudfront"]),
    ("phan phoi noi dung", &["cloudfront"]),
    ("cong api", &["apigateway", "apigw"]),
    ("cong ket noi api", &["apigateway", "apigw"]),
    ("xac thuc nguoi dung", &["cognito"]),
    ("quan ly nguoi dung", &["cognito"]),
    ("dang nhap", &["cognito"]),
    ("giam sat", &["cloudwatch"]),
    ("giam sat he thong", &["cloudwatch"]),
    ("canh bao", &["cloudwatch"]),
    ("nhat ky kiem toan", &["cloudtrail"]),
    ("kiem toan", &["cloudtrail"]),
    ("nhat ky", &["cloudwatch", "cloudtrail"]),
    ("quan ly khoa", &["kms"]),
    ("ma hoa", &["kms"]),
    ("quan ly bi mat", &["secrets manager"]),
    ("luu tru bi mat", &["secrets manager"]),
    ("dinh danh", &["iam"]),
    ("phan quyen", &["iam"]),
    ("quan ly truy cap", &["iam"]),
    ("kho du lieu", &["redshift"]),
    ("phan tich du lieu", &["athena", "glue", "redshift"]),
    ("truy van du lieu", &["athena"]),
    ("ho du lieu", &["lake formation", "s3"]),
    ("luong du lieu", &["kinesis", "firehose"]),
    ("luong du lieu thoi gian thuc", &["kinesis", "firehose"]),
    ("luu tru tep", &["efs"]),
    ("he thong tep", &["efs"]),
    ("hang doi su kien", &["eventbridge"]),
    ("trung tam su kien", &["eventbridge"]),
    ("bus su kien", &["eventbridge"]),
    ("dieu phoi quy trinh", &["step functions"]),
    ("luong cong viec", &["step functions"]),
    ("tu dong mo rong", &["auto scaling"]),
    ("tim kiem toan van", &["opensearch"]),
    ("cong cu tim kiem", &["opensearch"]),
    ("may chu ao", &["ec2"]),
    ("may ao", &["ec2"]),
    ("dieu phoi container", &["ecs", "eks", "fargate"]),
    ("cum container", &["ecs", "eks"]),
    ("phan giai ten mien", &["route53"]),
    ("ten mien", &["route53"]),
    ("mang rieng ao", &["vpc"]),
    ("sao luu du lieu", &["aws backup"]),
    ("sao luu", &["aws backup"]),
    ("chung chi ssl", &["acm"]),
    ("chung chi so", &["acm"]),
    ("phat hien xam nhap", &["guardduty"]),
    ("hoc may", &["sagemaker"]),
    ("tri tue nhan tao", &["sagemaker"]),
    ("bang dieu khien phan tich", &["quicksight"]),
    ("truc quan hoa", &["quicksight"]),
    ("thiet bi iot", &["iot core", "iot sitewise"]),
    ("cam bien iot", &["iot sitewise"]),
];
