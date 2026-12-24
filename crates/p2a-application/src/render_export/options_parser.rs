//! Canonical export theme and edge-routing option parser (`S2-7` #8).
//!
//! Unifies strict validation across CLI, HTTP Server, and MCP handlers, accepting both
//! `"default"` and hyphenated/underscored aliases (`"minimal-bw"`, `"smooth-step"`, etc.).

use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};

use crate::ApplicationError;

/// Stateless strict parser for canonical export rendering options (`ThemePreset`, `EdgeRoutingStyle`).
#[derive(Debug, Default, Clone, Copy)]
pub struct ExportOptionsParser;

impl ExportOptionsParser {
    /// Parses a theme string into [`ThemePreset`], rejecting unknown names with `UNSUPPORTED_OPTION`.
    pub fn parse_theme(raw: &str) -> Result<ThemePreset, ApplicationError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "default" | "aws_official" | "aws-official" => Ok(ThemePreset::AwsOfficial),
            "minimal_bw" | "minimal-bw" => Ok(ThemePreset::MinimalBw),
            "dark" => Ok(ThemePreset::Dark),
            other => Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_OPTION",
                message: format!(
                    "unsupported export theme '{other}' (expected aws_official, minimal_bw, dark, or default)"
                ),
            }),
        }
    }

    /// Parses optional theme string, defaulting to [`ThemePreset::AwsOfficial`].
    pub fn parse_theme_opt(raw: Option<&str>) -> Result<ThemePreset, ApplicationError> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => Self::parse_theme(v),
            None => Ok(ThemePreset::AwsOfficial),
        }
    }

    /// Parses an edge-routing string into [`EdgeRoutingStyle`], rejecting unknown names with `UNSUPPORTED_OPTION`.
    pub fn parse_edge_routing(raw: &str) -> Result<EdgeRoutingStyle, ApplicationError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "default" | "orthogonal" => Ok(EdgeRoutingStyle::Orthogonal),
            "smooth_step" | "smooth-step" | "smoothstep" => Ok(EdgeRoutingStyle::SmoothStep),
            "bezier" => Ok(EdgeRoutingStyle::Bezier),
            "straight" => Ok(EdgeRoutingStyle::Straight),
            other => Err(ApplicationError::InvalidInput {
                code: "UNSUPPORTED_OPTION",
                message: format!(
                    "unsupported edge_routing '{other}' (expected orthogonal, smooth_step, bezier, or straight)"
                ),
            }),
        }
    }

    /// Parses optional edge-routing string, defaulting to [`EdgeRoutingStyle::Orthogonal`].
    pub fn parse_edge_routing_opt(raw: Option<&str>) -> Result<EdgeRoutingStyle, ApplicationError> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => Self::parse_edge_routing(v),
            None => Ok(EdgeRoutingStyle::Orthogonal),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_uniform_theme_and_routing_aliases_and_rejects_unknown() -> Result<(), ApplicationError>
    {
        assert_eq!(
            ExportOptionsParser::parse_theme("minimal-bw")?,
            ThemePreset::MinimalBw
        );
        assert_eq!(
            ExportOptionsParser::parse_theme("minimal_bw")?,
            ThemePreset::MinimalBw
        );
        assert_eq!(
            ExportOptionsParser::parse_theme("default")?,
            ThemePreset::AwsOfficial
        );
        assert_eq!(
            ExportOptionsParser::parse_edge_routing("smooth-step")?,
            EdgeRoutingStyle::SmoothStep
        );
        assert_eq!(
            ExportOptionsParser::parse_edge_routing("default")?,
            EdgeRoutingStyle::Orthogonal
        );
        assert!(ExportOptionsParser::parse_theme("neon").is_err());
        assert!(ExportOptionsParser::parse_edge_routing("spiral").is_err());
        Ok(())
    }
}
