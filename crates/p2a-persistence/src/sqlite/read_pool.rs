//! Bounded round-robin read-only SQLite connection pool (`CORE-P1-2`).

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OpenFlags};

use crate::error::{persistence_error_codes, PersistenceError};

pub(super) struct ReadOnlyPool {
    conns: Vec<Mutex<Connection>>,
    next: AtomicUsize,
}

impl ReadOnlyPool {
    pub(super) fn open(path: &Path, size: usize) -> Result<Self, PersistenceError> {
        let count = size.clamp(2, 4);
        let mut conns = Vec::with_capacity(count);
        for _ in 0..count {
            let conn = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            conn.execute_batch(
                "PRAGMA query_only = ON;
                 PRAGMA foreign_keys = ON;
                 PRAGMA busy_timeout = 5000;
                 PRAGMA temp_store = MEMORY;
                 PRAGMA cache_size = -16000;",
            )?;
            conns.push(Mutex::new(conn));
        }
        Ok(Self {
            conns,
            next: AtomicUsize::new(0),
        })
    }

    pub(super) fn acquire(&self) -> Result<MutexGuard<'_, Connection>, PersistenceError> {
        let len = self.conns.len();
        let start = self.next.fetch_add(1, Ordering::Relaxed) % len;
        for offset in 0..len {
            if let Ok(guard) = self.conns[(start + offset) % len].try_lock() {
                return Ok(guard);
            }
        }
        self.conns[start].lock().map_err(|_| {
            PersistenceError::coded(
                persistence_error_codes::DB_OPEN_FAILED,
                "SQLite read pool mutex poisoned",
            )
        })
    }

    pub(super) fn primary(&self) -> Result<MutexGuard<'_, Connection>, PersistenceError> {
        self.conns[0].lock().map_err(|_| {
            PersistenceError::coded(
                persistence_error_codes::DB_OPEN_FAILED,
                "SQLite read pool mutex poisoned",
            )
        })
    }
}
