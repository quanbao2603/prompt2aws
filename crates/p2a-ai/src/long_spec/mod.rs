//! Pure WASM long-specification analyzer and bilingual VI/EN phrase matcher (`B7-0`).

pub mod analyzer;
pub mod phrase_matcher;

pub use analyzer::{
    analyze_spec, validate_mode_admission, LongSpecMode, SpecAnalysis, SpecSection, SpecTier,
    LONG_HINT_LIMIT, LONG_MAX_CHARS, LONG_MAX_SECTIONS, LONG_SPEC_DEFAULT_OUTPUT_TOKENS,
    MAX_INPUT_BYTES, MAX_INPUT_CHARS, MAX_SECTIONS, MAX_SECTION_BYTES, STANDARD_HINT_LIMIT,
    STANDARD_MAX_CHARS, STANDARD_MAX_SECTIONS, ULTRA_LONG_HINT_LIMIT, ULTRA_LONG_MAX_HINT_LIMIT,
};
pub use phrase_matcher::{
    extract_ngrams, fold_vietnamese_accents, match_bilingual_aws_services, normalize_for_matching,
    select_section_spread_hints, tokenize_unicode_words, CatalogMatchHit, SectionKeywordBucket,
};
