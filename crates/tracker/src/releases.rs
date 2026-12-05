use axum::{
    Extension, Form, Router,
    extract::{Path, State},
    response::{Html, Redirect},
    routing::get,
};
use maud::html;
use rusqlite::{Connection, OptionalExtension, Result};
use serde::Deserialize;
use shell::{Ctx, Failure, Role, ago, autolink, now, org_page};

use crate::{
    Tracker,
    store::{self, Problem},
    ui::badge,
};

pub struct Release {
    pub id: i64,
    pub name: String,
    pub target: String,
    pub released_at: Option<i64>,
    pub issues: i64,
    pub done: i64,
}

pub fn releases(conn: &Connection, org_id: i64) -> Result<Vec<Release>> {
    conn.prepare(
        "SELECT r.id, r.name, r.target, r.released_at, count(i.id), count(CASE WHEN i.status IN ('done', 'cancelled', 'duplicate') THEN 1 END) FROM releases r
         LEFT JOIN release_issues ri ON ri.release_id = r.id LEFT JOIN issues i ON i.id = ri.issue_id
         WHERE r.org_id = ?1 GROUP BY r.id ORDER BY r.released_at IS NOT NULL, r.released_at DESC, r.target = '', r.target, r.id DESC",
    )?
    .query_map([org_id], |row| Ok(Release { id: row.get(0)?, name: row.get(1)?, target: row.get(2)?, released_at: row.get(3)?, issues: row.get(4)?, done: row.get(5)? }))?
    .collect()
}

pub fn create(conn: &Connection, org_id: i64, name: &str, target: &str) -> Result<i64, Problem> {
    let (name, target) = (name.trim(), target.trim());
    if name.is_empty() || name.chars().count() > 200 {
        return Err(Problem::Invalid("a release needs a name, up to 200 characters".to_owned()));
    }
    if !target.is_empty() && is_date(target).is_none() {
        return Err(Problem::Invalid("target date is YYYY-MM-DD".to_owned()));
    }
    let taken: Option<i64> = conn.query_row("SELECT id FROM releases WHERE org_id = ?1 AND name = ?2 COLLATE NOCASE", (org_id, name), |row| row.get(0)).optional()?;
    if taken.is_some() {
        return Err(Problem::Invalid(format!("a release called {name} exists")));
    }
    conn.execute("INSERT INTO releases (org_id, name, target, created_at) VALUES (?1, ?2, ?3, ?4)", (org_id, name, target, now()))?;
    Ok(conn.last_insert_rowid())
}

fn is_date(date: &str) -> Option<()> {
    let mut parts = date.split('-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    let ok = parts.next().is_none() && y.len() == 4 && m.len() == 2 && d.len() == 2 && [y, m, d].iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()));
    (ok && (1..=12).contains(&m.parse::<u8>().ok()?) && (1..=31).contains(&d.parse::<u8>().ok()?)).then_some(())
}

fn rename(conn: &Connection, org_id: i64, id: i64, name: &str) -> Result<(), Problem> {
    if name.is_empty() || name.chars().count() > 200 {
        return Err(Problem::Invalid("a release needs a name, up to 200 characters".to_owned()));
    }
    let taken: Option<i64> = conn.query_row("SELECT id FROM releases WHERE org_id = ?1 AND name = ?2 COLLATE NOCASE AND id != ?3", (org_id, name, id), |row| row.get(0)).optional()?;
    if taken.is_some() {
        return Err(Problem::Invalid(format!("a release called {name} exists")));
    }
    conn.execute("UPDATE releases SET name = ?2 WHERE id = ?1", (id, name))?;
    Ok(())
}

pub fn change(conn: &Connection, org_id: i64, id: i64, act: &Act, issue: Option<i64>) -> Result<(), Problem> {
    let found: Option<i64> = conn.query_row("SELECT id FROM releases WHERE org_id = ?1 AND id = ?2", (org_id, id), |row| row.get(0)).optional()?;
    found.ok_or_else(|| Problem::Invalid("no such release".to_owned()))?;
    if act.delete.is_some() {
        conn.execute("DELETE FROM releases WHERE id = ?1", [id])?;
        return Ok(());
    }
    if let Some(name) = act.name.as_deref() {
        rename(conn, org_id, id, name.trim())?;
    }
    if let Some(issue) = issue {
        conn.execute("INSERT OR IGNORE INTO release_issues (release_id, issue_id) VALUES (?1, ?2)", (id, issue))?;
    }
    if let Some(issue) = act.remove {
        conn.execute("DELETE FROM release_issues WHERE release_id = ?1 AND issue_id = ?2", (id, issue))?;
    }
    match act.ship.as_deref() {
        Some("released") => conn.execute("UPDATE releases SET released_at = ?2 WHERE id = ?1 AND released_at IS NULL", (id, now()))?,
        Some("planned") => conn.execute("UPDATE releases SET released_at = NULL WHERE id = ?1", [id])?,
        _ => 0,
    };
    Ok(())
}

pub fn routes() -> Router<Tracker> {
    Router::new().route("/releases", get(list).post(new)).route("/releases/{id}", get(show).post(update))
}

#[derive(Deserialize)]
struct New {
    name: String,
    #[serde(default)]
    target: String,
}

#[derive(Deserialize)]
pub struct Act {
    #[serde(default)]
    add: String,
    name: Option<String>,
    delete: Option<String>,
    remove: Option<i64>,
    ship: Option<String>,
}

fn state(release: &Release) -> String {
    match (release.released_at, release.target.as_str()) {
        (Some(at), _) => format!("released {}", ago(at)),
        (None, "") => "planned".to_owned(),
        (None, target) => format!("planned for {target}"),
    }
}

async fn list(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>) -> Result<Html<String>, Failure> {
    let org_id = ctx.org_id;
    let all = tracker.db.call(move |conn| releases(conn, org_id)).await?;
    Ok(org_page(
        &ctx,
        "Releases",
        html! {
            header.head { h1 { "Releases" } }
            div.table data-live="issues" {
                div.thead.customers { span { "Name" } span { "Status" } span { "Progress" } span { "Issues" } span { "Done" } }
                @if all.is_empty() { p.empty { "No releases yet. Group the issues that ship together into a release." } }
                @for r in &all {
                    a.trow.customers href={ "releases/" (r.id) } {
                        span { strong { (r.name) } }
                        span.dim { (state(r)) }
                        span.dim { @if r.issues > 0 { (r.done * 100 / r.issues) "%" } }
                        span.dim { (r.issues) }
                        span.dim { (r.done) }
                    }
                }
            }
            @if ctx.role >= Role::Maintainer {
                details.add {
                    summary { "New release" }
                    form.inline method="post" action="releases" {
                        input name="name" required placeholder="v1.4.0" aria-label="name";
                        " " input name="target" type="date" aria-label="target date";
                        " " button { "Create release" }
                    }
                }
            }
        },
    ))
}

async fn new(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Form(form): Form<New>) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let org_id = ctx.org_id;
    let made = tracker.db.call(move |conn| store::atomic(conn, |tx| create(tx, org_id, &form.name, &form.target))).await?;
    let id = made.map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/releases/{id}"))))
}

async fn show(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(id): Path<i64>) -> Result<Html<String>, Failure> {
    let (org_id, visible) = (ctx.org_id, store::visible(crate::viewer(&ctx)));
    let (release, issues) = tracker
        .db
        .call(move |conn| {
            let release = releases(conn, org_id)?.into_iter().find(|r| r.id == id);
            let issues = store::issues(conn, org_id, &format!("i.id IN (SELECT issue_id FROM release_issues WHERE release_id = ?) AND {visible}"), vec![id.into()], "i.status IN ('done', 'cancelled', 'duplicate'), i.id", 1000)?;
            Ok((release, issues))
        })
        .await?;
    let release = release.ok_or_else(Failure::not_found)?;
    let edit = ctx.role >= Role::Maintainer;
    Ok(org_page(
        &ctx,
        &release.name,
        html! {
            p.dim { a href="releases" { "Releases" } " › " (release.name) }
            h1 { (release.name) }
            p.dim { (state(&release)) " · " (release.done) " of " (release.issues) " issues done" }
            @if edit {
                form.inline method="post" action={ "releases/" (release.id) } {
                    input name="add" required placeholder="ENG-12" aria-label="issue key";
                    " " button { "Add issue" }
                }
                form.inline method="post" action={ "releases/" (release.id) } {
                    input name="name" required value=(release.name) aria-label="release name";
                    " " button { "Rename" }
                }
                form.inline method="post" action={ "releases/" (release.id) } {
                    button name="delete" value="1" { "Delete release" }
                }
                form.inline method="post" action={ "releases/" (release.id) } {
                    @if release.released_at.is_some() { button name="ship" value="planned" { "Reopen release" } }
                    @else { button name="ship" value="released" { "Mark released" } }
                }
            }
            div data-live="issues" {
                @if issues.is_empty() { p.empty { "No issues in this release yet." } }
                @for issue in &issues {
                    div.frame {
                        span { (autolink(&issue.identifier())) " " (issue.title) " " (badge(&issue.status)) }
                        @if edit {
                            form.inline method="post" action={ "releases/" (release.id) } {
                                button.link name="remove" value=(issue.id) { "remove" }
                            }
                        }
                    }
                }
            }
        },
    ))
}

async fn update(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(id): Path<i64>, Form(form): Form<Act>) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let issue = match form.add.trim() {
        "" => None,
        key => Some(tracker.issue(&ctx, key).await?.id),
    };
    let (org_id, deleted) = (ctx.org_id, form.delete.is_some());
    tracker
        .db
        .call(move |conn| store::atomic(conn, |tx| change(tx, org_id, id, &form, issue)))
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&if deleted { "/releases".to_owned() } else { format!("/releases/{id}") })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releases_collect_issues_and_ship_once() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE issues (id INTEGER PRIMARY KEY, org_id INTEGER, status TEXT);
             CREATE TABLE releases (id INTEGER PRIMARY KEY, org_id INTEGER NOT NULL, name TEXT NOT NULL, target TEXT NOT NULL DEFAULT '', released_at INTEGER, created_at INTEGER NOT NULL);
             CREATE TABLE release_issues (release_id INTEGER NOT NULL, issue_id INTEGER NOT NULL, PRIMARY KEY (release_id, issue_id));
             INSERT INTO issues VALUES (1, 1, 'todo'), (2, 1, 'done');",
        )
        .unwrap();
        let id = create(&conn, 1, "v1", "2026-12-24").ok().unwrap();
        assert!(create(&conn, 1, " V1 ", "").is_err());
        assert!(create(&conn, 1, "v2", "next week").is_err());
        assert!(create(&conn, 1, "v2", "2026-13-01").is_err());
        assert!(create(&conn, 2, "v1", "").is_ok());
        let none = Act { add: String::new(), name: None, delete: None, remove: None, ship: None };
        assert!(change(&conn, 1, id, &none, Some(1)).is_ok());
        assert!(change(&conn, 1, id, &none, Some(1)).is_ok());
        assert!(change(&conn, 1, id, &none, Some(2)).is_ok());
        assert!(change(&conn, 2, id, &none, Some(2)).is_err());
        let ship = Act { ship: Some("released".to_owned()), ..none };
        assert!(change(&conn, 1, id, &ship, None).is_ok());
        let first: Option<i64> = conn.query_row("SELECT released_at FROM releases WHERE id = ?1", [id], |row| row.get(0)).unwrap();
        assert!(change(&conn, 1, id, &ship, None).is_ok());
        let all = releases(&conn, 1).unwrap();
        assert_eq!((all[0].issues, all[0].done, all[0].released_at), (2, 1, first));
        assert!(change(&conn, 1, id, &Act { add: String::new(), name: None, delete: None, remove: Some(1), ship: Some("planned".to_owned()) }, None).is_ok());
        let all = releases(&conn, 1).unwrap();
        assert_eq!((all[0].issues, all[0].released_at), (1, None));
        let rename = |name: &str| Act { add: String::new(), name: Some(name.to_owned()), delete: None, remove: None, ship: None };
        assert!(change(&conn, 1, id, &rename(" v1.0 "), None).is_ok());
        assert!(change(&conn, 1, id, &rename(""), None).is_err());
        assert!(create(&conn, 1, "v3", "").is_ok());
        assert!(change(&conn, 1, id, &rename("V3"), None).is_err());
        assert_eq!(releases(&conn, 1).unwrap().iter().filter(|r| r.name == "v1.0").count(), 1);
        assert!(change(&conn, 1, id, &Act { delete: Some("1".to_owned()), ..rename("x") }, None).is_ok());
        assert_eq!(releases(&conn, 1).unwrap().len(), 1);
    }
}
