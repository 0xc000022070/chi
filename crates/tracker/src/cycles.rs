use rusqlite::{Connection, OptionalExtension, Result};
use shell::{now, utc};

use crate::CLOSED;

const UPCOMING: i64 = 2;
const MAX_CYCLES: usize = 600;

pub struct Cycle {
    pub id: i64,
    pub number: i64,
    pub name: String,
    pub starts_on: String,
    pub ends_on: String,
    pub total: i64,
    pub started: i64,
    pub done: i64,
}

impl Cycle {
    pub fn title(&self) -> String {
        if self.name.is_empty() {
            format!("Cycle {}", self.number)
        } else {
            self.name.clone()
        }
    }

    pub fn when(&self, today: &str) -> &'static str {
        if self.ends_on.as_str() <= today {
            "past"
        } else if self.starts_on.as_str() > today {
            "upcoming"
        } else {
            "current"
        }
    }
}

pub fn today() -> String {
    utc(now())[..10].to_owned()
}

/// Creates cycles through the current one plus a few upcoming, then moves unfinished
/// issues out of ended cycles into the current one, as Linear's rollover does.
pub fn ensure(conn: &Connection, team_id: i64, today: &str) -> Result<()> {
    let (weeks, start): (i64, String) = conn.query_row(
        "SELECT cycle_weeks, cycle_start FROM projects WHERE id = ?1",
        [team_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if weeks <= 0 || start.is_empty() {
        return Ok(());
    }
    let days = format!("+{} days", weeks * 7);
    for _ in 0..MAX_CYCLES {
        let last: Option<(i64, String)> = conn
            .query_row(
                "SELECT number, ends_on FROM cycles WHERE project_id = ?1 ORDER BY number DESC LIMIT 1",
                [team_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let ahead: i64 = conn.query_row(
            "SELECT count(*) FROM cycles WHERE project_id = ?1 AND starts_on > ?2",
            (team_id, today),
            |row| row.get(0),
        )?;
        if ahead >= UPCOMING {
            break;
        }
        let (number, starts) = last.map_or((1, start.clone()), |(n, ends)| (n + 1, ends));
        conn.execute(
            "INSERT INTO cycles (project_id, number, starts_on, ends_on) VALUES (?1, ?2, ?3, date(?3, ?4))",
            (team_id, number, &starts, &days),
        )?;
    }
    roll_over(conn, team_id, today)
}

fn roll_over(conn: &Connection, team_id: i64, today: &str) -> Result<()> {
    let current: Option<i64> = conn
        .query_row(
            "SELECT id FROM cycles WHERE project_id = ?1 AND starts_on <= ?2 AND ends_on > ?2",
            (team_id, today),
            |row| row.get(0),
        )
        .optional()?;
    if let Some(current) = current {
        conn.execute(
            &format!(
                "INSERT INTO history (issue_id, actor, field, old, new, at)
                 SELECT i.id, NULL, 'cycle', c.number, (SELECT number FROM cycles WHERE id = ?1), ?4 FROM issues i JOIN cycles c ON c.id = i.cycle_id
                 WHERE c.project_id = ?2 AND c.ends_on <= ?3 AND i.status NOT IN ('{}')",
                CLOSED.join("', '")
            ),
            (current, team_id, today, now()),
        )?;
        conn.execute(
            &format!(
                "UPDATE issues SET cycle_id = ?1 WHERE cycle_id IN (SELECT id FROM cycles WHERE project_id = ?2 AND ends_on <= ?3)
                 AND status NOT IN ('{}')",
                CLOSED.join("', '")
            ),
            (current, team_id, today),
        )?;
    }
    Ok(())
}

pub fn ensure_org(conn: &Connection, org_id: i64) -> Result<()> {
    let today = today();
    let teams: Vec<i64> = conn
        .prepare("SELECT id FROM projects WHERE org_id = ?1 AND cycle_weeks > 0")?
        .query_map([org_id], |row| row.get(0))?
        .collect::<Result<_>>()?;
    for team in teams {
        ensure(conn, team, &today)?;
    }
    Ok(())
}

pub fn cycles(conn: &Connection, team_id: i64) -> Result<Vec<Cycle>> {
    conn.prepare(&format!(
        "SELECT c.id, c.number, c.name, c.starts_on, c.ends_on,
           (SELECT count(*) FROM issues x WHERE x.cycle_id = c.id AND x.status NOT IN ('cancelled', 'duplicate')),
           (SELECT count(*) FROM issues x WHERE x.cycle_id = c.id AND x.status IN ('in_progress', 'in_review')),
           (SELECT count(*) FROM issues x WHERE x.cycle_id = c.id AND x.status = '{}')
         FROM cycles c WHERE c.project_id = ?1 ORDER BY c.number DESC",
        CLOSED[0]
    ))?
    .query_map([team_id], |row| {
        Ok(Cycle {
            id: row.get(0)?,
            number: row.get(1)?,
            name: row.get(2)?,
            starts_on: row.get(3)?,
            ends_on: row.get(4)?,
            total: row.get(5)?,
            started: row.get(6)?,
            done: row.get(7)?,
        })
    })?
    .collect()
}

pub fn burnup(conn: &Connection, cycle: &Cycle) -> Result<Vec<(String, i64, i64)>> {
    conn.prepare(
        "WITH RECURSIVE day(d) AS (SELECT ?2 UNION ALL SELECT date(d, '+1 day') FROM day WHERE d < date(?3, '-1 day'))
         SELECT d,
           (SELECT count(*) FROM issues x WHERE x.cycle_id = ?1 AND x.status NOT IN ('cancelled', 'duplicate') AND date(x.created_at, 'unixepoch') <= d),
           (SELECT count(*) FROM issues x WHERE x.cycle_id = ?1 AND x.status = 'done' AND date(x.completed_at, 'unixepoch') <= d)
         FROM day",
    )?
    .query_map((cycle.id, &cycle.starts_on, &cycle.ends_on), |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })?
    .collect()
}

pub fn configure(conn: &Connection, team_id: i64, weeks: i64, start: &str) -> Result<()> {
    conn.execute(
        "UPDATE projects SET cycle_weeks = ?2, cycle_start = CASE WHEN cycle_start = '' THEN ?3 ELSE cycle_start END WHERE id = ?1",
        (team_id, weeks.clamp(0, 8), start),
    )?;
    if weeks <= 0 {
        conn.execute(
            "DELETE FROM cycles WHERE project_id = ?1 AND starts_on > ?2",
            (team_id, today()),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_fill_ahead_and_roll_over_open_work() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        crate::migrate_conn(&conn).unwrap();
        conn.execute(
            "INSERT INTO projects (org_id, prefix, name, created_at, cycle_weeks, cycle_start) VALUES (1, 'ENG', 'Eng', 0, 2, '2026-01-05')",
            [],
        )
        .unwrap();
        ensure(&conn, 1, "2026-01-06").unwrap();
        let made = cycles(&conn, 1).unwrap();
        assert_eq!(made.len(), 3);
        assert_eq!(made[2].ends_on, "2026-01-19");
        assert_eq!(made[2].when("2026-01-06"), "current");
        for (n, status) in [(1, "todo"), (2, "done")] {
            conn.execute(
                "INSERT INTO issues (org_id, project_id, number, title, status, cycle_id, created_at, updated_at) VALUES (1, 1, ?1, 't', ?2, 1, 0, 0)",
                (n, status),
            )
            .unwrap();
        }
        ensure(&conn, 1, "2026-01-20").unwrap();
        let cycle_of = |n: i64| -> i64 {
            conn.query_row("SELECT cycle_id FROM issues WHERE number = ?1", [n], |row| row.get(0)).unwrap()
        };
        assert_eq!((cycle_of(1), cycle_of(2)), (2, 1));
        let moved: (String, String) = conn
            .query_row("SELECT old, new FROM history WHERE field = 'cycle'", [], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        assert_eq!(moved, ("1".to_owned(), "2".to_owned()));
        assert_eq!(cycles(&conn, 1).unwrap().len(), 4);
    }
}
