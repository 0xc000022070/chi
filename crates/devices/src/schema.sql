CREATE TABLE IF NOT EXISTS apps (
  org_id INTEGER NOT NULL,
  repo_id INTEGER NOT NULL,
  pipeline TEXT NOT NULL,
  app_id TEXT NOT NULL,
  platform TEXT NOT NULL,
  env TEXT NOT NULL,
  PRIMARY KEY (repo_id, pipeline, app_id)
);
CREATE TABLE IF NOT EXISTS devices (
  id TEXT PRIMARY KEY,
  label TEXT NOT NULL,
  platform TEXT NOT NULL,
  kind TEXT NOT NULL,
  host TEXT NOT NULL,
  reach TEXT NOT NULL,
  held TEXT NOT NULL DEFAULT '',
  online INTEGER NOT NULL,
  seen_at INTEGER,
  listed_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS installs (
  device_id TEXT NOT NULL,
  platform TEXT NOT NULL,
  host TEXT NOT NULL,
  app_id TEXT NOT NULL,
  env TEXT NOT NULL,
  version_name TEXT NOT NULL,
  version_code TEXT,
  build_id INTEGER,
  seen_at INTEGER NOT NULL,
  source TEXT NOT NULL,
  PRIMARY KEY (device_id, app_id)
);
CREATE TABLE IF NOT EXISTS builds (
  build_id INTEGER NOT NULL,
  org_id INTEGER NOT NULL,
  repo_id INTEGER NOT NULL,
  app_id TEXT NOT NULL,
  version TEXT NOT NULL,
  artifact TEXT NOT NULL,
  at INTEGER NOT NULL,
  PRIMARY KEY (build_id, app_id)
);
CREATE INDEX IF NOT EXISTS builds_by_app ON builds (app_id, build_id);
CREATE TABLE IF NOT EXISTS attempts (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  device_id TEXT NOT NULL,
  app_id TEXT NOT NULL,
  build_id INTEGER NOT NULL,
  requester TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'running',
  message TEXT NOT NULL DEFAULT '',
  started_at INTEGER NOT NULL,
  finished_at INTEGER
);
CREATE INDEX IF NOT EXISTS attempts_by_org ON attempts (org_id, id);
