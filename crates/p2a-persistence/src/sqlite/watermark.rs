//! `WorkspaceWatermarkPort` SQLite implementation (`ADR-023`).

use p2a_ports::{PortError, WorkspaceWatermarkPort};

use super::SqliteDbHandle;

/// Narrow repository reading O(1) SQLite WAL change watermarks.
#[derive(Debug, Clone)]
pub struct SqliteWatermarkRepo {
    db: SqliteDbHandle,
}

impl SqliteWatermarkRepo {
    pub fn new(db: SqliteDbHandle) -> Self {
        Self { db }
    }
}

impl WorkspaceWatermarkPort for SqliteWatermarkRepo {
    fn workspace_change_watermark(&self) -> Result<(u64, u64), PortError> {
        self.db.workspace_change_watermark()
    }
}
