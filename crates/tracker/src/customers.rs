use axum::{
    Extension, Form, Router,
    extract::{Path, State},
    response::{Html, Redirect},
    routing::{get, post},
};
use maud::html;
use rusqlite::{Connection, OptionalExtension, Result};
use serde::Deserialize;
use shell::{Ctx, Failure, Role, ago, empty, markdown, now, org_page, path, thousands};

use crate::{
    Tracker,
    store::{self, Problem},
    ui::people_select,
    work::status_icon,
};

pub struct Customer {
    pub id: i64,
    pub name: String,
    pub domain: String,
    pub tier: String,
    pub revenue: i64,
    pub size: i64,
    pub owner: Option<i64>,
    pub requests: i64,
    pub open: i64,
}

pub struct Request {
    pub id: i64,
    pub customer_id: i64,
    pub customer: String,
    pub issue_id: i64,
    pub body: String,
    pub author: Option<i64>,
    pub created_at: i64,
}

const OPEN: &str = "i.status NOT IN ('done', 'cancelled', 'duplicate')";

pub fn customers(conn: &Connection, org_id: i64) -> Result<Vec<Customer>> {
    conn.prepare(&format!(
        "SELECT c.id, c.name, c.domain, c.tier, c.revenue, c.size, c.owner, count(r.id), count(DISTINCT CASE WHEN {OPEN} THEN i.id END) FROM customers c
         LEFT JOIN customer_requests r ON r.customer_id = c.id LEFT JOIN issues i ON i.id = r.issue_id
         WHERE c.org_id = ?1 GROUP BY c.id ORDER BY count(r.id) DESC, c.revenue DESC, c.name"
    ))?
    .query_map([org_id], |row| {
        Ok(Customer {
            id: row.get(0)?,
            name: row.get(1)?,
            domain: row.get(2)?,
            tier: row.get(3)?,
            revenue: row.get(4)?,
            size: row.get(5)?,
            owner: row.get(6)?,
            requests: row.get(7)?,
            open: row.get(8)?,
        })
    })?
    .collect()
}

pub fn requests(conn: &Connection, org_id: i64, by: &str, id: i64) -> Result<Vec<Request>> {
    conn.prepare(&format!(
        "SELECT r.id, c.id, c.name, r.issue_id, r.body, r.author, r.created_at FROM customer_requests r JOIN customers c ON c.id = r.customer_id
         WHERE c.org_id = ?1 AND {by} = ?2 ORDER BY r.created_at DESC, r.id DESC"
    ))?
    .query_map((org_id, id), |row| {
        Ok(Request { id: row.get(0)?, customer_id: row.get(1)?, customer: row.get(2)?, issue_id: row.get(3)?, body: row.get(4)?, author: row.get(5)?, created_at: row.get(6)? })
    })?
    .collect()
}

fn named(conn: &Connection, org_id: i64, name: &str, domain: &str) -> Result<i64, Problem> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(Problem::Invalid("a customer needs a name, up to 200 characters".to_owned()));
    }
    if let Some(id) = conn.query_row("SELECT id FROM customers WHERE org_id = ?1 AND name = ?2 COLLATE NOCASE", (org_id, name), |row| row.get(0)).optional()? {
        return Ok(id);
    }
    conn.execute("INSERT INTO customers (org_id, name, domain, created_at) VALUES (?1, ?2, ?3, ?4)", (org_id, name, domain.trim(), now()))?;
    Ok(conn.last_insert_rowid())
}

pub fn add(conn: &Connection, org_id: i64, issue_id: i64, customer: &str, body: &str, author: i64) -> Result<(), Problem> {
    let customer_id = named(conn, org_id, customer, "")?;
    conn.execute(
        "INSERT INTO customer_requests (customer_id, issue_id, body, author, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        (customer_id, issue_id, body.trim(), author, now()),
    )?;
    Ok(())
}

pub fn remove(conn: &Connection, org_id: i64, issue_id: i64, request: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM customer_requests WHERE id = ?1 AND issue_id = ?2 AND customer_id IN (SELECT id FROM customers WHERE org_id = ?3)",
        (request, issue_id, org_id),
    )?;
    Ok(())
}

#[derive(Deserialize)]
pub struct Fields {
    name: String,
    #[serde(default)]
    domain: String,
    #[serde(default)]
    tier: String,
    #[serde(default)]
    revenue: String,
    #[serde(default)]
    size: String,
    #[serde(default)]
    owner: String,
}

fn count(value: &str, what: &str) -> Result<i64, Problem> {
    match value.trim() {
        "" => Ok(0),
        n => n.parse().ok().filter(|n| *n >= 0).ok_or_else(|| Problem::Invalid(format!("{what} is a whole number, 0 or more"))),
    }
}

pub fn save(conn: &Connection, org_id: i64, id: i64, fields: &Fields, owner: Option<i64>) -> Result<(), Problem> {
    let name = fields.name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(Problem::Invalid("a customer needs a name, up to 200 characters".to_owned()));
    }
    let (revenue, size) = (count(&fields.revenue, "revenue")?, count(&fields.size, "size")?);
    let taken: Option<i64> = conn.query_row("SELECT id FROM customers WHERE org_id = ?1 AND name = ?2 COLLATE NOCASE", (org_id, name), |row| row.get(0)).optional()?;
    if taken.is_some_and(|taken| taken != id) {
        return Err(Problem::Invalid(format!("a customer called {name} exists")));
    }
    let changed = conn.execute(
        "UPDATE customers SET name = ?3, domain = ?4, tier = ?5, revenue = ?6, size = ?7, owner = ?8 WHERE org_id = ?1 AND id = ?2",
        rusqlite::params![org_id, id, name, fields.domain.trim(), fields.tier.trim(), revenue, size, owner],
    )?;
    if changed == 0 {
        return Err(Problem::Invalid("no such customer".to_owned()));
    }
    Ok(())
}

pub fn routes() -> Router<Tracker> {
    Router::new()
        .route("/issues/{key}/requests", post(request))
        .route("/customers", get(list).post(create))
        .route("/customers/{id}", get(show).post(update))
}

#[derive(Deserialize)]
struct New {
    name: String,
    #[serde(default)]
    domain: String,
}

async fn list(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>) -> Result<Html<String>, Failure> {
    let org_id = ctx.org_id;
    let all = tracker.db.call(move |conn| customers(conn, org_id)).await?;
    Ok(org_page(
        &ctx,
        "Customers",
        html! {
            header.head {
                h1 { "Customers" }
                @if ctx.role >= Role::Maintainer {
                    details.display {
                        summary { "New customer" }
                        form method="post" action="customers" {
                            label { "Name " input name="name" required placeholder="Acme"; }
                            label { "Domain " input name="domain" placeholder="acme.com"; }
                            button.primary { "Create customer" }
                        }
                    }
                }
            }
            @if all.is_empty() { (empty("customers", "No customers yet", "File a customer request from any issue, or add a customer here.")) }
            div.table data-live="issues" {
                @if !all.is_empty() { div.thead.customers { span { "Name" } span { "Tier" } span { "Revenue" } span { "Requests" } span { "Open issues" } } }
                @for c in &all {
                    a.trow.customers href={ "customers/" (c.id) } {
                        span { strong { (c.name) } @if !c.domain.is_empty() { small { (c.domain) } } }
                        span { @if !c.tier.is_empty() { span.chip { (c.tier) } } }
                        span.dim { (if c.revenue > 0 { format!("${}", thousands(c.revenue)) } else { "—".to_owned() }) }
                        span.dim { (c.requests) }
                        span.dim { (c.open) }
                    }
                }
            }
        },
    ))
}

async fn create(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Form(form): Form<New>) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let org_id = ctx.org_id;
    let id = tracker
        .db
        .call(move |conn| store::atomic(conn, |tx| named(tx, org_id, &form.name, &form.domain)))
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/customers/{id}"))))
}

async fn show(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(id): Path<i64>) -> Result<Html<String>, Failure> {
    let (org_id, visible) = (ctx.org_id, crate::store::visible(crate::viewer(&ctx)));
    let (customer, tiers, requests, issues) = tracker
        .db
        .call(move |conn| {
            let all = customers(conn, org_id)?;
            let mut tiers: Vec<String> = all.iter().map(|c| c.tier.clone()).filter(|t| !t.is_empty()).collect();
            tiers.sort();
            tiers.dedup();
            let customer = all.into_iter().find(|c| c.id == id);
            let issues = store::issues(conn, org_id, &format!("i.id IN (SELECT issue_id FROM customer_requests WHERE customer_id = ?) AND {visible}"), vec![id.into()], "i.id", 500)?;
            Ok((customer, tiers, requests(conn, org_id, "r.customer_id", id)?, issues))
        })
        .await?;
    let customer = customer.ok_or_else(Failure::not_found)?;
    let who = tracker.people(org_id).await?;
    let can = ctx.role >= Role::Maintainer;
    Ok(org_page(
        &ctx,
        &customer.name,
        html! {
            header.head { (path("customers", "customers", "Customers", &customer.name)) }
            div.split.doc data-live="issues" {
                div { h1 { (customer.name) } p.dim { (customer.requests) (if customer.requests == 1 { " request, " } else { " requests, " }) (customer.open) " on open issues" } }
                aside {
                    h3 { "Properties" }
                    form.auto method="post" action={ "customers/" (customer.id) } {
                        fieldset.props disabled[!can] {
                            label.prop { span { "Name" } input name="name" value=(customer.name) required; }
                            label.prop { span { "Domain" } input name="domain" value=(customer.domain) placeholder="acme.com"; }
                            label.prop { span { "Tier" } input name="tier" list="tiers" value=(customer.tier) placeholder="Enterprise"; }
                            datalist id="tiers" { @for t in &tiers { option value=(t) {} } }
                            label.prop { span { "Revenue" } input name="revenue" type="number" min="0" value=(customer.revenue); }
                            label.prop { span { "People" } input name="size" type="number" min="0" value=(customer.size); }
                            label.prop { span { "Owner" } (people_select("owner", &who, customer.owner, None)) }
                        }
                        noscript { button { "Save" } }
                    }
                }
                div {
                    h2 { "Requests" }
                    @if requests.is_empty() { (empty("customers", "No requests yet", "File one from the issue the customer asked for.")) }
                    @for r in &requests {
                        @if let Some(issue) = issues.iter().find(|issue| issue.id == r.issue_id) {
                            article.said {
                                header { (status_icon(&issue.status)) a href={ "issues/" (issue.identifier()) } { span.dim { (issue.identifier()) } " " strong { (issue.title) } } span.dim.end { @if r.author.is_some() { (who.name(r.author)) " · " } (ago(r.created_at)) } }
                                @if !r.body.is_empty() { div.md { (markdown(&r.body)) } }
                            }
                        }
                    }
                }
            }
        },
    ))
}

async fn update(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(id): Path<i64>, Form(form): Form<Fields>) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let owner = tracker.people(ctx.org_id).await?.find(&form.owner).map(|person| person.id);
    let org_id = ctx.org_id;
    tracker
        .db
        .call(move |conn| store::atomic(conn, |tx| save(tx, org_id, id, &form, owner)))
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/customers/{id}"))))
}

#[derive(Deserialize)]
struct Ask {
    #[serde(default)]
    customer: String,
    #[serde(default)]
    body: String,
    remove: Option<i64>,
}

async fn request(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(key): Path<String>, Form(form): Form<Ask>) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let issue = tracker.issue(&ctx, &key).await?;
    let (org_id, issue_id, author) = (ctx.org_id, issue.id, ctx.user_id);
    tracker
        .db
        .call(move |conn| {
            Ok(match form.remove {
                Some(request) => remove(conn, org_id, issue_id, request).map(Ok)?,
                None => store::atomic(conn, |tx| add(tx, org_id, issue_id, &form.customer, &form.body, author))?,
            })
        })
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/issues/{}", issue.identifier()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_create_customers_once_and_count_open_issues() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE issues (id INTEGER PRIMARY KEY, org_id INTEGER, status TEXT);
             CREATE TABLE customers (id INTEGER PRIMARY KEY, org_id INTEGER NOT NULL, name TEXT NOT NULL, domain TEXT NOT NULL DEFAULT '', tier TEXT NOT NULL DEFAULT '', revenue INTEGER NOT NULL DEFAULT 0, size INTEGER NOT NULL DEFAULT 0, owner INTEGER, created_at INTEGER NOT NULL, UNIQUE (org_id, name));
             CREATE TABLE customer_requests (id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL, issue_id INTEGER NOT NULL, body TEXT NOT NULL DEFAULT '', author INTEGER, created_at INTEGER NOT NULL);
             INSERT INTO issues VALUES (1, 1, 'todo'), (2, 1, 'done');",
        )
        .unwrap();
        assert!(add(&conn, 1, 1, "Acme", "needs SSO", 3).is_ok());
        assert!(add(&conn, 1, 2, " acme ", "", 3).is_ok());
        assert!(add(&conn, 1, 1, "Globex", "", 3).is_ok());
        assert!(add(&conn, 1, 1, "  ", "", 3).is_err());
        let all = customers(&conn, 1).unwrap();
        assert_eq!(all.iter().map(|c| (c.name.as_str(), c.requests, c.open)).collect::<Vec<_>>(), [("Acme", 2, 1), ("Globex", 1, 1)]);
        let on_one = requests(&conn, 1, "r.issue_id", 1).unwrap();
        assert_eq!(on_one.len(), 2);
        remove(&conn, 2, 1, on_one[0].id).unwrap();
        assert_eq!(requests(&conn, 1, "r.issue_id", 1).unwrap().len(), 2);
        remove(&conn, 1, 1, on_one[0].id).unwrap();
        assert_eq!(requests(&conn, 1, "r.issue_id", 1).unwrap().len(), 1);
        let fields = |name: &str, revenue: &str| Fields { name: name.to_owned(), domain: String::new(), tier: "Enterprise".to_owned(), revenue: revenue.to_owned(), size: "40".to_owned(), owner: String::new() };
        assert!(save(&conn, 1, all[0].id, &fields("Globex", "1"), None).is_err());
        assert!(save(&conn, 1, all[0].id, &fields("Acme Corp", "-5"), None).is_err());
        assert!(save(&conn, 2, all[0].id, &fields("Acme Corp", "9000"), None).is_err());
        assert!(save(&conn, 1, all[0].id, &fields("Acme Corp", "9000"), Some(3)).is_ok());
        let acme = customers(&conn, 1).unwrap().into_iter().find(|c| c.id == all[0].id).unwrap();
        assert_eq!((acme.name.as_str(), acme.tier.as_str(), acme.revenue, acme.size, acme.owner), ("Acme Corp", "Enterprise", 9000, 40, Some(3)));
    }
}
