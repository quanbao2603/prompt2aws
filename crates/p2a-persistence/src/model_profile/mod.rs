//! Custom AI model profile stores and contract validators (`WL-2`, `ADR-023`).
//!
//! Stores non-secret profile metadata in SQLite (`ModelProfileMetadataRepository`) or RAM,
//! and per-profile API keys exclusively in [`p2a_ports::SecretStore`].

pub mod contract;
pub mod memory_store;
pub mod persistent_store;

pub use contract::{
    assert_storage_mode, normalize_profile_read, protocol_secret_key, validate_profile_id,
};
pub use memory_store::InMemoryModelProfileStore;
pub use persistent_store::PersistentModelProfileStore;
