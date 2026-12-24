use std::collections::{BTreeMap, BTreeSet};

use p2a_schema::{Annotation, AnnotationKind, ArchitecturePage};

use crate::geometry::{snap_up_to_grid, IntSize};
use crate::limits::LayoutLimits;
use crate::metrics::LayoutMetrics;
use crate::scene::overrides::ParsedOverrides;
use crate::text::{wrap_text, TextMeasurer};

use super::{highest_collapsed_ancestor, SceneAnnotation};

pub(super) struct AnnotationBuildCtx<'a> {
    pub page: &'a ArchitecturePage,
    pub overrides: &'a ParsedOverrides,
    pub metrics: &'a LayoutMetrics,
    pub grid: i32,
    pub limits: &'a LayoutLimits,
    pub measurer: &'a dyn TextMeasurer,
    pub container_parent_map: &'a BTreeMap<String, Option<String>>,
    pub collapsed_containers: &'a BTreeSet<String>,
}

pub(super) fn build_annotations(
    ctx: &AnnotationBuildCtx<'_>,
    hidden_ids: &mut BTreeSet<String>,
) -> BTreeMap<String, SceneAnnotation> {
    let mut annotations: BTreeMap<String, SceneAnnotation> = BTreeMap::new();
    for a in &ctx.page.topology.annotations {
        if highest_collapsed_ancestor(
            a.parent.as_deref(),
            ctx.collapsed_containers,
            ctx.container_parent_map,
            ctx.limits.max_nesting_depth,
        )
        .is_some()
        {
            hidden_ids.insert(a.id.clone());
            continue;
        }
        let ov = ctx
            .overrides
            .annotations
            .get(&a.id)
            .cloned()
            .unwrap_or_default();
        let (lines, size) = measure_annotation(a, ov.w, ov.h, ctx);
        annotations.insert(
            a.id.clone(),
            SceneAnnotation {
                id: a.id.clone(),
                kind: a.kind,
                parent: a.parent.clone(),
                attach_to: a.attach_to.clone(),
                lines,
                size,
                ov,
            },
        );
    }
    annotations
}

fn measure_annotation(
    ann: &Annotation,
    pinned_w: Option<i32>,
    pinned_h: Option<i32>,
    ctx: &AnnotationBuildCtx<'_>,
) -> (Vec<String>, IntSize) {
    match ann.kind {
        AnnotationKind::Note => measure_note(ann, pinned_w, pinned_h, ctx),
        AnnotationKind::Callout => measure_callout(ann, pinned_w, pinned_h, ctx),
        AnnotationKind::Legend => measure_legend(ann, pinned_w, pinned_h, ctx),
    }
}

fn measure_note(
    ann: &Annotation,
    pinned_w: Option<i32>,
    pinned_h: Option<i32>,
    ctx: &AnnotationBuildCtx<'_>,
) -> (Vec<String>, IntSize) {
    if !ann.text.contains('\n') {
        let wrapped = wrap_text(
            &ann.text,
            pinned_w.unwrap_or(ctx.metrics.annotation_default_w),
            ctx.metrics.label_font_size,
            ctx.metrics.label_line_height,
            ctx.limits.max_label_lines,
            ctx.measurer,
        );
        let w = pinned_w.unwrap_or_else(|| {
            snap_up_to_grid(
                (wrapped.width + 16).max(ctx.metrics.annotation_default_w),
                ctx.grid,
            )
        });
        let h = pinned_h.unwrap_or_else(|| {
            snap_up_to_grid(
                (wrapped.height + 12).max(ctx.metrics.annotation_default_h),
                ctx.grid,
            )
        });
        return (wrapped.lines, IntSize::new(w, h));
    }

    let min_w = ctx.metrics.annotation_default_w;
    let wrap_w = pinned_w.map(|w| (w - 16).max(64)).unwrap_or(min_w);
    let (lines, content_w, content_h) = split_and_wrap_lines(&ann.text, wrap_w, ctx);
    let w = pinned_w.unwrap_or_else(|| snap_up_to_grid((content_w + 16).max(min_w), ctx.grid));
    let h = pinned_h.unwrap_or_else(|| {
        snap_up_to_grid(
            (content_h + 12).max(ctx.metrics.annotation_default_h),
            ctx.grid,
        )
    });
    (lines, IntSize::new(w, h))
}

fn measure_callout(
    ann: &Annotation,
    pinned_w: Option<i32>,
    pinned_h: Option<i32>,
    ctx: &AnnotationBuildCtx<'_>,
) -> (Vec<String>, IntSize) {
    let min_w = ctx.metrics.annotation_default_w.max(200);
    let min_h = ctx.metrics.annotation_default_h.max(56);
    let pad_x = 24;
    let pad_y = 32;
    let wrap_w = pinned_w
        .map(|w| (w - pad_x).max(64))
        .unwrap_or(min_w - pad_x);
    let (lines, content_w, content_h) = split_and_wrap_lines(&ann.text, wrap_w, ctx);
    let w = pinned_w.unwrap_or_else(|| snap_up_to_grid((content_w + pad_x).max(min_w), ctx.grid));
    let h = pinned_h.unwrap_or_else(|| snap_up_to_grid((content_h + pad_y).max(min_h), ctx.grid));
    (lines, IntSize::new(w, h))
}

fn measure_legend(
    ann: &Annotation,
    pinned_w: Option<i32>,
    pinned_h: Option<i32>,
    ctx: &AnnotationBuildCtx<'_>,
) -> (Vec<String>, IntSize) {
    let min_w = ctx.metrics.annotation_default_w.max(180);
    let max_auto_w = 320;
    let pad_x = 20;
    let pad_y = 38;
    let longest_raw_w = ann
        .text
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            ctx.measurer
                .measure_line_width(l, ctx.metrics.label_font_size)
        })
        .max()
        .unwrap_or(0);
    let wrap_w = pinned_w
        .map(|w| (w - pad_x).max(64))
        .unwrap_or_else(|| longest_raw_w.clamp(min_w - pad_x, max_auto_w - pad_x));
    let (lines, content_w, content_h) = split_and_wrap_lines(&ann.text, wrap_w, ctx);
    let w = pinned_w
        .unwrap_or_else(|| snap_up_to_grid((content_w + pad_x).clamp(min_w, max_auto_w), ctx.grid));
    let h = pinned_h.unwrap_or_else(|| snap_up_to_grid((content_h + pad_y).max(64), ctx.grid));
    (lines, IntSize::new(w, h))
}

fn split_and_wrap_lines(
    text: &str,
    wrap_w: i32,
    ctx: &AnnotationBuildCtx<'_>,
) -> (Vec<String>, i32, i32) {
    let mut lines = Vec::new();
    let mut max_line_w = 0;
    for raw_line in text.split('\n') {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let wrapped = wrap_text(
            trimmed,
            wrap_w,
            ctx.metrics.label_font_size,
            ctx.metrics.label_line_height,
            ctx.limits.max_label_lines,
            ctx.measurer,
        );
        max_line_w = max_line_w.max(wrapped.width);
        lines.extend(wrapped.lines);
    }
    let total_h = i32::try_from(lines.len())
        .unwrap_or(i32::MAX / 4)
        .saturating_mul(ctx.metrics.label_line_height.max(1));
    (lines, max_line_w, total_h)
}
