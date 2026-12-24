//! Container header width calculation for Web Canvas & SVG parity (U5).

use p2a_schema::{Container, ContainerKind};

use crate::geometry::snap_up_to_grid;
use crate::metrics::LayoutMetrics;
use crate::text::TextMeasurer;

/// Upper cap for automatic `header_min_w` expansion (applied before grid snapping).
pub(crate) const MAX_HEADER_MIN_W: i32 = 576;

/// `AwsContainerNode.tsx` renders a `14px` fallback icon + `6px` (`gap-1.5`) when `!minimalHeader && !has_icon`.
const FALLBACK_ICON_ALLOWANCE: i32 = 20;
const SUBTITLE_FLEX_GAP: i32 = 6;
const BADGE_CHIP_ALLOWANCE: i32 = 28;
const HEADER_CHROME_ALLOWANCE: i32 = 28;
/// Cross-platform bold (`font-semibold`/700) scale factor (+24%) for wide Linux fallback fonts (`DejaVu Sans`).
const BOLD_LABEL_SCALE_NUM: i32 = 124;
/// Uppercase tracked badge scale factor (+15%) across wide Linux fallback fonts.
const BADGE_TEXT_SCALE_NUM: i32 = 115;
const SCALE_DEN: i32 = 100;

const fn scale_up_pct(px: i32, pct_num: i32) -> i32 {
    px.saturating_mul(pct_num).saturating_add(SCALE_DEN - 1) / SCALE_DEN
}

const STYLE_KIND_RULES: &[(&[&str], &str, bool)] = &[
    (&["aws_cloud", "cloud"], "AWS Cloud", false),
    (&["region"], "Region", false),
    (&["vpc"], "VPC", false),
    (&["public_subnet"], "Public Subnet", false),
    (&["private_subnet", "subnet"], "Private Subnet", false),
    (&["availability_zone", "az"], "AZ", false),
    (&["security_group"], "Security Group", false),
    (
        &["component_group", "custom", "generic_group"],
        "Group",
        true,
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ContainerHeaderLayout {
    pub(crate) title_w: i32,
    pub(crate) header_min_w: i32,
}

fn resolve_container_badge_spec(kind: &ContainerKind) -> (String, bool) {
    let lower = kind.as_str().to_ascii_lowercase();
    for &(keys, badge, minimal_header) in STYLE_KIND_RULES {
        if keys.iter().any(|key| lower.contains(key)) {
            return (badge.to_string(), minimal_header);
        }
    }
    (kind.as_str().replace('_', " "), false)
}

/// Computes the extra header width reserved for the Web Canvas container kind badge.
pub(crate) fn container_header_badge_allowance(
    c: &Container,
    measurer: &dyn TextMeasurer,
    metrics: &LayoutMetrics,
) -> i32 {
    let (badge_text, minimal_header) = resolve_container_badge_spec(&c.kind);
    let trimmed_badge = badge_text.trim();
    if minimal_header
        || trimmed_badge.is_empty()
        || c.label.trim().eq_ignore_ascii_case(trimmed_badge)
    {
        return 0;
    }
    // Web Canvas renders kind badges in `10px uppercase tracking-wider` (`px-1.5`).
    // Measure uppercase text at `subtitle_font_size` (11px), scaled +15% for wide Linux fonts
    // (`DejaVu Sans`), plus chip padding and flex gap (`28px`).
    let upper = trimmed_badge.to_ascii_uppercase();
    let badge_text_w = scale_up_pct(
        measurer.measure_line_width(&upper, metrics.subtitle_font_size),
        BADGE_TEXT_SCALE_NUM,
    );
    badge_text_w.saturating_add(BADGE_CHIP_ALLOWANCE)
}

/// Computes container `title_w` (`label + inline subtitle`) and `header_min_w` (`<= MAX_HEADER_MIN_W`).
pub(crate) fn compute_container_header_layout(
    c: &Container,
    has_icon: bool,
    measurer: &dyn TextMeasurer,
    metrics: &LayoutMetrics,
    grid: i32,
) -> ContainerHeaderLayout {
    let (_, minimal_header) = resolve_container_badge_spec(&c.kind);
    let label_w = measurer.measure_line_width(&c.label, metrics.label_font_size);
    let subtitle_w = match c
        .subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(sub) => measurer
            .measure_line_width(&format!(" ({sub})"), metrics.subtitle_font_size)
            .saturating_add(SUBTITLE_FLEX_GAP),
        None => 0,
    };
    let title_w = label_w.saturating_add(subtitle_w);

    // Intentional Web Canvas / SVG parity trade-off (U5):
    // `badge_w` (and `FALLBACK_ICON_ALLOWANCE` when `!minimal_header && !has_icon`) is reserved in
    // Rust `header_min_w` for Web Canvas parity (`AwsContainerNode.tsx`), even though `p2a-export`
    // SVG does not draw kind badges. Keeping one Rust `header_min_w` preserves Canvas/SVG width parity.
    let badge_w = container_header_badge_allowance(c, measurer, metrics);
    let icon_allowance = if has_icon {
        metrics.container_header_icon_size.saturating_add(8)
    } else if !minimal_header {
        FALLBACK_ICON_ALLOWANCE
    } else {
        0
    };

    let header_label_w = scale_up_pct(label_w, BOLD_LABEL_SCALE_NUM);
    let raw_header_w = icon_allowance
        .saturating_add(header_label_w)
        .saturating_add(subtitle_w)
        .saturating_add(badge_w)
        .saturating_add(HEADER_CHROME_ALLOWANCE);
    let header_min_w = snap_up_to_grid(
        raw_header_w
            .min(MAX_HEADER_MIN_W)
            .max(metrics.container_min_w),
        grid,
    );

    ContainerHeaderLayout {
        title_w,
        header_min_w,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::text::ApproxTextMeasurer;

    fn sample_container(kind: ContainerKind, label: &str, subtitle: Option<&str>) -> Container {
        Container {
            id: "c1".to_string(),
            kind,
            label: label.to_string(),
            subtitle: subtitle.map(str::to_string),
            parent: None,
            icon_ref: None,
            border_style: None,
            metadata: BTreeMap::new(),
            iac: None,
            aws_ref: None,
        }
    }

    #[test]
    fn badge_allowance_matches_web_canvas_rules() {
        let m = ApproxTextMeasurer;
        let metrics = LayoutMetrics::icon_defaults();

        let grp = sample_container(ContainerKind::ComponentGroup, "Compute Tier", None);
        assert_eq!(container_header_badge_allowance(&grp, &m, &metrics), 0);

        let vpc_same = sample_container(ContainerKind::Vpc, "vpc", None);
        assert_eq!(container_header_badge_allowance(&vpc_same, &m, &metrics), 0);

        let ext_zone = sample_container(ContainerKind::ExternalZone, "GitHub & Review", None);
        assert!(container_header_badge_allowance(&ext_zone, &m, &metrics) > 0);

        let ext_custom = sample_container(
            ContainerKind::Custom("external_system".to_string()),
            "GitHub & Review",
            None,
        );
        assert!(
            container_header_badge_allowance(&ext_custom, &m, &metrics)
                > container_header_badge_allowance(&ext_zone, &m, &metrics)
        );
    }

    #[test]
    fn bold_and_badge_scaling_reserves_cross_platform_headroom() {
        let m = ApproxTextMeasurer;
        let metrics = LayoutMetrics::icon_defaults();

        let review = sample_container(
            ContainerKind::ExternalZone,
            "GitHub & Review",
            Some("Human review control"),
        );
        let review_layout = compute_container_header_layout(&review, false, &m, &metrics, 8);
        assert!(
            review_layout.header_min_w >= 432,
            "expected >= 432 for DejaVu Sans bold headroom, got {}",
            review_layout.header_min_w
        );

        let max_c = sample_container(
            ContainerKind::ExternalZone,
            "External Review Boundary Service",
            Some("Requires manual approval"),
        );
        let max_layout = compute_container_header_layout(&max_c, false, &m, &metrics, 8);
        assert_eq!(max_layout.header_min_w, MAX_HEADER_MIN_W);
    }
}
