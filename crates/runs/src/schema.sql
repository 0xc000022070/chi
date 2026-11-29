CREATE TABLE IF NOT EXISTS runs (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  repo_id INTEGER NOT NULL,
  kind TEXT NOT NULL,
  name TEXT NOT NULL,
  spec TEXT NOT NULL DEFAULT '',
  commit_sha TEXT NOT NULL,
  branch TEXT NOT NULL,
  trigger TEXT NOT NULL,
  status TEXT NOT NULL,
  builder TEXT NOT NULL DEFAULT '',
  system TEXT NOT NULL DEFAULT '',
  note TEXT NOT NULL DEFAULT '',
  build_id INTEGER,
  queued_at INTEGER NOT NULL,
  started_at INTEGER,
  finished_at INTEGER
);
CREATE INDEX IF NOT EXISTS runs_by_status ON runs (status, id);
CREATE INDEX IF NOT EXISTS runs_listing ON runs (org_id, id);
