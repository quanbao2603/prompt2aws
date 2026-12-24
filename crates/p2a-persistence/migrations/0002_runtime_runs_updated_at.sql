-- prompt2aws local-first SQLite schema migration v2
-- Adds updated_at_epoch_secs column to runtime_runs for atomic CAS status transitions.

ALTER TABLE runtime_runs ADD COLUMN updated_at_epoch_secs INTEGER;
