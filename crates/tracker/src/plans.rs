use rusqlite::{Connection, OptionalExtension, Result};
use serde::Deserialize;
use shell::now;

use crate::store::{Problem, valid_date};

pub const STATUSES: [&str; 6] = [
    "backlog",
    "planned",
    "in_progress",
    "paused",
    "completed",
    "canceled",
];
pub const HEALTH: [&str; 3] = ["on_track", "at_risk", "off_track"];

pub struct Plan {
    pub id: i64,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub status: String,
    pub priority: i64,
    pub health: String,
    pub lead: Option<i64>,
    pub team: String,
    pub start_date: String,
    pub target_date: String,
    pub total: i64,
    pub started: i64,
    pub done: i64,
    pub labels: String,
    pub template: bool,
}

impl Plan {
    pub fn labels(&self) -> impl Iterator<Item = &str> {
        self.labels.split(',').map(str::trim).filter(|label| !label.is_empty())
    }

    pub fn progress(&self) -> i64 {
        if self.total == 0 {
            0
        } else {
            (self.done * 100 + self.started * 25) / self.total
        }
    }
}

pub struct Update {
    pub author: Option<i64>,
    pub health: String,
    pub body: String,
    pub created_at: i64,
}

#[derive(Deserialize, Default)]
pub struct PlanFields {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub lead: String,
    #[serde(default)]
    pub team: String,
    #[serde(default)]
    pub start_date: String,
    #[serde(default)]
    pub target_date: String,
    #[serde(default)]
    pub labels: String,
    #[serde(default)]
    pub template: String,
}

const SELECT: &str = "SELECT pl.id, pl.name, pl.summary, pl.description, pl.status, pl.priority, pl.health, pl.lead,
   coalesce(t.prefix, ''), pl.start_date, pl.target_date,
   (SELECT count(*) FROM issues x WHERE x.plan_id = pl.id AND x.project_id NOT IN {hidden} AND x.status NOT IN ('cancelled', 'duplicate')),
   (SELECT count(*) FROM issues x WHERE x.plan_id = pl.id AND x.project_id NOT IN {hidden} AND x.status IN ('in_progress', 'in_review')),
   (SELECT count(*) FROM issues x WHERE x.plan_id = pl.id AND x.project_id NOT IN {hidden} AND x.status = 'done'),
   pl.labels, pl.template
 FROM plans pl LEFT JOIN projects t ON t.id = pl.team_id";

fn row(row: &rusqlite::Row) -> Result<Plan> {
    let (start_date, target_date, total, started, done) = progress(row)?;
    Ok(Plan {
        id: row.get(0)?,
        name: row.get(1)?,
        summary: row.get(2)?,
        description: row.get(3)?,
        status: row.get(4)?,
        priority: row.get(5)?,
        health: row.get(6)?,
        lead: row.get(7)?,
        team: row.get(8)?,
        start_date,
        target_date,
        total,
        started,
        done,
        labels: row.get(14)?,
        template: row.get(15)?,
    })
}

fn progress(row: &rusqlite::Row) -> Result<(String, String, i64, i64, i64)> {
    Ok((row.get(9)?, row.get(10)?, row.get(11)?, row.get(12)?, row.get(13)?))
}

pub fn plans(conn: &Connection, org_id: i64, viewer: i64) -> Result<Vec<Plan>> {
    conn.prepare(
        &format!("{SELECT} WHERE pl.org_id = ?1 ORDER BY pl.status IN ('completed', 'canceled'), pl.priority = 0, pl.priority, pl.name")
            .replace("{hidden}", &crate::store::hidden(viewer)),
    )?
    .query_map([org_id], row)?
    .collect()
}

pub fn plan(conn: &Connection, org_id: i64, id: i64, viewer: i64) -> Result<Option<Plan>> {
    conn.query_row(&format!("{SELECT} WHERE pl.org_id = ?1 AND pl.id = ?2").replace("{hidden}", &crate::store::hidden(viewer)), (org_id, id), row)
        .optional()
}

pub fn save(
    conn: &Connection,
    org_id: i64,
    id: Option<i64>,
    fields: &PlanFields,
    lead: Option<i64>,
) -> Result<i64, Problem> {
    let (name, status) = checked(fields)?;
    let priority = crate::query::priority(&fields.priority).unwrap_or(0);
    let team: Option<i64> = match fields.team.trim() {
        "" => None,
        key => Some(
            crate::store::project_by_key(conn, org_id, key)?
                .ok_or_else(|| Problem::Invalid(format!("no team {key}")))?
                .0,
        ),
    };
    let taken: Option<i64> = conn
        .query_row(
            "SELECT id FROM plans WHERE org_id = ?1 AND name = ?2 COLLATE NOCASE",
            (org_id, name),
            |row| row.get(0),
        )
        .optional()?;
    if taken.is_some_and(|taken| Some(taken) != id) {
        return Err(Problem::Invalid(format!("a project called {name} exists")));
    }
    let at = now();
    let mut labels: Vec<&str> = fields.labels.split(',').map(str::trim).filter(|label| !label.is_empty()).collect();
    labels.sort_unstable_by_key(|label| label.to_lowercase());
    labels.dedup_by_key(|label| label.to_lowercase());
    let (labels, template) = (labels.join(", "), !fields.template.is_empty());
    let values = (
        org_id,
        name,
        fields.summary.trim(),
        &fields.description,
        status,
        priority,
        lead,
        team,
        &fields.start_date,
        &fields.target_date,
        at,
    );
    match id {
        Some(id) => {
            conn.execute(
                "UPDATE plans SET name = ?2, summary = ?3, description = ?4, status = ?5, priority = ?6, lead = ?7, team_id = ?8,
                 start_date = ?9, target_date = ?10, updated_at = ?11, labels = ?13, template = ?14 WHERE org_id = ?1 AND id = ?12",
                rusqlite::params![
                    values.0, values.1, values.2, values.3, values.4, values.5, values.6, values.7, values.8,
                    values.9, values.10, id, labels, template
                ],
            )?;
            Ok(id)
        }
        None => {
            conn.execute(
                "INSERT INTO plans (org_id, name, summary, description, status, priority, lead, team_id, start_date, target_date, created_at, updated_at, labels, template)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, ?12, ?13)",
                rusqlite::params![
                    values.0, values.1, values.2, values.3, values.4, values.5, values.6, values.7, values.8,
                    values.9, values.10, labels, template
                ],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }
}

fn checked(fields: &PlanFields) -> Result<(&str, &str), Problem> {
    let name = fields.name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(Problem::Invalid("a project needs a name, up to 200 characters".to_owned()));
    }
    let status = match fields.status.as_str() {
        "" => "planned",
        status if STATUSES.contains(&status) => status,
        _ => return Err(Problem::Invalid(format!("status is one of {}", STATUSES.join(", ")))),
    };
    for date in [&fields.start_date, &fields.target_date] {
        if !date.is_empty() && !valid_date(date) {
            return Err(Problem::Invalid("dates look like 2026-12-31".to_owned()));
        }
    }
    Ok((name, status))
}

pub struct Milestone {
    pub id: i64,
    pub name: String,
    pub target_date: String,
    pub total: i64,
    pub done: i64,
}

pub fn milestones(conn: &Connection, plan_id: i64, viewer: i64) -> Result<Vec<Milestone>> {
    conn.prepare(
        &"SELECT m.id, m.name, m.target_date,
           (SELECT count(*) FROM issues x WHERE x.plan_milestone_id = m.id AND x.project_id NOT IN {hidden} AND x.status NOT IN ('cancelled', 'duplicate')),
           (SELECT count(*) FROM issues x WHERE x.plan_milestone_id = m.id AND x.project_id NOT IN {hidden} AND x.status = 'done')
         FROM plan_milestones m WHERE m.plan_id = ?1 ORDER BY m.target_date = '', m.target_date, m.id"
            .replace("{hidden}", &crate::store::hidden(viewer)),
    )?
    .query_map([plan_id], |row| {
        Ok(Milestone { id: row.get(0)?, name: row.get(1)?, target_date: row.get(2)?, total: row.get(3)?, done: row.get(4)? })
    })?
    .collect()
}

pub fn change_milestone(
    conn: &Connection,
    org_id: i64,
    plan_id: i64,
    name: &str,
    target_date: &str,
    delete: Option<i64>,
) -> Result<(), Problem> {
    let ours: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM plans WHERE id = ?1 AND org_id = ?2)", (plan_id, org_id), |row| row.get(0))?;
    if !ours {
        return Err(Problem::Invalid("no such project".to_owned()));
    }
    if let Some(id) = delete {
        conn.execute("DELETE FROM plan_milestones WHERE id = ?1 AND plan_id = ?2", (id, plan_id))?;
        return Ok(());
    }
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(Problem::Invalid("a milestone needs a name, up to 100 characters".to_owned()));
    }
    if !target_date.is_empty() && !valid_date(target_date) {
        return Err(Problem::Invalid("dates look like 2026-12-31".to_owned()));
    }
    conn.execute(
        "INSERT INTO plan_milestones (plan_id, name, target_date) VALUES (?1, ?2, ?3)
         ON CONFLICT (plan_id, name) DO UPDATE SET target_date = excluded.target_date",
        (plan_id, name, target_date),
    )?;
    Ok(())
}

pub struct Dependency {
    pub id: i64,
    pub name: String,
    pub blocks: bool,
    pub open: bool,
}

pub fn dependencies(conn: &Connection, plan_id: i64) -> Result<Vec<Dependency>> {
    conn.prepare(
        "SELECT p.id, p.name, b.plan_id = ?1, p.status NOT IN ('completed', 'canceled') FROM plan_blocks b
         JOIN plans p ON p.id = CASE WHEN b.plan_id = ?1 THEN b.blocked_id ELSE b.plan_id END
         WHERE ?1 IN (b.plan_id, b.blocked_id) ORDER BY b.plan_id = ?1, p.name",
    )?
    .query_map([plan_id], |row| Ok(Dependency { id: row.get(0)?, name: row.get(1)?, blocks: row.get(2)?, open: row.get(3)? }))?
    .collect()
}

pub fn depend(conn: &Connection, org_id: i64, plan_id: i64, other: i64, blocks: bool, on: bool) -> Result<(), Problem> {
    let (blocker, blocked) = if blocks { (plan_id, other) } else { (other, plan_id) };
    if !on {
        conn.execute("DELETE FROM plan_blocks WHERE plan_id = ?1 AND blocked_id = ?2", (blocker, blocked))?;
        return Ok(());
    }
    let ours: i64 = conn.query_row("SELECT count(*) FROM plans WHERE org_id = ?1 AND id IN (?2, ?3)", (org_id, plan_id, other), |row| row.get(0))?;
    if ours != 2 {
        return Err(Problem::Invalid("pick another project of this workspace".to_owned()));
    }
    let cycle: bool = conn.query_row(
        "WITH RECURSIVE up(id) AS (SELECT ?1 UNION SELECT b.plan_id FROM plan_blocks b JOIN up ON b.blocked_id = up.id) SELECT EXISTS (SELECT 1 FROM up WHERE id = ?2)",
        (blocker, blocked),
        |row| row.get(0),
    )?;
    if cycle {
        return Err(Problem::Invalid("that would make the projects block each other".to_owned()));
    }
    conn.execute("INSERT OR IGNORE INTO plan_blocks (plan_id, blocked_id) VALUES (?1, ?2)", (blocker, blocked))?;
    Ok(())
}

pub fn updates(conn: &Connection, plan_id: i64) -> Result<Vec<Update>> {
    conn.prepare("SELECT author, health, body, created_at FROM plan_updates WHERE plan_id = ?1 ORDER BY created_at DESC, id DESC")?
        .query_map([plan_id], |row| {
            Ok(Update {
                author: row.get(0)?,
                health: row.get(1)?,
                body: row.get(2)?,
                created_at: row.get(3)?,
            })
        })?
        .collect()
}

pub fn post_update(
    conn: &Connection,
    org_id: i64,
    plan_id: i64,
    author: i64,
    health: &str,
    body: &str,
) -> Result<(), Problem> {
    if !HEALTH.contains(&health) {
        return Err(Problem::Invalid(format!("health is one of {}", HEALTH.join(", "))));
    }
    if body.trim().is_empty() {
        return Err(Problem::Invalid("write what changed".to_owned()));
    }
    let at = now();
    if conn.execute(
        "UPDATE plans SET health = ?3, updated_at = ?4 WHERE org_id = ?1 AND id = ?2",
        (org_id, plan_id, health, at),
    )? == 0
    {
        return Err(Problem::Invalid("no such project".to_owned()));
    }
    conn.execute(
        "INSERT INTO plan_updates (plan_id, author, health, body, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        (plan_id, author, health, body.trim(), at),
    )?;
    subscribe(conn, plan_id, author, true)?;
    tell(conn, org_id, plan_id, author, &format!("posted a project update: {}", health.replace('_', " ")))?;
    Ok(())
}

pub fn save_by(conn: &Connection, org_id: i64, id: Option<i64>, fields: &PlanFields, lead: Option<i64>, actor: i64) -> Result<i64, Problem> {
    let status = |id: i64| conn.query_row("SELECT status FROM plans WHERE id = ?1 AND org_id = ?2", (id, org_id), |row| row.get::<_, String>(0)).optional();
    let old = id.map(status).transpose()?.flatten();
    let saved = save(conn, org_id, id, fields, lead)?;
    if id.is_none() {
        for user in [Some(actor), lead].into_iter().flatten() {
            subscribe(conn, saved, user, true)?;
        }
    }
    if let (Some(old), Some(new)) = (old, status(saved)?)
        && old != new
    {
        tell(conn, org_id, saved, actor, &format!("moved the project to {}", new.replace('_', " ")))?;
    }
    Ok(saved)
}

pub fn subscribed(conn: &Connection, plan_id: i64, user: i64) -> Result<bool> {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM plan_subscriptions WHERE plan_id = ?1 AND user_id = ?2)", (plan_id, user), |row| row.get(0))
}

pub fn subscribe(conn: &Connection, plan_id: i64, user: i64, on: bool) -> Result<()> {
    if on {
        conn.execute("INSERT OR IGNORE INTO plan_subscriptions (plan_id, user_id) VALUES (?1, ?2)", (plan_id, user))?;
    } else {
        conn.execute("DELETE FROM plan_subscriptions WHERE plan_id = ?1 AND user_id = ?2", (plan_id, user))?;
    }
    Ok(())
}

fn tell(conn: &Connection, org_id: i64, plan_id: i64, actor: i64, text: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO notifications (org_id, user_id, plan_id, actor, text, created_at)
         SELECT ?1, s.user_id, ?2, ?3, ?4, ?5 FROM plan_subscriptions s WHERE s.plan_id = ?2 AND s.user_id != ?3
         AND NOT EXISTS (SELECT 1 FROM muted m WHERE m.org_id = ?1 AND m.user_id = s.user_id AND m.kind = 'projects')",
        (org_id, plan_id, actor, text, now()),
    )?;
    Ok(())
}


pub fn copy(conn: &Connection, org_id: i64, id: i64) -> Result<Option<i64>> {
    let Some(name) = conn.query_row("SELECT name FROM plans WHERE org_id = ?1 AND id = ?2", (org_id, id), |row| row.get::<_, String>(0)).optional()? else {
        return Ok(None);
    };
    let mut copy = format!("{name} copy");
    for n in 2.. {
        if !conn.query_row("SELECT EXISTS (SELECT 1 FROM plans WHERE org_id = ?1 AND name = ?2 COLLATE NOCASE)", (org_id, &copy), |row| row.get::<_, bool>(0))? {
            break;
        }
        copy = format!("{name} copy {n}");
    }
    conn.execute(
        "INSERT INTO plans (org_id, name, summary, description, status, priority, lead, team_id, labels, created_at, updated_at)
         SELECT org_id, ?3, summary, description, 'backlog', priority, lead, team_id, labels, ?4, ?4 FROM plans WHERE org_id = ?1 AND id = ?2",
        (org_id, id, &copy, now()),
    )?;
    let new = conn.last_insert_rowid();
    conn.execute("INSERT INTO plan_milestones (plan_id, name) SELECT ?2, name FROM plan_milestones WHERE plan_id = ?1", (id, new))?;
    Ok(Some(new))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependencies_refuse_cycles_and_other_workspaces() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        conn.execute_batch("INSERT INTO plans (id, org_id, name, created_at, updated_at) VALUES (1, 1, 'a', 0, 0), (2, 1, 'b', 0, 0), (3, 1, 'c', 0, 0), (4, 2, 'x', 0, 0);").unwrap();
        assert!(depend(&conn, 1, 1, 2, true, true).is_ok());
        assert!(depend(&conn, 1, 3, 2, false, true).is_ok());
        assert!(depend(&conn, 1, 3, 1, true, true).is_err());
        assert!(depend(&conn, 1, 1, 1, true, true).is_err());
        assert!(depend(&conn, 1, 1, 4, true, true).is_err());
        let names = |id| dependencies(&conn, id).unwrap().into_iter().map(|d| (d.name, d.blocks)).collect::<Vec<_>>();
        assert_eq!(names(2), [("a".to_owned(), false), ("c".to_owned(), true)]);
        assert!(depend(&conn, 1, 2, 1, false, false).is_ok());
        assert_eq!(names(1), []);
    }

    #[test]
    fn subscribers_hear_about_status_and_updates_but_not_their_own() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        crate::migrate_conn(&conn).unwrap();
        conn.execute("INSERT INTO muted (org_id, user_id, kind) VALUES (1, 2, 'projects')", []).unwrap();
        let mut fields = PlanFields { name: "Launch".to_owned(), status: "planned".to_owned(), ..PlanFields::default() };
        let id = save_by(&conn, 1, None, &fields, Some(2), 1).ok().unwrap();
        assert!(subscribed(&conn, id, 1).unwrap() && subscribed(&conn, id, 2).unwrap());
        subscribe(&conn, id, 3, true).unwrap();
        fields.status = "in_progress".to_owned();
        save_by(&conn, 1, Some(id), &fields, Some(2), 1).ok().unwrap();
        save_by(&conn, 1, Some(id), &fields, Some(2), 1).ok().unwrap();
        assert!(post_update(&conn, 1, id, 3, "at_risk", "late").is_ok());
        let sent: Vec<(i64, String)> = conn.prepare("SELECT user_id, text FROM notifications WHERE plan_id IS NOT NULL ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(sent, [(3, "moved the project to in progress".to_owned()), (1, "posted a project update: at risk".to_owned())]);
    }
}
