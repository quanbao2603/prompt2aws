//! Pure deterministic Stage-1 build intent classifier (`Generate New` vs `Patch Existing`).
//!
//! Zero OS, clock, network, or LLM dependencies. Handles Vietnamese (accented & unaccented),
//! English, blank canvas, long specs, diagram-image reconstruction, and active element selection.

use crate::spec::fold_vietnamese_accents;

/// Stage-1 deterministic outcome for unified AI Architect build/edit requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildIntentDecision {
    /// Prompt clearly requests a brand-new standalone AWS architecture.
    GenerateNew(&'static str),
    /// Prompt clearly requests modifying/extending/fixing the active diagram.
    PatchExisting(&'static str),
    /// Deterministic rules cannot decide safely; caller may invoke a bounded LLM router.
    Ambiguous,
}

/// Non-semantic context signals supplied to [`classify_build_intent`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuildIntentInput {
    pub has_existing_elements: bool,
    pub has_selection: bool,
    pub has_images: bool,
    pub is_long_spec: bool,
}

const STRONG_NEW_PHRASES: &[&str] = &[
    "tu dau",
    "ve lai tu dau",
    "lam lai tu dau",
    "hoan toan moi",
    "bat dau lai",
    "from scratch",
    "brand new",
    "start fresh",
    "reconstruct this aws architecture diagram",
    "separate architecture",
];

const NEW_PHRASES: &[&str] = &[
    "tao kien truc moi",
    "kien truc moi",
    "so do moi",
    "he thong moi",
    "du an moi",
    "tao moi",
    "ve moi",
    "xay dung moi",
    "thiet ke moi",
    "new architecture",
    "create new",
    "create a new",
    "generate new",
    "generate a new",
    "build new",
    "build a new",
    "design new",
    "design a new",
    "fresh diagram",
    "new diagram",
    "new system",
    "new project",
];

const PATCH_PHRASES: &[&str] = &[
    "tao them",
    "ve them",
    "bo sung",
    "cap nhat",
    "chinh sua",
    "thay the",
    "go bo",
    "loai bo",
    "ket noi",
    "di chuyen",
    "nang cap",
    "toi uu",
    "mo rong",
    "khac phuc",
    "sua loi",
    "hien tai",
    "hien co",
    "so do nay",
    "kien truc nay",
    "fix well-architected",
    "in front of",
    "behind ",
    "current architecture",
    "this architecture",
    "this diagram",
    "existing ",
    "them ",
    "sua ",
    "doi ",
    "xoa ",
    "noi ",
    "add ",
    "append ",
    "extend ",
    "update ",
    "modify ",
    "change ",
    "replace ",
    "remove ",
    "delete ",
    "connect ",
    "attach ",
    "wire ",
    "move ",
    "reparent ",
    "rename ",
    "refactor ",
    "upgrade ",
    "harden ",
    "fix ",
];

fn normalize_folded_prompt(raw: &str) -> String {
    let folded = fold_vietnamese_accents(raw).to_ascii_lowercase();
    let collapsed = folded.split_whitespace().collect::<Vec<_>>().join(" ");
    format!(" {collapsed} ")
}

fn contains_any(padded: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| padded.contains(phrase))
}

/// Classifies a unified build/edit request into `GenerateNew`, `PatchExisting`, or `Ambiguous`.
pub fn classify_build_intent(user_prompt: &str, input: BuildIntentInput) -> BuildIntentDecision {
    if !input.has_existing_elements {
        return BuildIntentDecision::GenerateNew("empty_canvas");
    }
    if input.is_long_spec {
        return BuildIntentDecision::GenerateNew("long_spec");
    }

    let padded = normalize_folded_prompt(user_prompt);
    let has_strong_new = contains_any(&padded, STRONG_NEW_PHRASES);
    let has_add_more_guard = padded.contains(" tao them ") || padded.contains(" ve them ");
    let has_new = !has_add_more_guard && (has_strong_new || contains_any(&padded, NEW_PHRASES));
    let has_patch = contains_any(&padded, PATCH_PHRASES);

    if has_strong_new || (has_new && !has_patch) {
        return BuildIntentDecision::GenerateNew("explicit_new_prompt");
    }
    if has_patch {
        return BuildIntentDecision::PatchExisting("explicit_patch_prompt");
    }
    if input.has_images {
        return BuildIntentDecision::GenerateNew("diagram_image_reconstruction");
    }
    if input.has_selection {
        return BuildIntentDecision::PatchExisting("active_selection");
    }
    BuildIntentDecision::Ambiguous
}

#[cfg(test)]
mod tests {
    use super::*;

    fn existing() -> BuildIntentInput {
        BuildIntentInput {
            has_existing_elements: true,
            ..Default::default()
        }
    }

    #[test]
    fn blank_canvas_and_long_spec_always_generate_new() {
        assert_eq!(
            classify_build_intent("Add CloudFront", BuildIntentInput::default()),
            BuildIntentDecision::GenerateNew("empty_canvas")
        );
        assert_eq!(
            classify_build_intent(
                "Add Redis to my existing app",
                BuildIntentInput {
                    has_existing_elements: true,
                    is_long_spec: true,
                    ..Default::default()
                }
            ),
            BuildIntentDecision::GenerateNew("long_spec")
        );
    }

    #[test]
    fn vietnamese_and_english_explicit_new_vs_patch() {
        for p in [
            "Tạo kiến trúc mới cho hệ thống bán hàng",
            "tao kien truc moi AWS serverless",
            "Vẽ lại từ đầu hệ thống e-commerce",
            "Build a new 3-tier web app on AWS",
            "Create a brand new data lake from scratch",
            "Reconstruct this AWS architecture diagram.",
        ] {
            assert_eq!(
                classify_build_intent(p, existing()),
                BuildIntentDecision::GenerateNew("explicit_new_prompt"),
                "expected GenerateNew for: {p}"
            );
        }

        for p in [
            "Tạo thêm SQS và Lambda worker",
            "Thêm CloudFront và WAF phía trước ALB",
            "Bo sung Multi-AZ RDS cho so do nay",
            "Sửa lỗi bảo mật cho Lambda hiện tại",
            "Add Redis cache behind app tier",
            "Fix Well-Architected finding REL-LAMBDA-FAILURE-001",
            "Connect API Gateway to DynamoDB",
        ] {
            assert_eq!(
                classify_build_intent(p, existing()),
                BuildIntentDecision::PatchExisting("explicit_patch_prompt"),
                "expected PatchExisting for: {p}"
            );
        }
    }

    #[test]
    fn image_selection_and_ambiguous_fallbacks() {
        assert_eq!(
            classify_build_intent(
                "Architecture diagram",
                BuildIntentInput {
                    has_existing_elements: true,
                    has_images: true,
                    ..Default::default()
                }
            ),
            BuildIntentDecision::GenerateNew("diagram_image_reconstruction")
        );
        assert_eq!(
            classify_build_intent(
                "Make it resilient",
                BuildIntentInput {
                    has_existing_elements: true,
                    has_selection: true,
                    ..Default::default()
                }
            ),
            BuildIntentDecision::PatchExisting("active_selection")
        );
        assert_eq!(
            classify_build_intent(
                "Hệ thống e-commerce gồm API Gateway, Lambda, DynamoDB",
                existing()
            ),
            BuildIntentDecision::Ambiguous
        );
    }
}
