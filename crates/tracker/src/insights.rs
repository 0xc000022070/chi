use axum::{
    Extension, Router,
    extract::{Query, State},
    response::Html,
    routing::get,
};
use maud::{Markup, html};
use rusqlite::{Connection, Result, params_from_iter, types::Value};
use serde::Deserialize;
use shell::{Ctx, Failure, ago, app_icon, empty, markdown, now, org_page, thousands};

use crate::{
    PRIORITIES, Tracker,
    query::Compiled,
    store::ISSUE_FROM,
    ui::status_name,
    work::health,
};

const WEEK: i64 = 7 * 86_400;
const WEEKS: i64 = 12;

pub fn routes() -> Router<Tracker> {
    Router::new().route("/pulse", get(pulse)).route("/insights", get(insights))
}

struct Post {
    plan_id: i64,
    plan: String,
    author: Option<i64>,
    health: String,
    body: String,
    created_at: i64,
}

fn posts(conn: &Connection, org_id: i64) -> Result<Vec<Post>> {
    conn.prepare(
        "SELECT p.id, p.name, u.author, u.health, u.body, u.created_at FROM plan_updates u JOIN plans p ON p.id = u.plan_id
         WHERE p.org_id = ?1 ORDER BY u.created_at DESC, u.id DESC LIMIT 100",
    )?
    .query_map([org_id], |row| {
        Ok(Post { plan_id: row.get(0)?, plan: row.get(1)?, author: row.get(2)?, health: row.get(3)?, body: row.get(4)?, created_at: row.get(5)? })
    })?
    .collect()
}

async fn pulse(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>) -> Result<Html<String>, Failure> {
    let org_id = ctx.org_id;
    let posts = tracker.db.call(move |conn| posts(conn, org_id)).await?;
    let who = tracker.people(org_id).await?;
    Ok(org_page(
        &ctx,
        "Pulse",
        html! {
            header.head { h1 { "Pulse" } }
            div.feed data-live="issues" {
                @if posts.is_empty() { (empty("pulse", "No project updates yet", "Updates posted on any project show up here, newest first.")) }
                @for post in &posts {
                    article.said {
                        header { (app_icon("plans")) a href={ "plans/" (post.plan_id) } { strong { (post.plan) } } (health(&post.health)) span.dim.end { @if post.author.is_some() { (who.name(post.author)) " · " } (ago(post.created_at)) } }
                        div.md { (markdown(&post.body)) }
                    }
                }
            }
        },
    ))
}

#[derive(Deserialize)]
struct Slice {
    #[serde(default)]
    by: String,
    #[serde(default)]
    scope: String,
}

pub(crate) const BY: [&str; 8] = ["status", "priority", "assignee", "team", "project", "cycle", "label", "customer"];
pub(crate) const SCOPES: [&str; 3] = ["open", "completed", "all"];

pub(crate) fn slice(conn: &Connection, org_id: i64, viewer: i64, by: &str, scope: &str, only: &Compiled) -> Result<Vec<(Option<String>, i64)>> {
    let (key, join) = match by {
        "priority" => ("CAST(i.priority AS TEXT)", ""),
        "assignee" => ("CAST(i.assignee AS TEXT)", ""),
        "team" => ("p.name", ""),
        "project" => ("pl.name", ""),
        "cycle" => ("p.prefix || ' cycle ' || c.number", ""),
        "label" => ("l.name", "LEFT JOIN issue_labels il ON il.issue_id = i.id LEFT JOIN labels l ON l.id = il.label_id"),
        "customer" => ("cu.name", "LEFT JOIN customer_requests cr ON cr.issue_id = i.id LEFT JOIN customers cu ON cu.id = cr.customer_id"),
        _ => ("i.status", ""),
    };
    let filter = match scope {
        "completed" => "i.status = 'done'",
        "all" => "1",
        _ => "i.status NOT IN ('done', 'cancelled', 'duplicate')",
    };
    let sql = format!(
        "SELECT {key}, count(DISTINCT i.id) FROM issues i JOIN projects p ON p.id = i.project_id LEFT JOIN plans pl ON pl.id = i.plan_id
         LEFT JOIN cycles c ON c.id = i.cycle_id {join} WHERE i.org_id = ?1 AND {filter} AND {}
         AND i.id IN (SELECT i.id {ISSUE_FROM} WHERE i.org_id = ?1 AND ({})) GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT 50",
        crate::store::visible(viewer),
        only.condition
    );
    let params = std::iter::once(Value::from(org_id)).chain(only.params.iter().cloned());
    conn.prepare(&sql)?.query_map(params_from_iter(params), |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
}

fn weekly(conn: &Connection, column: &str, org_id: i64, viewer: i64, now: i64, only: &Compiled) -> Result<Vec<i64>> {
    let mut weeks = vec![0; WEEKS as usize];
    let sql = format!("SELECT (?2 - {column}) / ?3, count(*) FROM issues WHERE org_id = ?1 AND {column} > ?2 - ?3 * ?4 AND project_id NOT IN {}
         AND id IN (SELECT i.id {ISSUE_FROM} WHERE i.org_id = ?1 AND ({})) GROUP BY 1",
        crate::store::hidden(viewer),
        only.condition
    );
    let params = [Value::from(org_id), Value::from(now), Value::from(WEEK), Value::from(WEEKS)].into_iter().chain(only.params.iter().cloned());
    for row in conn.prepare(&sql)?.query_map(params_from_iter(params), |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))? {
        let (ago, n) = row?;
        if let Some(slot) = weeks.get_mut((WEEKS - 1 - ago) as usize) {
            *slot = n;
        }
    }
    Ok(weeks)
}

pub(crate) fn weeks(conn: &Connection, org_id: i64, viewer: i64, now: i64, only: &Compiled) -> Result<Vec<(i64, i64)>> {
    Ok(weekly(conn, "created_at", org_id, viewer, now, only)?.into_iter().zip(weekly(conn, "completed_at", org_id, viewer, now, only)?).collect())
}

pub(crate) fn label(by: &str, key: Option<String>, who: &crate::People) -> String {
    match (by, key) {
        ("assignee", None) => "Unassigned".to_owned(),
        (_, None) => format!("No {by}"),
        ("status", Some(s)) => status_name(&s),
        ("priority", Some(p)) => status_name(PRIORITIES.get(p.parse::<usize>().unwrap_or(0)).copied().unwrap_or("none")),
        ("assignee", Some(a)) => format!("@{}", who.name(a.parse().ok())),
        (_, Some(name)) => name,
    }
}

pub(crate) fn bars(rows: &[(String, i64)]) -> Markup {
    let top = rows.iter().map(|(_, n)| *n).max().unwrap_or(0).max(1);
    html! {
        @if rows.is_empty() { p.dim { "Nothing yet." } }
        div.bars {
            @for (name, n) in rows {
                div { span { (name) } span { i style={ "width:" (n * 100 / top) "%" } {} } span.num { (thousands(*n)) } }
            }
        }
    }
}

pub(crate) fn columns(weeks: &[(i64, i64)]) -> Markup {
    let top = weeks.iter().map(|(a, b)| *a.max(b)).max().unwrap_or(0).max(1);
    let when = |i: usize| match weeks.len() - 1 - i {
        0 => "This week".to_owned(),
        1 => "Last week".to_owned(),
        n => format!("{n} weeks ago"),
    };
    html! {
        figure.burnup {
            figcaption { span { i.scope {} "Created" } span { i {} "Completed" } }
            div.weeks {
                span.top { (top) }
                @for (i, (created, completed)) in weeks.iter().enumerate() {
                    @let tip = format!("{}: {created} created, {completed} completed", when(i));
                    span role="img" aria-label=(tip) data-tip=(tip) { i.scope style={ "height:" (created * 100 / top) "%" } {} i style={ "height:" (completed * 100 / top) "%" } {} }
                }
            }
            div.axis { span { (when(0)) } span { "This week" } }
        }
    }
}

async fn insights(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Query(pick): Query<Slice>) -> Result<Html<String>, Failure> {
    let (org_id, now, viewer) = (ctx.org_id, now(), crate::viewer(&ctx));
    let by = BY.into_iter().find(|b| *b == pick.by).unwrap_or("status");
    let scope = SCOPES.into_iter().find(|s| *s == pick.scope).unwrap_or("open");
    let who = tracker.people(org_id).await?;
    let all = Compiled { condition: "1".to_owned(), params: Vec::new(), order: None };
    let (rows, weeks) = tracker.db.call(move |conn| Ok((slice(conn, org_id, viewer, by, scope, &all)?, weeks(conn, org_id, viewer, now, &all)?))).await?;
    let rows: Vec<_> = rows.into_iter().map(|(key, n)| (label(by, key, &who), n)).collect();
    Ok(org_page(
        &ctx,
        "Insights",
        html! {
            header.head { h1 { "Insights" } }
            div.widgets data-live="issues" {
                section.wide {
                    h2 { "Created and completed per week" }
                    (columns(&weeks))
                }
                section.wide {
                    header {
                        h2 { (status_name(scope)) " issues by " (by) }
                        form.auto method="get" action="insights" {
                            select name="scope" aria-label="issues" { @for s in SCOPES { option value=(s) selected[s == scope] { (status_name(s)) } } }
                            select name="by" aria-label="group by" { @for b in BY { option value=(b) selected[b == by] { "By " (b) } } }
                            noscript { button { "Show" } }
                        }
                    }
                    (bars(&rows))
                }
            }
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_group_by_field_and_scope_and_weeks_run_oldest_first() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE projects (id INTEGER PRIMARY KEY, prefix TEXT, name TEXT, private INTEGER DEFAULT 0);
             CREATE TABLE team_members (project_id INTEGER, user_id INTEGER);
             CREATE TABLE plans (id INTEGER PRIMARY KEY, name TEXT);
             CREATE TABLE milestones (id INTEGER PRIMARY KEY, name TEXT);
             CREATE TABLE cycles (id INTEGER PRIMARY KEY, number INTEGER);
             CREATE TABLE labels (id INTEGER PRIMARY KEY, name TEXT);
             CREATE TABLE issue_labels (issue_id INTEGER, label_id INTEGER);
             CREATE TABLE issues (id INTEGER PRIMARY KEY, org_id INTEGER, project_id INTEGER, plan_id INTEGER, cycle_id INTEGER, status TEXT, priority INTEGER, assignee INTEGER, created_at INTEGER, completed_at INTEGER, milestone_id INTEGER, parent_id INTEGER);
             INSERT INTO projects VALUES (1, 'CORE', 'Core', 0);
             INSERT INTO cycles VALUES (1, 4);
             INSERT INTO labels VALUES (1, 'bug'), (2, 'ui');
             INSERT INTO issue_labels VALUES (1, 1), (2, 1), (2, 2);
             INSERT INTO issues (id, org_id, project_id, plan_id, cycle_id, status, priority, assignee, created_at, completed_at) VALUES (1, 1, 1, NULL, 1, 'done', 2, NULL, 1000000 - 100, 1000000 - 50),
                                       (2, 1, 1, NULL, NULL, 'todo', 1, 7, 1000000 - 604800 - 1, NULL),
                                       (3, 2, 1, NULL, NULL, 'todo', 1, 7, 1000000 - 100, NULL);",
        )
        .unwrap();
        let all = Compiled { condition: "1".to_owned(), params: Vec::new(), order: None };
        let s = |by, scope| slice(&conn, 1, crate::store::EVERYONE, by, scope, &all).unwrap();
        assert_eq!(s("priority", "open"), [(Some("1".to_owned()), 1)]);
        assert_eq!(s("label", "all"), [(Some("bug".to_owned()), 2), (Some("ui".to_owned()), 1)]);
        assert_eq!(s("cycle", "all"), [(None, 1), (Some("CORE cycle 4".to_owned()), 1)]);
        assert_eq!(s("status", "completed"), [(Some("done".to_owned()), 1)]);
        assert_eq!(s("x; DROP TABLE issues", "all").len(), 2);
        let w = weeks(&conn, 1, crate::store::EVERYONE, 1_000_000, &all).unwrap();
        assert_eq!((w[11], w[10]), ((1, 1), (1, 0)));
        let urgent = Compiled { condition: "i.priority = ?".to_owned(), params: vec![Value::from(1)], order: None };
        assert_eq!(slice(&conn, 1, crate::store::EVERYONE, "status", "all", &urgent).unwrap(), [(Some("todo".to_owned()), 1)]);
        assert_eq!(weeks(&conn, 1, crate::store::EVERYONE, 1_000_000, &urgent).unwrap()[10], (1, 0));
    }
}
