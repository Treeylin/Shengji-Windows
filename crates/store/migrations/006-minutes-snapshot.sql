-- AI-04: stored freshness snapshot for active Minutes (input snapshot hash).
-- Legacy rows keep NULL; reads fall back to doc/template checks and report
-- stale=false unless the active doc or template snapshot obviously changed.
ALTER TABLE minutes ADD COLUMN snapshot_hash TEXT;
PRAGMA user_version=6;
