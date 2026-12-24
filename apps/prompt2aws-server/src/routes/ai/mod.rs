//! AI proposal, generation, ask, distill, and chat history HTTP routes.

mod ask;
mod build;
mod commit;
mod distill;
mod long_spec;
mod messages;
mod propose;

use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use axum::Router;

use crate::runtime_support::AI_VISION_MAX_BODY_BYTES;
use crate::state::ServerState;

pub(super) fn router() -> Router<ServerState> {
    Router::new()
        .route(
            "/documents/generate",
            post(propose::ai_generate_handler)
                .layer(DefaultBodyLimit::max(AI_VISION_MAX_BODY_BYTES)),
        )
        .route(
            "/documents/{id}/ai/propose",
            post(propose::ai_propose_handler)
                .layer(DefaultBodyLimit::max(AI_VISION_MAX_BODY_BYTES)),
        )
        .route("/documents/{id}/ai/ask", post(ask::ai_ask_handler))
        .route("/documents/{id}/ai/commit", post(commit::ai_commit_handler))
        .route(
            "/documents/{id}/ai/messages",
            get(messages::list_ai_messages_handler).delete(messages::clear_ai_messages_handler),
        )
        .route("/ai/distill-spec", post(distill::ai_distill_spec_handler))
}
