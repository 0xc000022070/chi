use axum::{
    Extension, Form, Router,
    extract::{Path, State},
    response::{Html, Redirect},
    routing::{get, post},
};
use maud::{Markup, html};
use rusqlite::{Connection, OptionalExtension, Result};
use serde::Deserialize;
use shell::{Ctx, Failure, Role, now, org_page};

use crate::{
    Tracker,
    insights::{BY, SCOPES, label, slice, weeks},
    query::{self, Compiled},
    ui::status_name,
    work::meter,
};

const KINDS: [(&str, &str); 3] = [("number", "Number"), ("bars", "Breakdown"), ("weekly", "Created vs completed")];

struct Dashboard {
    id: i64,
    name: String,
    owner: Option<i64>,
    shared: bool,
}

struct Widget {
    id: i64,
    title: String,
    kind: String,
    by: String,
    scope: String,
    query: String,
}

enum Data {
    Number(i64),
    Bars(Vec<(Option<String>, i64)>),
    Weekly(Vec<(i64, i64)>),
    Bad(String),
}

#[derive(Deserialize)]
struct NewDashboard {
    name: String,
    #[serde(default)]
    shared: String,
}

#[derive(Deserialize)]
struct NewWidget {
    #[serde(default)]
    title: String,
    kind: String,
    #[serde(default)]
    by: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    query: String,
}

pub fn routes() -> Router<Tracker> {
    Router::new()
        .route("/dashboards", get(list).post(create))
        .route("/dashboards/{id}", get(show))
        .route("/dashboards/{id}/delete", post(delete))
        .route("/dashboards/{id}/widgets", post(add_widget))
        .route("/dashboards/{id}/widgets/{widget}/delete", post(delete_widget))
}

const DASHBOARD: &str = "SELECT id, name, owner, shared FROM dashboards WHERE org_id = ?1 AND (shared = 1 OR owner = ?2)";

fn dashboard_row(row: &rusqlite::Row) -> Result<Dashboard> {
    Ok(Dashboard { id: row.get(0)?, name: row.get(1)?, owner: row.get(2)?, shared: row.get(3)? })
}

fn dashboards(conn: &Connection, org_id: i64, user: i64) -> Result<Vec<Dashboard>> {
    conn.prepare(&format!("{DASHBOARD} ORDER BY name COLLATE NOCASE"))?.query_map((org_id, user), dashboard_row)?.collect()
}

fn dashboard(conn: &Connection, org_id: i64, user: i64, id: i64) -> Result<Option<Dashboard>> {
    conn.query_row(&format!("{DASHBOARD} AND id = ?3"), (org_id, user, id), dashboard_row).optional()
}

fn widgets(conn: &Connection, dashboard_id: i64) -> Result<Vec<Widget>> {
    conn.prepare("SELECT id, title, kind, by, scope, query FROM dashboard_widgets WHERE dashboard_id = ?1 ORDER BY sort, id")?
        .query_map([dashboard_id], |row| {
            Ok(Widget { id: row.get(0)?, title: row.get(1)?, kind: row.get(2)?, by: row.get(3)?, scope: row.get(4)?, query: row.get(5)? })
        })?
        .collect()
}

fn data(conn: &Connection, org_id: i64, viewer: i64, widget: &Widget, only: Result<Compiled, String>) -> Result<Data> {
    let only = match only {
        Ok(only) => only,
        Err(message) => return Ok(Data::Bad(message)),
    };
    Ok(match widget.kind.as_str() {
        "number" => Data::Number(slice(conn, org_id, viewer, "status", &widget.scope, &only)?.iter().map(|(_, n)| n).sum()),
        "weekly" => Data::Weekly(weeks(conn, org_id, viewer, now(), &only)?),
        _ => Data::Bars(slice(conn, org_id, viewer, &widget.by, &widget.scope, &only)?),
    })
}

fn editable(ctx: &Ctx, dashboard: &Dashboard) -> bool {
    dashboard.owner == Some(ctx.user_id) || (dashboard.shared && ctx.role >= Role::Maintainer)
}

async fn find(tracker: &Tracker, ctx: &Ctx, id: i64) -> Result<Dashboard, Failure> {
    let (org_id, user) = (ctx.org_id, ctx.user_id);
    tracker.db.call(move |conn| dashboard(conn, org_id, user, id)).await?.ok_or_else(Failure::not_found)
}

async fn list(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>) -> Result<Html<String>, Failure> {
    let (org_id, user) = (ctx.org_id, ctx.user_id);
    let all = tracker.db.call(move |conn| dashboards(conn, org_id, user)).await?;
    Ok(org_page(
        &ctx,
        "Dashboards",
        html! {
            header.head { h1 { "Dashboards" } }
            @if all.is_empty() { p.empty { "No dashboards yet. A dashboard collects charts of filtered issues on one page." } }
            ul {
                @for d in &all { li { a href={ "dashboards/" (d.id) } { (d.name) } @if !d.shared { span.dim { " · private" } } } }
            }
            details.add {
                summary { "New dashboard" }
                form method="post" action="dashboards" {
                    label { "Name " input name="name" required maxlength="200"; }
                    @if ctx.role >= Role::Maintainer { label { input type="checkbox" name="shared" value="1" checked; " visible to the whole org" } }
                    button { "Create" }
                }
            }
        },
    ))
}

async fn create(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Form(form): Form<NewDashboard>) -> Result<Redirect, Failure> {
    let name = form.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(Failure::bad_request("a dashboard needs a name, up to 200 characters"));
    }
    let shared = form.shared == "1" && ctx.role >= Role::Maintainer;
    let (org_id, user) = (ctx.org_id, ctx.user_id);
    let id = tracker
        .db
        .call(move |conn| {
            conn.execute("INSERT INTO dashboards (org_id, name, owner, shared, created_at) VALUES (?1, ?2, ?3, ?4, ?5)", (org_id, &name, user, shared, now()))?;
            Ok(conn.last_insert_rowid())
        })
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/dashboards/{id}"))))
}

fn widget_view(widget: &Widget, data: &Data, who: &crate::People) -> Markup {
    html! {
        @match data {
            Data::Bad(message) => { p.error { (message) } }
            Data::Number(n) => { p { strong.big { (n) } " " span.dim { (status_name(&widget.scope)) " issues" } } }
            Data::Bars(rows) => {
                @let top = rows.iter().map(|(_, n)| *n).max().unwrap_or(0).max(1);
                @if rows.is_empty() { p.dim { "Nothing yet." } }
                div.table { @for (key, n) in rows { div.trow.insight { span { (label(&widget.by, key.clone(), who)) } span.dim { (n) } span { (meter(n * 100 / top)) } } } }
            }
            Data::Weekly(weeks) => {
                @let top = weeks.iter().map(|(a, b)| *a.max(b)).max().unwrap_or(0).max(1);
                div.table {
                    div.thead.insight { span { "Weeks ago" } span { "Created" } span { "Completed" } }
                    @for (i, (created, completed)) in weeks.iter().enumerate() {
                        div.trow.insight { span { (weeks.len() - 1 - i) } span { (meter(created * 100 / top)) " " (created) } span { (meter(completed * 100 / top)) " " (completed) } }
                    }
                }
            }
        }
    }
}

async fn show(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(id): Path<i64>) -> Result<Html<String>, Failure> {
    let dashboard = find(&tracker, &ctx, id).await?;
    let who = tracker.people(ctx.org_id).await?;
    let (org_id, viewer, me) = (ctx.org_id, crate::viewer(&ctx), ctx.user_id);
    let compiled: Vec<_> = tracker
        .db
        .call(move |conn| widgets(conn, id))
        .await?
        .into_iter()
        .map(|widget| {
            let only = query::compile(&widget.query, me, &who);
            (widget, only)
        })
        .collect();
    let shown = tracker
        .db
        .call(move |conn| compiled.into_iter().map(|(widget, only)| Ok((data(conn, org_id, viewer, &widget, only)?, widget))).collect::<Result<Vec<_>>>())
        .await?;
    let can = editable(&ctx, &dashboard);
    Ok(org_page(
        &ctx,
        "Dashboards",
        html! {
            header.head { h1 { a href="../dashboards" { "Dashboards" } " › " (dashboard.name) } }
            div data-live="issues" {
                @if shown.is_empty() { p.empty { "No widgets yet." } }
                @for (data, widget) in &shown {
                    section.frame {
                        h2 {
                            @if widget.query.is_empty() { (widget.title) } @else { a href={ "../issues?q=" (shell::url_encode(&widget.query)) } { (widget.title) } }
                            @if !widget.query.is_empty() { " " span.dim { (widget.query) } }
                        }
                        (widget_view(widget, data, &who))
                        @if can { form method="post" action={ (dashboard.id) "/widgets/" (widget.id) "/delete" } { button.link { "Remove widget" } } }
                    }
                }
            }
            @if can {
                details.add {
                    summary { "Add widget" }
                    form method="post" action={ (dashboard.id) "/widgets" } {
                        label { "Title " input name="title" maxlength="200"; }
                        label { "Chart " select name="kind" { @for (k, name) in KINDS { option value=(k) { (name) } } } }
                        label { "Group by " select name="by" { @for b in BY { option value=(b) { (b) } } } }
                        label { "Issues " select name="scope" { @for s in SCOPES { option value=(s) { (s) } } } }
                        label { "Filter " input name="query" placeholder="label:bug team:ENG"; }
                        button { "Add" }
                    }
                }
                form method="post" action={ (dashboard.id) "/delete" } { button.link { "Delete dashboard" } }
            }
        },
    ))
}

async fn add_widget(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(id): Path<i64>, Form(form): Form<NewWidget>) -> Result<Redirect, Failure> {
    let dashboard = find(&tracker, &ctx, id).await?;
    if !editable(&ctx, &dashboard) {
        return Err(Failure::forbidden());
    }
    let Some((kind, name)) = KINDS.into_iter().find(|(k, _)| *k == form.kind) else {
        return Err(Failure::bad_request("unknown chart"));
    };
    let by = BY.into_iter().find(|b| *b == form.by).unwrap_or("status");
    let scope = SCOPES.into_iter().find(|s| *s == form.scope).unwrap_or("open");
    let query = form.query.trim().to_owned();
    let who = tracker.people(ctx.org_id).await?;
    query::compile(&query, ctx.user_id, &who).map_err(|message| Failure::bad_request(&message))?;
    let title = match form.title.trim() {
        "" if kind == "bars" => format!("{} issues by {by}", status_name(scope)),
        "" => name.to_owned(),
        title => title.chars().take(200).collect(),
    };
    tracker
        .db
        .call(move |conn| {
            conn.execute(
                "INSERT INTO dashboard_widgets (dashboard_id, title, kind, by, scope, query, sort)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT coalesce(max(sort), 0) + 1 FROM dashboard_widgets WHERE dashboard_id = ?1))",
                (id, title, kind, by, scope, query),
            )?;
            Ok(())
        })
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/dashboards/{id}"))))
}

async fn delete_widget(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path((id, widget)): Path<(i64, i64)>) -> Result<Redirect, Failure> {
    let dashboard = find(&tracker, &ctx, id).await?;
    if !editable(&ctx, &dashboard) {
        return Err(Failure::forbidden());
    }
    tracker.db.call(move |conn| conn.execute("DELETE FROM dashboard_widgets WHERE id = ?1 AND dashboard_id = ?2", (widget, id))).await?;
    Ok(Redirect::to(&ctx.href(&format!("/dashboards/{id}"))))
}

async fn delete(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(id): Path<i64>) -> Result<Redirect, Failure> {
    let dashboard = find(&tracker, &ctx, id).await?;
    if !editable(&ctx, &dashboard) {
        return Err(Failure::forbidden());
    }
    tracker
        .db
        .call(move |conn| {
            conn.execute("DELETE FROM dashboard_widgets WHERE dashboard_id = ?1", [id])?;
            conn.execute("DELETE FROM dashboards WHERE id = ?1", [id])?;
            Ok(())
        })
        .await?;
    Ok(Redirect::to(&ctx.href("/dashboards")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_dashboards_stay_with_their_owner() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        crate::migrate_conn(&conn).unwrap();
        conn.execute_batch("INSERT INTO dashboards (org_id, name, owner, shared, created_at) VALUES (1, 'Team', 1, 1, 0), (1, 'Mine', 2, 0, 0), (2, 'Other', 2, 1, 0)").unwrap();
        let names = |user| dashboards(&conn, 1, user).unwrap().into_iter().map(|d| d.name).collect::<Vec<_>>();
        assert_eq!(names(1), ["Team"]);
        assert_eq!(names(2), ["Mine", "Team"]);
        assert!(dashboard(&conn, 1, 1, 2).unwrap().is_none());
        assert!(dashboard(&conn, 1, 2, 3).unwrap().is_none());
    }
}
