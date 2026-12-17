use axum::{
    Extension, Form, Router,
    extract::{Path, State},
    response::{Html, Redirect},
    routing::{get, post},
};
use maud::{Markup, html};
use rusqlite::{Connection, OptionalExtension, Result};
use serde::Deserialize;
use shell::{Ctx, Failure, Role, app_icon, day, empty, markdown, now, org_page, path};

use crate::{
    Tracker,
    plans::{self, Plan},
    store::{self, Problem, valid_date},
    ui::status_name,
    work::{self, avatar, meter},
};

pub const STATUSES: [&str; 3] = ["planned", "active", "completed"];

pub struct Initiative {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub status: String,
    pub owner: Option<i64>,
    pub target_date: String,
    pub parent: Option<i64>,
}

#[derive(Deserialize, Default)]
pub struct Fields {
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    owner: String,
    #[serde(default)]
    target_date: String,
    #[serde(default)]
    parent: String,
}

pub fn initiatives(conn: &Connection, org_id: i64) -> Result<Vec<Initiative>> {
    conn.prepare(
        "SELECT id, name, description, status, owner, target_date, parent_id FROM initiatives WHERE org_id = ?1
         ORDER BY status = 'completed', target_date = '', target_date, name",
    )?
    .query_map([org_id], |row| {
        Ok(Initiative {
            id: row.get(0)?,
            name: row.get(1)?,
            description: row.get(2)?,
            status: row.get(3)?,
            owner: row.get(4)?,
            target_date: row.get(5)?,
            parent: row.get(6)?,
        })
    })?
    .collect()
}

pub fn links(conn: &Connection, org_id: i64) -> Result<Vec<(i64, i64)>> {
    conn.prepare("SELECT ip.initiative_id, ip.plan_id FROM initiative_plans ip JOIN initiatives n ON n.id = ip.initiative_id WHERE n.org_id = ?1")?
        .query_map([org_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

pub fn save(conn: &Connection, org_id: i64, id: Option<i64>, fields: &Fields, owner: Option<i64>) -> Result<i64, Problem> {
    let name = fields.name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(Problem::Invalid("an initiative needs a name, up to 200 characters".to_owned()));
    }
    let status = match fields.status.as_str() {
        "" => "planned",
        status if STATUSES.contains(&status) => status,
        _ => return Err(Problem::Invalid(format!("status is one of {}", STATUSES.join(", ")))),
    };
    if !fields.target_date.is_empty() && !valid_date(&fields.target_date) {
        return Err(Problem::Invalid("dates look like 2026-12-31".to_owned()));
    }
    let taken: Option<i64> = conn
        .query_row("SELECT id FROM initiatives WHERE org_id = ?1 AND name = ?2 COLLATE NOCASE", (org_id, name), |row| row.get(0))
        .optional()?;
    if taken.is_some_and(|taken| Some(taken) != id) {
        return Err(Problem::Invalid(format!("an initiative called {name} exists")));
    }
    let parent = parent(conn, org_id, id, &fields.parent)?;
    match id {
        Some(id) => {
            let changed = conn.execute(
                "UPDATE initiatives SET name = ?3, description = ?4, status = ?5, owner = ?6, target_date = ?7, parent_id = ?8 WHERE org_id = ?1 AND id = ?2",
                rusqlite::params![org_id, id, name, fields.description, status, owner, fields.target_date, parent],
            )?;
            if changed == 0 {
                return Err(Problem::Invalid("no such initiative".to_owned()));
            }
            Ok(id)
        }
        None => {
            conn.execute(
                "INSERT INTO initiatives (org_id, name, description, status, owner, target_date, created_at, parent_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                rusqlite::params![org_id, name, fields.description, status, owner, fields.target_date, now(), parent],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }
}

fn parent(conn: &Connection, org_id: i64, id: Option<i64>, parent: &str) -> Result<Option<i64>, Problem> {
    let Ok(parent) = parent.parse::<i64>() else { return Ok(None) };
    let looped: Option<bool> = conn
        .query_row(
            "WITH RECURSIVE up(id) AS (SELECT ?2 UNION SELECT n.parent_id FROM initiatives n JOIN up ON n.id = up.id WHERE n.parent_id IS NOT NULL)
             SELECT ifnull(?3 IN (SELECT id FROM up), 0) FROM initiatives WHERE org_id = ?1 AND id = ?2",
            (org_id, parent, id),
            |row| row.get(0),
        )
        .optional()?;
    match looped {
        None => Err(Problem::Invalid("no such parent initiative".to_owned())),
        Some(true) => Err(Problem::Invalid("an initiative cannot sit inside itself".to_owned())),
        Some(false) => Ok(Some(parent)),
    }
}

fn under(all: &[Initiative], id: i64) -> Vec<i64> {
    let mut found = vec![id];
    let mut at = 0;
    while let Some(&current) = found.get(at) {
        found.extend(all.iter().filter(|n| n.parent == Some(current) && !found.contains(&n.id)).map(|n| n.id).collect::<Vec<_>>());
        at += 1;
    }
    found
}

pub fn link(conn: &Connection, org_id: i64, id: i64, plan_id: i64, remove: bool) -> Result<(), Problem> {
    let ours: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM initiatives n JOIN plans p ON p.org_id = n.org_id WHERE n.id = ?1 AND p.id = ?2 AND n.org_id = ?3)",
        (id, plan_id, org_id),
        |row| row.get(0),
    )?;
    if !ours {
        return Err(Problem::Invalid("no such initiative or project".to_owned()));
    }
    if remove {
        conn.execute("DELETE FROM initiative_plans WHERE initiative_id = ?1 AND plan_id = ?2", (id, plan_id))?;
    } else {
        conn.execute("INSERT OR IGNORE INTO initiative_plans (initiative_id, plan_id) VALUES (?1, ?2)", (id, plan_id))?;
    }
    Ok(())
}

fn progress(plans: &[&Plan]) -> i64 {
    let total: i64 = plans.iter().map(|plan| plan.total).sum();
    if total == 0 { 0 } else { plans.iter().map(|plan| plan.done * 100 + plan.started * 25).sum::<i64>() / total }
}

pub fn routes() -> Router<Tracker> {
    Router::new()
        .route("/initiatives", get(list).post(save_form))
        .route("/initiatives/{id}", get(show).post(save_form))
        .route("/initiatives/{id}/plans", post(change_plans))
}

type Loaded = (Vec<Initiative>, Vec<(i64, i64)>, Vec<Plan>);

async fn load(tracker: &Tracker, org_id: i64, viewer: i64) -> Result<Loaded, Failure> {
    tracker
        .db
        .call(move |conn| Ok((initiatives(conn, org_id)?, links(conn, org_id)?, plans::plans(conn, org_id, viewer)?)))
        .await
}

fn fields(initiative: Option<&Initiative>, who: &crate::People, all: &[Initiative], form: Option<&str>) -> Markup {
    let blocked = initiative.map(|n| under(all, n.id)).unwrap_or_default();
    html! {
        label { "Parent " select name="parent" form=[form] {
            option value="" { "None" }
            @for other in all.iter().filter(|other| !blocked.contains(&other.id)) { option value=(other.id) selected[initiative.is_some_and(|n| n.parent == Some(other.id))] { (other.name) } }
        } }
        label { "Status " select name="status" form=[form] { @for s in STATUSES { option value=(s) selected[initiative.map_or(s == "planned", |n| n.status == s)] { (status_name(s)) } } } }
        label { "Owner " select name="owner" form=[form] {
            option value="" { "Nobody" }
            @for person in who.0.iter().filter(|person| !person.agent) { option value=(person.email) selected[initiative.is_some_and(|n| n.owner == Some(person.id))] { (person.handle()) } }
        } }
        label { "Target date " input type="date" name="target_date" form=[form] value=(initiative.map_or("", |n| n.target_date.as_str())); }
    }
}

async fn list(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>) -> Result<Html<String>, Failure> {
    let (all, links, plans) = load(&tracker, ctx.org_id, crate::viewer(&ctx)).await?;
    let who = tracker.people(ctx.org_id).await?;
    let can = ctx.role >= Role::Maintainer;
    Ok(org_page(
        &ctx,
        "Initiatives",
        html! {
            header.head {
                h1 { "Initiatives" }
                @if can {
                    details.display.wide {
                        summary { "New initiative" }
                        form method="post" action="initiatives" {
                            label { "Name " input name="name" required placeholder="Win the enterprise"; }
                            label { "Description " textarea name="description" rows="3" placeholder="What it is for. Markdown works" {} }
                            (fields(None, &who, &all, None))
                            button.primary { "Create initiative" }
                        }
                    }
                }
            }
            @if all.is_empty() { (empty("initiatives", "No initiatives yet", "An initiative groups projects toward a company goal.")) }
            div.table data-live="issues" {
                @if !all.is_empty() { div.thead.initiatives { span { "Name" } span { "Projects" } span { "Owner" } span { "Target" } span { "Status" } span { "Progress" } } }
                @for n in &all {
                    @let tree = under(&all, n.id);
                    @let mine: Vec<&Plan> = plans.iter().filter(|plan| tree.iter().any(|t| links.contains(&(*t, plan.id)))).collect();
                    a.trow.initiatives href={ "initiatives/" (n.id) } {
                        span { strong { (n.name) } @if let Some(up) = all.iter().find(|p| Some(p.id) == n.parent) { small { "In " (up.name) } } }
                        span.dim { (mine.len()) }
                        span { (avatar(&who, n.owner)) }
                        span.dim { (if n.target_date.is_empty() { "—".to_owned() } else { day(&n.target_date) }) }
                        span { (status_name(&n.status)) }
                        span { (meter(progress(&mine))) " " (progress(&mine)) "%" }
                    }
                }
            }
        },
    ))
}

async fn save_form(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    id: Option<Path<i64>>,
    Form(form): Form<Fields>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let owner = tracker.people(ctx.org_id).await?.find(&form.owner).map(|person| person.id);
    let (org_id, id) = (ctx.org_id, id.map(|Path(id)| id));
    let saved = tracker
        .db
        .call(move |conn| store::atomic(conn, |tx| save(tx, org_id, id, &form, owner)))
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/initiatives/{saved}"))))
}

#[derive(Deserialize)]
struct PlanLink {
    plan: i64,
    #[serde(default)]
    remove: bool,
}

async fn change_plans(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(id): Path<i64>, Form(form): Form<PlanLink>) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let org_id = ctx.org_id;
    tracker
        .db
        .call(move |conn| store::atomic(conn, |tx| link(tx, org_id, id, form.plan, form.remove)))
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/initiatives/{id}"))))
}

async fn show(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(id): Path<i64>) -> Result<Html<String>, Failure> {
    let (all, links, plans) = load(&tracker, ctx.org_id, crate::viewer(&ctx)).await?;
    let n = all.iter().find(|n| n.id == id).ok_or_else(Failure::not_found)?;
    let who = tracker.people(ctx.org_id).await?;
    let can = ctx.role >= Role::Maintainer;
    let (mine, rest): (Vec<&Plan>, Vec<&Plan>) = plans.iter().partition(|plan| links.contains(&(id, plan.id)));
    let tree = under(&all, id);
    let rolled: Vec<&Plan> = plans.iter().filter(|plan| tree.iter().any(|t| links.contains(&(*t, plan.id)))).collect();
    let children: Vec<&Initiative> = all.iter().filter(|c| c.parent == Some(id)).collect();
    Ok(org_page(
        &ctx,
        &n.name,
        html! {
            header.head {
                (path("initiatives", "initiatives", "Initiatives", &n.name))
                @if can && !rest.is_empty() {
                    details.display {
                        summary { "Add project" }
                        form method="post" action={ "initiatives/" (id) "/plans" } {
                            label { "Project " select name="plan" { @for plan in &rest { option value=(plan.id) { (plan.name) } } } }
                            button.primary { "Add project" }
                        }
                    }
                }
            }
            div.split.doc data-live="issues" {
                div {
                    h1 { (n.name) }
                    @if !n.description.is_empty() { div.md { (markdown(&n.description)) } }
                    @if can {
                        details.edit.whole {
                            summary data-key="e" { "Edit" }
                            form #initiative.plan.auto method="post" action={ "initiatives/" (id) } {
                                input.big name="name" required value=(n.name) aria-label="name";
                                textarea name="description" rows="6" placeholder="What this initiative is for. Markdown works" aria-label="description" { (n.description) }
                                noscript { button { "Save" } }
                            }
                        }
                    }
                }
                aside {
                    h3 { "Progress" }
                    (work::progress(rolled.iter().map(|p| p.done).sum(), rolled.iter().map(|p| p.total).sum(), progress(&rolled)))
                    h3 { "Properties" }
                    fieldset.props disabled[!can] { (fields(Some(n), &who, &all, Some("initiative"))) }
                }
                div {
                    @if !children.is_empty() {
                        h2 { "Sub-initiatives" }
                        @for c in &children { div.line { a.title href={ "initiatives/" (c.id) } { (c.name) } span.chip { (status_name(&c.status)) } } }
                    }
                    h2 { "Projects " span.dim { (mine.len()) } }
                    @if mine.is_empty() { (empty("plans", "No projects yet", "Add a project to track it under this initiative.")) }
                    @for plan in &mine {
                        div.line.tall {
                            (app_icon("plans"))
                            a.title href={ "plans/" (plan.id) } { b { (plan.name) } small { (status_name(&plan.status)) @if !plan.target_date.is_empty() { " · target " (day(&plan.target_date)) } } }
                            (meter(plan.progress())) span.num { (plan.progress()) "%" }
                            (avatar(&who, plan.lead))
                            @if can {
                                details.display {
                                    summary aria-label={ "options for " (plan.name) } { (app_icon("more")) }
                                    form.pop method="post" action={ "initiatives/" (id) "/plans" } {
                                        input type="hidden" name="plan" value=(plan.id);
                                        button name="remove" value="true" { "Remove from initiative" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initiatives_link_only_plans_of_their_org() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        crate::migrate_conn(&conn).unwrap();
        conn.execute("INSERT INTO plans (org_id, name, created_at, updated_at) VALUES (1, 'Ours', 0, 0), (2, 'Theirs', 0, 0)", []).unwrap();
        let fields = Fields { name: "Grow".to_owned(), ..Fields::default() };
        let id = save(&conn, 1, None, &fields, None).ok().unwrap();
        assert!(save(&conn, 1, None, &fields, None).is_err());
        assert!(link(&conn, 1, id, 1, false).is_ok());
        assert!(link(&conn, 1, id, 2, false).is_err());
        assert_eq!(links(&conn, 1).unwrap(), vec![(id, 1)]);
        assert!(link(&conn, 1, id, 1, true).is_ok());
        assert!(links(&conn, 1).unwrap().is_empty());
        let child = save(&conn, 1, None, &Fields { name: "Sub".to_owned(), parent: id.to_string(), ..Fields::default() }, None).ok().unwrap();
        assert!(save(&conn, 1, Some(id), &Fields { name: "Grow".to_owned(), parent: child.to_string(), ..Fields::default() }, None).is_err());
        assert_eq!(under(&initiatives(&conn, 1).unwrap(), id), [id, child]);
    }
}
