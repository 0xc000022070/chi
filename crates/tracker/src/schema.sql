CREATE TABLE IF NOT EXISTS projects (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  prefix TEXT NOT NULL,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  lead INTEGER,
  status TEXT NOT NULL DEFAULT 'active',
  target_date TEXT NOT NULL DEFAULT '',
  repo_id INTEGER,
  next_number INTEGER NOT NULL DEFAULT 1,
  linear_id TEXT UNIQUE,
  created_at INTEGER NOT NULL,
  cycle_weeks INTEGER NOT NULL DEFAULT 0,
  cycle_start TEXT NOT NULL DEFAULT '',
  estimates TEXT NOT NULL DEFAULT '',
  sla INTEGER NOT NULL DEFAULT 0,
  UNIQUE (org_id, prefix)
);
CREATE TABLE IF NOT EXISTS team_states (
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  status TEXT NOT NULL,
  name TEXT NOT NULL,
  PRIMARY KEY (project_id, status)
);
-- projects rows are what Linear calls teams; plans are Linear's projects.
CREATE TABLE IF NOT EXISTS plans (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  name TEXT NOT NULL,
  summary TEXT NOT NULL DEFAULT '',
  description TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'planned',
  priority INTEGER NOT NULL DEFAULT 0,
  health TEXT NOT NULL DEFAULT '',
  lead INTEGER,
  team_id INTEGER REFERENCES projects(id) ON DELETE SET NULL,
  start_date TEXT NOT NULL DEFAULT '',
  target_date TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  linear_id TEXT UNIQUE,
  UNIQUE (org_id, name)
);
CREATE TABLE IF NOT EXISTS plan_updates (
  id INTEGER PRIMARY KEY,
  plan_id INTEGER NOT NULL REFERENCES plans(id) ON DELETE CASCADE,
  author INTEGER,
  health TEXT NOT NULL,
  body TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  linear_id TEXT UNIQUE
);
CREATE TABLE IF NOT EXISTS plan_subscriptions (
  plan_id INTEGER NOT NULL REFERENCES plans(id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL,
  PRIMARY KEY (plan_id, user_id)
);
CREATE TABLE IF NOT EXISTS plan_blocks (
  plan_id INTEGER NOT NULL REFERENCES plans(id) ON DELETE CASCADE,
  blocked_id INTEGER NOT NULL REFERENCES plans(id) ON DELETE CASCADE,
  PRIMARY KEY (plan_id, blocked_id)
);
CREATE TABLE IF NOT EXISTS plan_milestones (
  id INTEGER PRIMARY KEY,
  plan_id INTEGER NOT NULL REFERENCES plans(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  target_date TEXT NOT NULL DEFAULT '',
  linear_id TEXT UNIQUE,
  UNIQUE (plan_id, name)
);
CREATE TABLE IF NOT EXISTS initiatives (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'planned',
  owner INTEGER,
  target_date TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  linear_id TEXT UNIQUE,
  UNIQUE (org_id, name)
);
CREATE TABLE IF NOT EXISTS initiative_plans (
  initiative_id INTEGER NOT NULL REFERENCES initiatives(id) ON DELETE CASCADE,
  plan_id INTEGER NOT NULL REFERENCES plans(id) ON DELETE CASCADE,
  PRIMARY KEY (initiative_id, plan_id)
);
CREATE TABLE IF NOT EXISTS cycles (
  id INTEGER PRIMARY KEY,
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  number INTEGER NOT NULL,
  name TEXT NOT NULL DEFAULT '',
  starts_on TEXT NOT NULL,
  ends_on TEXT NOT NULL,
  linear_id TEXT UNIQUE,
  UNIQUE (project_id, number)
);
CREATE TABLE IF NOT EXISTS milestones (
  id INTEGER PRIMARY KEY,
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  target_date TEXT NOT NULL DEFAULT '',
  linear_id TEXT UNIQUE,
  UNIQUE (project_id, name)
);
CREATE TABLE IF NOT EXISTS issues (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  project_id INTEGER NOT NULL REFERENCES projects(id),
  number INTEGER NOT NULL,
  title TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'backlog',
  priority INTEGER NOT NULL DEFAULT 0,
  estimate INTEGER,
  assignee INTEGER,
  creator INTEGER,
  parent_id INTEGER REFERENCES issues(id) ON DELETE SET NULL,
  milestone_id INTEGER REFERENCES milestones(id) ON DELETE SET NULL,
  due_date TEXT NOT NULL DEFAULT '',
  error_ref INTEGER,
  sort REAL NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  completed_at INTEGER,
  linear_id TEXT UNIQUE,
  plan_id INTEGER REFERENCES plans(id) ON DELETE SET NULL,
  cycle_id INTEGER REFERENCES cycles(id) ON DELETE SET NULL,
  plan_milestone_id INTEGER REFERENCES plan_milestones(id) ON DELETE SET NULL,
  archived_at INTEGER,
  repeat TEXT NOT NULL DEFAULT '',
  repeat_next TEXT NOT NULL DEFAULT '',
  UNIQUE (project_id, number)
);
CREATE INDEX IF NOT EXISTS issues_by_org ON issues (org_id, updated_at);
CREATE INDEX IF NOT EXISTS issues_by_parent ON issues (parent_id);
CREATE UNIQUE INDEX IF NOT EXISTS issues_one_per_error ON issues (org_id, error_ref) WHERE error_ref IS NOT NULL;
CREATE TABLE IF NOT EXISTS labels (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  name TEXT NOT NULL COLLATE NOCASE,
  color TEXT NOT NULL DEFAULT '#8a8f98',
  UNIQUE (org_id, name)
);
CREATE TABLE IF NOT EXISTS issue_labels (
  issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  label_id INTEGER NOT NULL REFERENCES labels(id) ON DELETE CASCADE,
  PRIMARY KEY (issue_id, label_id)
);
CREATE TABLE IF NOT EXISTS relations (
  id INTEGER PRIMARY KEY,
  issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,
  other_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  UNIQUE (issue_id, kind, other_id)
);
CREATE TABLE IF NOT EXISTS comments (
  id INTEGER PRIMARY KEY,
  issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  author INTEGER,
  body TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  linear_id TEXT UNIQUE
);
CREATE INDEX IF NOT EXISTS comments_by_issue ON comments (issue_id, id);
CREATE TABLE IF NOT EXISTS reactions (
  comment_id INTEGER NOT NULL REFERENCES comments(id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL,
  emoji TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (comment_id, user_id, emoji)
);
CREATE TABLE IF NOT EXISTS history (
  id INTEGER PRIMARY KEY,
  issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  actor INTEGER,
  field TEXT NOT NULL,
  old TEXT NOT NULL,
  new TEXT NOT NULL,
  at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS history_by_issue ON history (issue_id, id);
CREATE TABLE IF NOT EXISTS documents (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL,
  title TEXT NOT NULL,
  body TEXT NOT NULL DEFAULT '',
  author INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  linear_id TEXT UNIQUE
);
CREATE TABLE IF NOT EXISTS attachments (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  issue_id INTEGER REFERENCES issues(id) ON DELETE CASCADE,
  title TEXT NOT NULL,
  url TEXT NOT NULL DEFAULT '',
  file TEXT NOT NULL DEFAULT '',
  mime TEXT NOT NULL DEFAULT '',
  size INTEGER NOT NULL DEFAULT 0,
  uploader INTEGER,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS attachments_by_issue ON attachments (issue_id);
CREATE TABLE IF NOT EXISTS templates (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  name TEXT NOT NULL,
  title TEXT NOT NULL DEFAULT '',
  description TEXT NOT NULL DEFAULT '',
  fields TEXT NOT NULL DEFAULT '{}',
  UNIQUE (org_id, name)
);
CREATE TABLE IF NOT EXISTS views (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  owner INTEGER NOT NULL,
  name TEXT NOT NULL,
  query TEXT NOT NULL,
  layout TEXT NOT NULL DEFAULT 'list',
  shared INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS notifications (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  user_id INTEGER NOT NULL,
  issue_id INTEGER REFERENCES issues(id) ON DELETE CASCADE,
  actor INTEGER,
  text TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  read_at INTEGER
);
CREATE INDEX IF NOT EXISTS notifications_by_user ON notifications (user_id, org_id, id);
CREATE TABLE IF NOT EXISTS team_members (
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL,
  PRIMARY KEY (project_id, user_id)
);
CREATE TABLE IF NOT EXISTS muted (
  org_id INTEGER NOT NULL,
  user_id INTEGER NOT NULL,
  kind TEXT NOT NULL,
  PRIMARY KEY (org_id, user_id, kind)
);
CREATE TABLE IF NOT EXISTS subscriptions (
  issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL,
  PRIMARY KEY (issue_id, user_id)
);
CREATE TABLE IF NOT EXISTS links (
  id INTEGER PRIMARY KEY,
  issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,
  url TEXT NOT NULL,
  title TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT '',
  at INTEGER NOT NULL,
  UNIQUE (issue_id, url)
);
CREATE TABLE IF NOT EXISTS customers (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  name TEXT NOT NULL,
  domain TEXT NOT NULL DEFAULT '',
  tier TEXT NOT NULL DEFAULT '',
  revenue INTEGER NOT NULL DEFAULT 0,
  size INTEGER NOT NULL DEFAULT 0,
  owner INTEGER,
  created_at INTEGER NOT NULL,
  linear_id TEXT UNIQUE,
  UNIQUE (org_id, name)
);
CREATE TABLE IF NOT EXISTS customer_requests (
  id INTEGER PRIMARY KEY,
  customer_id INTEGER NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
  issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  body TEXT NOT NULL DEFAULT '',
  author INTEGER,
  created_at INTEGER NOT NULL,
  linear_id TEXT UNIQUE
);
CREATE INDEX IF NOT EXISTS customer_requests_by_issue ON customer_requests (issue_id);
CREATE VIRTUAL TABLE IF NOT EXISTS issues_fts USING fts5(title, description, content='issues', content_rowid='id');
CREATE TRIGGER IF NOT EXISTS issues_ai AFTER INSERT ON issues BEGIN
  INSERT INTO issues_fts (rowid, title, description) VALUES (new.id, new.title, new.description);
END;
CREATE TRIGGER IF NOT EXISTS issues_ad AFTER DELETE ON issues BEGIN
  INSERT INTO issues_fts (issues_fts, rowid, title, description) VALUES ('delete', old.id, old.title, old.description);
END;
CREATE TRIGGER IF NOT EXISTS issues_au AFTER UPDATE OF title, description ON issues BEGIN
  INSERT INTO issues_fts (issues_fts, rowid, title, description) VALUES ('delete', old.id, old.title, old.description);
  INSERT INTO issues_fts (rowid, title, description) VALUES (new.id, new.title, new.description);
END;
CREATE VIRTUAL TABLE IF NOT EXISTS comments_fts USING fts5(body, content='comments', content_rowid='id');
CREATE TRIGGER IF NOT EXISTS comments_ai AFTER INSERT ON comments BEGIN
  INSERT INTO comments_fts (rowid, body) VALUES (new.id, new.body);
END;
CREATE TRIGGER IF NOT EXISTS comments_ad AFTER DELETE ON comments BEGIN
  INSERT INTO comments_fts (comments_fts, rowid, body) VALUES ('delete', old.id, old.body);
END;
CREATE TRIGGER IF NOT EXISTS comments_au AFTER UPDATE OF body ON comments BEGIN
  INSERT INTO comments_fts (comments_fts, rowid, body) VALUES ('delete', old.id, old.body);
  INSERT INTO comments_fts (rowid, body) VALUES (new.id, new.body);
END;
CREATE VIRTUAL TABLE IF NOT EXISTS documents_fts USING fts5(title, body, content='documents', content_rowid='id');
CREATE TRIGGER IF NOT EXISTS documents_ai AFTER INSERT ON documents BEGIN
  INSERT INTO documents_fts (rowid, title, body) VALUES (new.id, new.title, new.body);
END;
CREATE TRIGGER IF NOT EXISTS documents_ad AFTER DELETE ON documents BEGIN
  INSERT INTO documents_fts (documents_fts, rowid, title, body) VALUES ('delete', old.id, old.title, old.body);
END;
CREATE TRIGGER IF NOT EXISTS documents_au AFTER UPDATE OF title, body ON documents BEGIN
  INSERT INTO documents_fts (documents_fts, rowid, title, body) VALUES ('delete', old.id, old.title, old.body);
  INSERT INTO documents_fts (rowid, title, body) VALUES (new.id, new.title, new.body);
END;
CREATE TABLE IF NOT EXISTS dashboards (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  name TEXT NOT NULL,
  owner INTEGER,
  shared INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS dashboard_widgets (
  id INTEGER PRIMARY KEY,
  dashboard_id INTEGER NOT NULL REFERENCES dashboards(id),
  title TEXT NOT NULL,
  kind TEXT NOT NULL,
  by TEXT NOT NULL DEFAULT 'status',
  scope TEXT NOT NULL DEFAULT 'open',
  query TEXT NOT NULL DEFAULT '',
  sort INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS releases (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  name TEXT NOT NULL,
  target TEXT NOT NULL DEFAULT '',
  released_at INTEGER,
  created_at INTEGER NOT NULL,
  UNIQUE (org_id, name)
);

CREATE TABLE IF NOT EXISTS release_issues (
  release_id INTEGER NOT NULL REFERENCES releases(id) ON DELETE CASCADE,
  issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  PRIMARY KEY (release_id, issue_id)
);

CREATE TABLE IF NOT EXISTS pings (
  id INTEGER PRIMARY KEY,
  org_id INTEGER NOT NULL,
  issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  sender INTEGER NOT NULL,
  target INTEGER NOT NULL,
  note TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  done_at INTEGER
);
CREATE INDEX IF NOT EXISTS pings_open ON pings (org_id, target) WHERE done_at IS NULL;

CREATE TABLE IF NOT EXISTS reads (
  user_id INTEGER NOT NULL,
  issue_id INTEGER NOT NULL REFERENCES issues(id) ON DELETE CASCADE,
  at INTEGER NOT NULL,
  unread INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (user_id, issue_id)
);

CREATE TABLE IF NOT EXISTS briefs (
  org_id INTEGER NOT NULL,
  user_id INTEGER NOT NULL,
  stamp TEXT NOT NULL,
  text TEXT NOT NULL,
  PRIMARY KEY (org_id, user_id)
);
