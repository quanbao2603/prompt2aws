use thiserror::Error;

/// Stable machine-readable error codes for `p2a-export` (AGENTS.md §11).
pub mod export_error_codes {
    pub const INVALID_INPUT: &str = "EXPORT_INVALID_INPUT";
    pub const LIMIT_EXCEEDED: &str = "EXPORT_LIMIT_EXCEEDED";
    pub const UNSUPPORTED_FORMAT: &str = "EXPORT_UNSUPPORTED_FORMAT";
    pub const ICON_FALLBACK_USED: &str = "EXPORT_ICON_FALLBACK_USED";
    pub const ICON_ASSET_UNSAFE: &str = "EXPORT_ICON_ASSET_UNSAFE";
    pub const SVG_MALFORMED: &str = "EXPORT_SVG_MALFORMED";
    pub const XML_DOCTYPE_FORBIDDEN: &str = "EXPORT_XML_DOCTYPE_FORBIDDEN";
    pub const XML_MALFORMED: &str = "EXPORT_XML_MALFORMED";
    pub const DEFLATE_BOMB: &str = "EXPORT_DEFLATE_BOMB";
    pub const DECODE_FAILED: &str = "EXPORT_DECODE_FAILED";
    pub const PNG_FEATURE_DISABLED: &str = "EXPORT_PNG_FEATURE_DISABLED";
    pub const PNG_RASTER_FAILED: &str = "EXPORT_PNG_RASTER_FAILED";
    pub const LAYOUT_MISMATCH: &str = "EXPORT_LAYOUT_MISMATCH";
    pub const UNSUPPORTED_CAPABILITY: &str = "EXPORT_UNSUPPORTED_CAPABILITY";
}

/// Typed boundary error for every export/import operation.
#[derive(Debug, Error)]
pub enum ExportError {
    #[error("invalid export input: {reason}")]
    InvalidInput { reason: String },

    #[error("export limit '{limit}' exceeded ({actual} > {max})")]
    LimitExceeded {
        limit: &'static str,
        actual: usize,
        max: usize,
    },

    #[error("export format '{format}' is not supported by this build")]
    UnsupportedFormat { format: &'static str },

    #[error("icon asset '{asset}' was rejected as unsafe: {reason}")]
    UnsafeIconAsset { asset: String, reason: String },

    #[error("malformed SVG icon asset '{asset}': {reason}")]
    MalformedSvg { asset: String, reason: String },

    #[error("XML contains a forbidden DOCTYPE/ENTITY declaration")]
    XmlDoctypeForbidden,

    #[error("malformed XML: {reason}")]
    XmlMalformed { reason: String },

    #[error("compressed payload expands beyond the {max_bytes} byte safety limit")]
    DeflateBomb { max_bytes: usize },

    #[error("failed to decode payload: {reason}")]
    DecodeFailed { reason: String },

    #[error("PNG export is unavailable: this build was compiled without the `png` feature")]
    PngFeatureDisabled,

    #[error("PNG rasterization failed: {reason}")]
    PngRasterFailed { reason: String },

    #[error("layout result does not match the supplied document: {reason}")]
    LayoutMismatch { reason: String },

    #[error("capability '{capability}' is unsupported for {provider}")]
    UnsupportedCapability {
        provider: String,
        capability: String,
    },
}

impl ExportError {
    /// Stable machine-readable error code.
    pub const fn error_code(&self) -> &'static str {
        use export_error_codes as c;
        match self {
            Self::InvalidInput { .. } => c::INVALID_INPUT,
            Self::LimitExceeded { .. } => c::LIMIT_EXCEEDED,
            Self::UnsupportedFormat { .. } => c::UNSUPPORTED_FORMAT,
            Self::UnsafeIconAsset { .. } => c::ICON_ASSET_UNSAFE,
            Self::MalformedSvg { .. } => c::SVG_MALFORMED,
            Self::XmlDoctypeForbidden => c::XML_DOCTYPE_FORBIDDEN,
            Self::XmlMalformed { .. } => c::XML_MALFORMED,
            Self::DeflateBomb { .. } => c::DEFLATE_BOMB,
            Self::DecodeFailed { .. } => c::DECODE_FAILED,
            Self::PngFeatureDisabled => c::PNG_FEATURE_DISABLED,
            Self::PngRasterFailed { .. } => c::PNG_RASTER_FAILED,
            Self::LayoutMismatch { .. } => c::LAYOUT_MISMATCH,
            Self::UnsupportedCapability { .. } => c::UNSUPPORTED_CAPABILITY,
        }
    }

    /// Whether retrying the same operation later may succeed (AGENTS.md §11).
    pub const fn is_retryable(&self) -> bool {
        false
    }
}
