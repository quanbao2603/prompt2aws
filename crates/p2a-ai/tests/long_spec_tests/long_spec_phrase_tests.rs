//! Offline unit and contract tests for `Wave B7-0`:
//! VI/EN phrase matching, accent-folding, round-robin section spread, admission limits,
//! capability-clamped dynamic budgets, monotonic deadline, and `RESPONSE_TRUNCATED`.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use p2a_ai::{
    ai_error_codes, analyze_spec, compute_effective_long_spec_budget, extract_and_parse_wire_patch,
    extract_ngrams, fold_vietnamese_accents, inspect_wire_truncation, match_bilingual_aws_services,
    run_semantic_healing_request, select_catalog_hints_for_request, tokenize_unicode_words,
    validate_mode_admission, AiEgressPolicy, AiError, EffectiveLongSpecBudget,
    LongSpecAdmissionPolicy, LongSpecMode, MonotonicBudgetTracker, NoopProgressSink,
    SemanticHealConfig, SemanticHealRequest, SpecTier, LONG_HINT_LIMIT,
    LONG_SPEC_DEFAULT_OUTPUT_TOKENS, MAX_AI_RESPONSE_BYTES, MAX_INPUT_BYTES, MAX_INPUT_CHARS,
    MAX_SECTIONS, MAX_SECTION_BYTES, STANDARD_HINT_LIMIT,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    AiCompletionRequest, AiCompletionResponse, AiExecutionHooks, AiProviderCapabilities,
    AiProviderPort, BoxFuture, CancellationCheck, ClockPort, NetworkState, NeverCancelled,
    PortError, TokenUsage,
};
use p2a_schema::{parse_yaml, AiSelection};

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn block_on_ready<F: Future>(fut: F) -> Option<F::Output> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = Box::pin(fut);
    match Pin::as_mut(&mut pinned).poll(&mut cx) {
        Poll::Ready(out) => Some(out),
        Poll::Pending => None,
    }
}

#[test]
fn vietnamese_accent_folding_nfc_nfd_and_homoglyph_tokenization() {
    let nfc =
        "Cân bằng tải ứng dụng, Tường lửa WAF, Hàng đợi SQS, Kho đối tượng S3, Lưu trữ tệp EFS";
    let nfd = "Ca\u{0302}n ba\u{0306}ng ta\u{0309}i, \u{0111}o\u{0302}\u{0301}i tu\u{031B}o\u{031B}\u{0323}ng";
    assert_eq!(
        fold_vietnamese_accents(nfc),
        "Can bang tai ung dung, Tuong lua WAF, Hang doi SQS, Kho doi tuong S3, Luu tru tep EFS"
    );
    assert_eq!(fold_vietnamese_accents(nfd), "Can bang tai, doi tuong");

    // Zero-width/invisible noise and oversized (>64 char) tokens are safely ignored without blowup.
    let noisy = format!("cân\u{200B}bằng tải {} tường lửa", "x".repeat(120));
    let toks = tokenize_unicode_words(&noisy);
    assert!(!toks.iter().any(|t| t.len() > 64));
    assert!(toks.contains(&"tuong".to_string()));
    assert!(toks.contains(&"lua".to_string()));

    // Cyrillic homoglyph 'а' (U+0430) must NOT spoof ASCII "api gateway".
    let spoof = "\u{0430}pi gateway";
    assert!(!match_bilingual_aws_services(spoof).contains(&"apigateway".to_string()));
}

#[test]
fn bilingual_ngram_matching_covers_multiword_en_and_vi_phrases() {
    let text = "Hệ thống sử dụng api gateway, step functions, auto scaling, secrets manager, \
                event bridge, cân bằng tải, tường lửa, hàng đợi, thông báo, bộ nhớ đệm, \
                kho đối tượng, cơ sở dữ liệu quan hệ, mạng phân phối nội dung, xác thực người dung, \
                quản lý khóa, kho dữ liệu, luồng dữ liệu, lưu trữ tệp.";
    let toks = tokenize_unicode_words(text);
    let ngrams = extract_ngrams(&toks, 4);
    assert!(ngrams.contains(&"api gateway".to_string()));
    assert!(ngrams.contains(&"step functions".to_string()));
    assert!(ngrams.contains(&"co so du lieu".to_string()));

    let queries = match_bilingual_aws_services(text);
    for expected in [
        "apigateway",
        "step functions",
        "auto scaling",
        "secrets manager",
        "eventbridge",
        "alb",
        "waf",
        "sqs",
        "sns",
        "elasticache",
        "s3",
        "rds",
        "cloudfront",
        "cognito",
        "kms",
        "redshift",
        "kinesis",
        "efs",
    ] {
        assert!(
            queries.iter().any(|q| q == expected),
            "missing bilingual AWS match '{expected}' in {queries:?}"
        );
    }
}

#[test]
fn round_robin_section_spread_prevents_dense_intro_from_starving_end_sections(
) -> Result<(), Box<dyn std::error::Error>> {
    let registry = CatalogRegistry::from_embedded()?;
    let doc = parse_yaml(GOLDEN_AWS)?;

    // Section 1 packs 25+ distinct AWS services; Section 12 at the very end requests EFS ("lưu trữ tệp").
    let mut prd = String::from(
        "# 1. Core Platform\n\
         Use vpc, ec2, alb, nlb, lambda, fargate, ecs, eks, ecr, rds, aurora, dynamodb, \
         s3, sqs, sns, eventbridge, step functions, cloudfront, route53, waf, cognito, \
         apigateway, kms, secrets manager, cloudwatch, cloudtrail, iam, nat, igw, vpce.\n",
    );
    for idx in 2..=11 {
        prd.push_str(&format!(
            "\n## {idx}. Operational Notes {idx}\nStandard microservice processing module {idx} with lambda and sqs.\n"
        ));
    }
    prd.push_str(
        "\n## 12. Shared POSIX File Storage\nHệ thống cần lưu trữ tệp dùng chung cho container.\n",
    );
    assert!(prd.chars().count() > 400);

    let hints = select_catalog_hints_for_request(
        &registry,
        &prd,
        &doc,
        "page_main",
        &AiSelection::default(),
        STANDARD_HINT_LIMIT,
        false,
    );
    assert_eq!(hints.len(), STANDARD_HINT_LIMIT);
    assert!(
        hints
            .iter()
            .any(|h| h.slug.contains("efs") || h.name.to_ascii_lowercase().contains("efs")),
        "round-robin section spread must allocate a slot to end-of-PRD EFS even at max_hints=24"
    );
    Ok(())
}

#[test]
fn spec_analyzer_enforces_hard_limits_tiers_and_mode_admission() -> Result<(), AiError> {
    let short = analyze_spec("Create a VPC with one ALB and two EC2 instances")?;
    assert_eq!(short.tier, SpecTier::Standard);
    assert_eq!(short.recommended_max_hints(), STANDARD_HINT_LIMIT);
    assert!(validate_mode_admission(&short, LongSpecMode::Standard).is_ok());

    let long_body = format!(
        "# 1. A\n{}\n# 2. B\n{}\n# 3. C\n{}",
        "lambda ".repeat(120),
        "rds ".repeat(120),
        "s3 ".repeat(120)
    );
    let long = analyze_spec(&long_body)?;
    assert_eq!(long.tier, SpecTier::Long);
    assert_eq!(long.recommended_max_hints(), LONG_HINT_LIMIT);
    let mode_err = validate_mode_admission(&long, LongSpecMode::Standard)
        .err()
        .ok_or_else(|| AiError::InvalidInput {
            code: "MISSING",
            message: "expected error".into(),
        })?;
    assert_eq!(mode_err.code(), ai_error_codes::MODE_BUDGET_EXCEEDED);

    // Control char rejected (except \n, \r, \t).
    let ctrl_err = analyze_spec("hello\x07world").err();
    assert!(matches!(ctrl_err, Some(AiError::InvalidInput { .. })));

    // > MAX_INPUT_BYTES rejected before char expansion.
    let over_bytes = "a".repeat(MAX_INPUT_BYTES + 1);
    let err_bytes = analyze_spec(&over_bytes).err();
    assert_eq!(
        err_bytes.as_ref().map(AiError::code),
        Some(ai_error_codes::INPUT_TOO_LARGE)
    );

    // > MAX_INPUT_CHARS rejected (even when <= MAX_INPUT_BYTES).
    let over_chars = "a".repeat(MAX_INPUT_CHARS + 1);
    let err_chars = analyze_spec(&over_chars).err();
    assert_eq!(
        err_chars.as_ref().map(AiError::code),
        Some(ai_error_codes::INPUT_TOO_LARGE)
    );

    // > MAX_SECTIONS rejected.
    let mut too_many_sec = String::new();
    for i in 0..=MAX_SECTIONS {
        too_many_sec.push_str(&format!("# S{i}\nok\n"));
    }
    assert_eq!(
        analyze_spec(&too_many_sec)
            .err()
            .as_ref()
            .map(AiError::code),
        Some(ai_error_codes::INPUT_TOO_LARGE)
    );

    // > MAX_SECTION_BYTES single section rejected.
    let huge_sec = format!("# Giant\n{}", "a".repeat(MAX_SECTION_BYTES + 10));
    assert_eq!(
        analyze_spec(&huge_sec).err().as_ref().map(AiError::code),
        Some(ai_error_codes::INPUT_TOO_LARGE)
    );
    Ok(())
}

#[test]
fn dynamic_budget_clamps_to_provider_cap_and_enforces_monotonic_deadline(
) -> Result<(), Box<dyn std::error::Error>> {
    let caps_8k = AiProviderCapabilities {
        provider_id: "capped-8k".to_string(),
        model_id: "m1".to_string(),
        supports_structured_json: true,
        supports_vision: false,
        supports_tool_calls: false,
        supports_streaming: false,
        max_context_bytes: 128 * 1024,
        max_output_tokens: 8192,
        network_state: NetworkState::LocalOnly,
        data_residency: "local".to_string(),
    };
    let egress = AiEgressPolicy::for_long_spec();
    let admission = LongSpecAdmissionPolicy::default();
    assert_eq!(egress.max_total_tokens, 65_536);

    let std_budget = compute_effective_long_spec_budget(
        SpecTier::Standard,
        4096,
        false,
        &caps_8k,
        &egress,
        &admission,
        None,
    );
    assert_eq!(std_budget.effective_output_tokens, 4096);

    let long_budget = compute_effective_long_spec_budget(
        SpecTier::Long,
        4096,
        false,
        &caps_8k,
        &egress,
        &admission,
        None,
    );
    assert_eq!(long_budget.effective_output_tokens, 8192);
    assert_eq!(long_budget.effective_max_context_bytes, 128 * 1024);

    let caps_32k = AiProviderCapabilities {
        max_output_tokens: 32_768,
        max_context_bytes: 512 * 1024,
        ..caps_8k.clone()
    };
    let ultra_budget = compute_effective_long_spec_budget(
        SpecTier::UltraLong,
        4096,
        false,
        &caps_32k,
        &egress,
        &admission,
        None,
    );
    assert_eq!(
        ultra_budget.effective_output_tokens,
        LONG_SPEC_DEFAULT_OUTPUT_TOKENS
    );

    // Monotonic deadline: clock jitter backwards never resets elapsed time.
    let mut tracker = MonotonicBudgetTracker::new(EffectiveLongSpecBudget {
        deadline_ms: 1_000,
        ..long_budget
    });
    assert!(tracker.record_elapsed_and_check("blueprint", 800).is_ok());
    assert!(tracker.record_elapsed_and_check("healing", 200).is_ok());
    assert_eq!(tracker.max_elapsed_ms, 800);
    let dl_err = tracker
        .record_elapsed_and_check("healing", 1_000)
        .err()
        .ok_or("expected deadline exceeded")?;
    assert_eq!(dl_err.code(), ai_error_codes::DEADLINE_EXCEEDED);
    assert!(dl_err.to_string().contains("healing"));

    // End-to-end healer test: Long prompt raises output tokens (clamped to 8192) & deadline works.
    struct InspectProvider(Mutex<Vec<u32>>);
    impl AiProviderPort for InspectProvider {
        fn provider_id(&self) -> &str {
            "capped-8k"
        }
        fn capabilities(&self) -> AiProviderCapabilities {
            AiProviderCapabilities {
                provider_id: "capped-8k".to_string(),
                model_id: "m1".to_string(),
                supports_structured_json: true,
                supports_vision: false,
                supports_tool_calls: false,
                supports_streaming: false,
                max_context_bytes: 128 * 1024,
                max_output_tokens: 8192,
                network_state: NetworkState::LocalOnly,
                data_residency: "local".to_string(),
            }
        }
        fn complete<'a>(
            &'a self,
            request: AiCompletionRequest,
            _hooks: AiExecutionHooks,
            _cancel: &'a dyn CancellationCheck,
        ) -> BoxFuture<'a, Result<AiCompletionResponse, PortError>> {
            Box::pin(async move {
                if let Ok(mut g) = self.0.lock() {
                    g.push(request.max_output_tokens);
                }
                Ok(AiCompletionResponse {
                    provider_id: "capped-8k".to_string(),
                    model_id: "m1".to_string(),
                    request_id: request.request_id,
                    content: "not json".to_string(),
                    usage: TokenUsage {
                        input_tokens: Some(100),
                        output_tokens: Some(50),
                        total_tokens: Some(150),
                    },
                })
            })
        }
    }

    let registry = CatalogRegistry::from_embedded()?;
    let doc = parse_yaml(GOLDEN_AWS)?;
    let long_prompt = format!(
        "# 1. Edge\n{}\n# 2. App\n{}\n# 3. Data\n{}",
        "cloudfront ".repeat(90),
        "lambda ".repeat(90),
        "rds ".repeat(90)
    );
    struct SteppingTestClock(AtomicU64);
    impl ClockPort for SteppingTestClock {
        fn now_monotonic_ms(&self) -> u64 {
            self.0.fetch_add(300, Ordering::SeqCst)
        }
        fn now_unix_secs(&self) -> u64 {
            0
        }
    }
    let cfg = SemanticHealConfig {
        deadline_ms: Some(500),
        clock: Some(Arc::new(SteppingTestClock(AtomicU64::new(0)))),
        ..SemanticHealConfig::default()
    };
    let prov = InspectProvider(Mutex::new(Vec::new()));
    let res = block_on_ready(run_semantic_healing_request(SemanticHealRequest {
        provider: &prov,
        registry: &registry,
        base_doc: &doc,
        page_id: "page_main",
        user_prompt: &long_prompt,
        selection: AiSelection::default(),
        request_id: "b7-0-long",
        config: &cfg,
        cancel: &NeverCancelled,
        progress: &NoopProgressSink,
    }))
    .ok_or("future pending")?;
    assert_eq!(
        res.err().as_ref().map(AiError::code),
        Some(ai_error_codes::DEADLINE_EXCEEDED)
    );
    assert_eq!(
        prov.0.lock().map(|g| g.clone()).unwrap_or_default(),
        vec![8192]
    );
    Ok(())
}

#[test]
fn parser_distinguishes_truncated_json_from_syntax_oversized_and_firewall_violations() {
    let secret = "sk-proj-secret1234567890abcd";
    let truncated_str = format!(
        "```json\n{{\"patch_version\":\"1.0\",\"operations\":[{{\"op\":\"add_node\",\"node\":{{\"id\":\"n1\",\"label\":\"{secret}"
    );
    let diag = inspect_wire_truncation(&truncated_str);
    assert!(diag.is_some());
    if let Some(d) = diag {
        assert!(d.in_string);
        assert!(d.unclosed_depth >= 3);
        assert!(!d.redacted_tail.contains(secret));
        assert_eq!(d.response_sha256.len(), 64);
    }
    let err_trunc = extract_and_parse_wire_patch(&truncated_str).err();
    assert_eq!(
        err_trunc.as_ref().map(AiError::code),
        Some(ai_error_codes::RESPONSE_TRUNCATED)
    );
    assert!(!err_trunc
        .map(|e| e.to_string())
        .unwrap_or_default()
        .contains(secret));

    // Missing `{` -> WIRE_CONTRACT_VIOLATION (NOT RESPONSE_TRUNCATED)
    assert_eq!(
        extract_and_parse_wire_patch("Plain text without JSON")
            .err()
            .as_ref()
            .map(AiError::code),
        Some(ai_error_codes::WIRE_CONTRACT_VIOLATION)
    );

    // Closed JSON with malformed escape -> WIRE_CONTRACT_VIOLATION
    assert_eq!(
        extract_and_parse_wire_patch(r#"{"patch_version":"1.0","bad":"\q"}"#)
            .err()
            .as_ref()
            .map(AiError::code),
        Some(ai_error_codes::WIRE_CONTRACT_VIOLATION)
    );

    // Oversized response -> RESPONSE_TOO_LARGE
    let huge = format!("{{\"a\":\"{}\"}}", "x".repeat(MAX_AI_RESPONSE_BYTES + 32));
    assert_eq!(
        extract_and_parse_wire_patch(&huge)
            .err()
            .as_ref()
            .map(AiError::code),
        Some(ai_error_codes::RESPONSE_TOO_LARGE)
    );

    // Coordinate / XML firewall still rejects with WIRE_CONTRACT_VIOLATION
    assert_eq!(
        extract_and_parse_wire_patch("<mxfile><mxCell id=\"1\"/></mxfile>")
            .err()
            .as_ref()
            .map(AiError::code),
        Some(ai_error_codes::WIRE_CONTRACT_VIOLATION)
    );
    assert_eq!(
        extract_and_parse_wire_patch(r#"{"patch_version":"1.0","operations":[],"x":10,"y":20}"#)
            .err()
            .as_ref()
            .map(AiError::code),
        Some(ai_error_codes::WIRE_CONTRACT_VIOLATION)
    );
}

#[test]
fn five_to_seven_word_vietnamese_phrases_and_uppercase_d_bar_match() {
    assert_eq!(
        fold_vietnamese_accents("Điện toán Đám mây và đường dẫn"),
        "Dien toan Dam may va duong dan"
    );

    // 5-word: "dien toan phi may chu" -> lambda
    let lam_toks = tokenize_unicode_words("điện toán phi máy chủ");
    assert!(extract_ngrams(&lam_toks, 7).contains(&"dien toan phi may chu".to_string()));
    assert!(match_bilingual_aws_services("điện toán phi máy chủ").contains(&"lambda".to_string()));

    // 6-word: "co so du lieu quan he" -> rds & aurora (aurora ONLY matches 6-word entry!)
    let rel_toks = tokenize_unicode_words("cơ sở dữ liệu quan hệ");
    assert!(extract_ngrams(&rel_toks, 7).contains(&"co so du lieu quan he".to_string()));
    let rel = match_bilingual_aws_services("cơ sở dữ liệu quan hệ");
    assert!(rel.contains(&"rds".to_string()));
    assert!(rel.contains(&"aurora".to_string()));

    // 7-word: "co so du lieu phi quan he" -> dynamodb (and NOT aurora)
    let norel_toks = tokenize_unicode_words("cơ sở dữ liệu phi quan hệ");
    assert!(extract_ngrams(&norel_toks, 7).contains(&"co so du lieu phi quan he".to_string()));
    for variant in ["cơ sở dữ liệu phi quan hệ", "cơ sở dữ liệu phi quan he"] {
        let matches = match_bilingual_aws_services(variant);
        assert!(matches.contains(&"dynamodb".to_string()));
        assert!(!matches.contains(&"aurora".to_string()));
    }

    // 5-word: "mang phan phoi noi dung" -> cloudfront
    let cf_toks = tokenize_unicode_words("mạng phân phối nội dung");
    assert!(extract_ngrams(&cf_toks, 7).contains(&"mang phan phoi noi dung".to_string()));
    assert!(
        match_bilingual_aws_services("mạng phân phối nội dung").contains(&"cloudfront".to_string())
    );

    // 7-word: "luong du lieu thoi gian thuc" -> kinesis & firehose
    let kin_toks = tokenize_unicode_words("luồng dữ liệu thời gian thực");
    assert!(extract_ngrams(&kin_toks, 7).contains(&"luong du lieu thoi gian thuc".to_string()));
    let stream = match_bilingual_aws_services("luồng dữ liệu thời gian thực");
    assert!(stream.contains(&"kinesis".to_string()));
    assert!(stream.contains(&"firehose".to_string()));
}
