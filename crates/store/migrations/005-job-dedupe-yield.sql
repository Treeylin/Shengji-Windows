-- JOB-02: dedupe_key backfill + global active single-flight + running-job yield flag.
-- `dedupe_key` itself was added in 003; every legacy row is filled here from its
-- spec key (jobs.md §1.3).
UPDATE jobs SET dedupe_key = CASE
  WHEN kind IN ('post_meeting','minutes') THEN kind || ':' || meeting_id || ':' || model
  WHEN kind = 'title' THEN 'title:' || meeting_id
  WHEN kind IN ('proof','dedupe','reidentify') THEN kind || ':' ||
    COALESCE(
      CASE WHEN json_valid(params_json) THEN json_extract(params_json,'$.versionId') END,
      meeting_id
    )
  WHEN kind = 'vision' THEN 'vision:' || meeting_id || ':' ||
    COALESCE(
      CASE WHEN json_valid(params_json) THEN json_extract(params_json,'$.entryId') END,
      id
    )
  WHEN kind = 'minutes_multi' THEN 'minutes_multi:single'
  WHEN kind = 'import' THEN 'import:' ||
    COALESCE(
      NULLIF(CASE WHEN json_valid(params_json) THEN json_extract(params_json,'$.sourceSha256') END, ''),
      'legacy:' || meeting_id
    )
  ELSE kind || ':' || meeting_id || ':' || model
END
WHERE dedupe_key IS NULL OR dedupe_key = '';

-- Old v4 only had UNIQUE(meeting_id,kind,model), so a few kinds could already
-- have multiple active rows for the same spec key (notably minutes_multi across
-- different anchor meetings, title across models, and import across meetings).
-- Keep the earliest row canonical and suffix the others with their job id so
-- the global live index can be created without cancelling or losing any job.
UPDATE jobs SET dedupe_key = dedupe_key || ':' || id
WHERE id IN (
  SELECT id FROM (
    SELECT id, ROW_NUMBER() OVER (
      PARTITION BY dedupe_key
      ORDER BY enqueue_seq ASC, created_at ASC, id ASC
    ) AS rn
    FROM jobs
    WHERE dedupe_key IS NOT NULL AND stage NOT IN ('complete','failed','cancelled')
  ) WHERE rn > 1
);

DROP INDEX IF EXISTS job_live;
CREATE UNIQUE INDEX IF NOT EXISTS job_dedupe_live
  ON jobs(dedupe_key)
  WHERE dedupe_key IS NOT NULL AND stage NOT IN ('complete','failed','cancelled');

-- Host-published yield flag consumed by the worker process at safe checkpoints.
-- The worker also checks its own scheduler_block_reason() for in-process work.
ALTER TABLE jobs ADD COLUMN yield_requested INTEGER NOT NULL DEFAULT 0;

-- Direct inserts (static Mac import jobs, tests, legacy code paths) still get a
-- dedupe key; if an active key would collide the INSERT fails on the index.
CREATE TRIGGER IF NOT EXISTS job_dedupe_fill
AFTER INSERT ON jobs
WHEN NEW.dedupe_key IS NULL
BEGIN
  UPDATE jobs SET dedupe_key = CASE
    WHEN NEW.kind IN ('post_meeting','minutes') THEN NEW.kind || ':' || NEW.meeting_id || ':' || NEW.model
    WHEN NEW.kind = 'title' THEN 'title:' || NEW.meeting_id
    WHEN NEW.kind IN ('proof','dedupe','reidentify') THEN NEW.kind || ':' ||
      COALESCE(
        CASE WHEN json_valid(NEW.params_json) THEN json_extract(NEW.params_json,'$.versionId') END,
        NEW.meeting_id
      )
    WHEN NEW.kind = 'vision' THEN 'vision:' || NEW.meeting_id || ':' ||
      COALESCE(
        CASE WHEN json_valid(NEW.params_json) THEN json_extract(NEW.params_json,'$.entryId') END,
        NEW.id
      )
    WHEN NEW.kind = 'minutes_multi' THEN 'minutes_multi:single'
    WHEN NEW.kind = 'import' THEN 'import:' ||
      COALESCE(
        NULLIF(CASE WHEN json_valid(NEW.params_json) THEN json_extract(NEW.params_json,'$.sourceSha256') END, ''),
        'legacy:' || NEW.meeting_id
      )
    ELSE NEW.kind || ':' || NEW.meeting_id || ':' || NEW.model
  END WHERE id = NEW.id;
END;

PRAGMA user_version=5;
