-- JOB-02: persistent queue priority and FIFO sequence.
-- Old libraries: every existing row gets the default auto priority (50) and a
-- stable FIFO sequence from its insertion rowid; interactive kinds are
-- backfilled to 80 so already-queued user work keeps running ahead of automatic
-- post-meeting jobs.
ALTER TABLE jobs ADD COLUMN priority INTEGER NOT NULL DEFAULT 50;
ALTER TABLE jobs ADD COLUMN enqueue_seq INTEGER NOT NULL DEFAULT 0;
UPDATE jobs SET enqueue_seq = rowid WHERE enqueue_seq = 0;
UPDATE jobs SET priority = 80 WHERE kind IN ('minutes','minutes_multi','proof','dedupe','reidentify','vision','import','title');
PRAGMA user_version=4;
