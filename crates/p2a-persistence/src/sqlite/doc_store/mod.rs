//! Cohesive document, history-cursor, and immutable version snapshot store (`ADR-023`).

mod doc_rows;
mod documents;
mod documents_commits;
mod history_cursor;
mod versions;

pub use documents::SqliteDocumentRepo;
pub use versions::SqliteVersionRepo;
