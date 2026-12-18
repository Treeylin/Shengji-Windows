-- Mac 74 MeetingGlossary local choices: a decision made inside one meeting
-- ("keep original" / chosen spelling) must not rewrite the shared term library.
CREATE TABLE IF NOT EXISTS term_choices(
  meeting_id TEXT NOT NULL REFERENCES meetings ON DELETE CASCADE,
  key TEXT NOT NULL,
  target TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY(meeting_id,key)
);
PRAGMA user_version=9;
