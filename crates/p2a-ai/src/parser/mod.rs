//! Wire-contract parser enforcing `p2a_schema::parse_ai_wire_response` on every AI output.

mod aliases;
mod extract;
mod wire;

pub use aliases::normalize_enum_key;
pub use extract::{inspect_wire_truncation, TruncatedResponseDiagnostic, MAX_AI_RESPONSE_BYTES};
pub use wire::{extract_and_parse_wire_patch, AI_DESCRIPTION_BUDGET_EXCEEDED};
