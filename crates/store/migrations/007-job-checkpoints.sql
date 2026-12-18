-- JOB-06: verified, attempt-scoped job checkpoints.
-- The old `checkpoints` table (001) remains for compatibility; this table adds
-- explicit attempt/step/part keys, output SHA-256, verified state and both file
-- and inline JSON payloads for retry reuse across attempts.
CREATE TABLE IF NOT EXISTS job_checkpoints(
  job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
  attempt INTEGER NOT NULL,
  step TEXT NOT NULL,
  part_key TEXT NOT NULL,
  input_hash TEXT NOT NULL,
  output_sha256 TEXT NOT NULL,
  verified INTEGER NOT NULL DEFAULT 0,
  data_path TEXT,
  data_json TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY(job_id, attempt, step, part_key)
);
CREATE INDEX IF NOT EXISTS job_checkpoints_reuse
  ON job_checkpoints(job_id, step, part_key, input_hash, verified);
CREATE INDEX IF NOT EXISTS job_checkpoints_job
  ON job_checkpoints(job_id, attempt);
PRAGMA user_version=7;
