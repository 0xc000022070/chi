use rusqlite::{Connection, Result};
use shell::now;

pub const REPEATS: [(&str, &str); 4] = [("daily", "+1 day"), ("weekly", "+7 days"), ("biweekly", "+14 days"), ("monthly", "+1 month")];

pub fn step(repeat: &str) -> Option<&'static str> {
    REPEATS.iter().find(|(name, _)| *name == repeat).map(|(_, step)| *step)
}

pub fn set(conn: &Connection, issue_id: i64, repeat: &str) -> Result<()> {
    conn.execute(
        "UPDATE issues SET repeat = ?2, repeat_next = CASE WHEN ?3 IS NULL THEN '' ELSE date('now', ?3) END WHERE id = ?1",
        (issue_id, repeat, step(repeat)),
    )
    .map(drop)
}

pub fn run(conn: &mut Connection) -> Result<Vec<i64>> {
    let tx = conn.transaction()?;
    let due: Vec<(i64, i64, i64, String)> = tx
        .prepare("SELECT id, org_id, project_id, repeat FROM issues WHERE repeat != '' AND repeat_next <= date('now') AND archived_at IS NULL")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?
        .collect::<Result<_>>()?;
    let mut orgs = Vec::new();
    for (id, org_id, project_id, repeat) in due {
        let Some(step) = step(&repeat) else { continue };
        copy(&tx, id, project_id, step)?;
        orgs.push(org_id);
    }
    tx.commit()?;
    orgs.dedup();
    Ok(orgs)
}

const MONTH: i64 = 30 * 24 * 3600;

const SWEEPS: [(&str, &str, &str, &str); 2] = [
    (
        "SELECT i.id, i.org_id, i.status FROM issues i JOIN projects p ON p.id = i.project_id
         WHERE p.auto_close_months > 0 AND i.status IN ('triage', 'backlog', 'todo') AND i.archived_at IS NULL AND i.updated_at < ?1 - p.auto_close_months * ?2",
        "status",
        "UPDATE issues SET status = 'cancelled', completed_at = ?2, updated_at = ?2 WHERE id = ?1",
        "cancelled",
    ),
    (
        "SELECT i.id, i.org_id, '' FROM issues i JOIN projects p ON p.id = i.project_id
         WHERE p.auto_archive_months > 0 AND i.status IN ('done', 'cancelled', 'duplicate') AND i.archived_at IS NULL
           AND coalesce(i.completed_at, i.updated_at) < ?1 - p.auto_archive_months * ?2",
        "archive",
        "UPDATE issues SET archived_at = ?2 WHERE id = ?1",
        "archived",
    ),
];

pub fn sweep(conn: &mut Connection) -> Result<Vec<i64>> {
    let (tx, at) = (conn.transaction()?, now());
    let mut orgs = Vec::new();
    for (query, field, update, new) in SWEEPS {
        let due: Vec<(i64, i64, String)> = tx.prepare(query)?.query_map((at, MONTH), |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect::<Result<_>>()?;
        for (id, org_id, old) in due {
            tx.execute(update, (id, at))?;
            tx.execute("INSERT INTO history (issue_id, actor, field, old, new, at) VALUES (?1, NULL, ?2, ?3, ?4, ?5)", (id, field, old, new, at))?;
            orgs.push(org_id);
        }
    }
    tx.commit()?;
    orgs.sort_unstable();
    orgs.dedup();
    Ok(orgs)
}

fn copy(tx: &Connection, id: i64, project_id: i64, step: &str) -> Result<()> {
    let at = now();
    tx.execute(
            "INSERT INTO issues (org_id, project_id, number, title, description, status, priority, estimate, assignee, plan_id, sort, created_at, updated_at)
             SELECT org_id, project_id, ?2, title, description, 'todo', priority, estimate, assignee, plan_id,
               (SELECT coalesce(min(sort), 0) - 1 FROM issues WHERE org_id = s.org_id), ?3, ?3 FROM issues s WHERE id = ?1",
            (id, crate::store::next_number(tx, project_id)?, at),
        )?;
        let copy = tx.last_insert_rowid();
        tx.execute("INSERT INTO issue_labels (issue_id, label_id) SELECT ?2, label_id FROM issue_labels WHERE issue_id = ?1", (id, copy))?;
        tx.execute(
            "INSERT INTO history (issue_id, actor, field, old, new, at)
             SELECT ?1, NULL, 'repeat', '', p.prefix || '-' || i.number, ?3 FROM issues i JOIN projects p ON p.id = i.project_id WHERE i.id = ?2",
            (id, copy, at),
        )?;
        tx.execute("UPDATE issues SET repeat_next = date('now', ?2) WHERE id = ?1", (id, step))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_repeats_copy_the_issue_once_and_reschedule() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        crate::migrate_conn(&conn).unwrap();
        conn.execute("INSERT INTO projects (org_id, prefix, name, created_at, next_number) VALUES (1, 'ENG', 'Eng', 0, 2)", []).unwrap();
        conn.execute("INSERT INTO issues (org_id, project_id, number, title, status, created_at, updated_at) VALUES (1, 1, 1, 'standup', 'done', 0, 0)", []).unwrap();
        set(&conn, 1, "weekly").unwrap();
        assert!(run(&mut conn).unwrap().is_empty());
        conn.execute("UPDATE issues SET repeat_next = date('now') WHERE id = 1", []).unwrap();
        assert_eq!(run(&mut conn).unwrap(), [1]);
        assert!(run(&mut conn).unwrap().is_empty());
        let copy: (i64, String, String) = conn.query_row("SELECT number, title, status FROM issues WHERE id = 2", [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap();
        assert_eq!(copy, (2, "standup".to_owned(), "todo".to_owned()));
        set(&conn, 1, "").unwrap();
        let next: String = conn.query_row("SELECT repeat_next FROM issues WHERE id = 1", [], |row| row.get(0)).unwrap();
        assert_eq!(next, "");
    }

    #[test]
    fn sweep_closes_stale_open_issues_and_archives_old_closed_ones() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        crate::migrate_conn(&conn).unwrap();
        let old = now() - 4 * MONTH;
        conn.execute("INSERT INTO projects (org_id, prefix, name, created_at, auto_close_months, auto_archive_months) VALUES (1, 'ENG', 'Eng', 0, 3, 3)", []).unwrap();
        conn.execute("INSERT INTO projects (org_id, prefix, name, created_at) VALUES (1, 'OFF', 'Off', 0)", []).unwrap();
        for (project, number, status) in [(1, 1, "backlog"), (1, 2, "in_progress"), (1, 3, "done"), (2, 1, "backlog")] {
            conn.execute("INSERT INTO issues (org_id, project_id, number, title, status, created_at, updated_at, completed_at) VALUES (1, ?1, ?2, 'x', ?3, ?4, ?4, ?4)", (project, number, status, old)).unwrap();
        }
        conn.execute("INSERT INTO issues (org_id, project_id, number, title, status, created_at, updated_at) VALUES (1, 1, 4, 'fresh', 'todo', ?1, ?1)", [now()]).unwrap();
        assert_eq!(sweep(&mut conn).unwrap(), [1]);
        let state: Vec<(String, bool)> = conn.prepare("SELECT status, archived_at IS NOT NULL FROM issues ORDER BY id").unwrap().query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().collect::<Result<_>>().unwrap();
        let expected = [("cancelled", false), ("in_progress", false), ("done", true), ("backlog", false), ("todo", false)];
        assert_eq!(state, expected.map(|(s, a)| (s.to_owned(), a)));
        assert!(sweep(&mut conn).unwrap().is_empty());
    }
}
