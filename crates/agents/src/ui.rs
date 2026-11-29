use axum::{
    Extension, Form, Router,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{Html, Redirect},
    routing::{get, post},
};
use maud::html;
use serde::Deserialize;
use shell::{Ctx, Failure, Role, ago, org_page, utc};

use crate::{AGENTS, Agents, DEFAULT_TIMEOUT, Request, accounts};

const BASE: &str = "agents";
const TABS: [&str; 6] = ["", "queued", "running", "done", "failed", "cancelled"];

pub fn routes() -> Router<Agents> {
    Router::new()
        .route("/", get(jobs).post(submit))
        .route("/{id}", get(job))
        .route("/{id}/cancel", post(cancel))
        .route("/{id}/retry", post(retry))
        .route("/accounts", get(account_page))
        .route("/accounts/{agent}/{action}", post(account_action))
        .route("/accounts/session/{id}/code", post(account_code))
        .route("/accounts/session/{id}/cancel", post(account_cancel))
}

impl Agents {
    pub async fn pulse(&self, org_id: i64) -> Result<String, Failure> {
        let busy = self
            .db
            .call(move |conn| {
                conn.query_row(
                    "SELECT count(*) FROM jobs WHERE org_id = ?1 AND status IN ('queued', 'running')",
                    [org_id],
                    |row| row.get::<_, i64>(0),
                )
            })
            .await?;
        Ok(if busy == 0 {
            String::new()
        } else {
            html! { a href=(BASE) { "[*]" b { (busy) " agent jobs" } "working" } }.into_string()
        })
    }
}

#[derive(Deserialize)]
struct Tab {
    #[serde(default)]
    status: String,
}

async fn jobs(
    State(agents): State<Agents>,
    Extension(ctx): Extension<Ctx>,
    Query(Tab { status }): Query<Tab>,
) -> Result<Html<String>, Failure> {
    let rows = agents.jobs(ctx.org_id, &status, 200).await?;
    Ok(org_page(
        &ctx,
        "agents",
        html! {
            div.tabs data-live="agents" {
                @for tab in TABS {
                    a href={ (BASE) "?status=" (tab) } aria-current=[(tab == status).then_some("page")] { (if tab.is_empty() { "all" } else { tab }) }
                }
            }
            @if ctx.role >= Role::Owner { p { a href={ (BASE) "/accounts" } { "agent accounts" } } }
            @if ctx.role >= Role::Maintainer {
                details {
                    summary data-key="c" { "new job" }
                    form method="post" action=(BASE) {
                        label { "agent " select name="agent" { @for (name, _) in AGENTS { option { (name) } } } }
                        label { "model " input name="model" placeholder="default"; }
                        label { "timeout (s) " input name="timeout" type="number" min="10" max="1800" value=(DEFAULT_TIMEOUT); }
                        label { "system " textarea name="system" rows="2" {} }
                        label { "prompt " textarea name="prompt" rows="8" required {} }
                        button { "queue" }
                    }
                }
            }
            @if rows.is_empty() { p.dim { "No jobs." } }
            @for row in &rows {
                a.row href={ (BASE) "/" (row.id) } {
                    strong { span.dim { "#" (row.id) } " " (row.agent) @if !row.model.is_empty() { " " span.dim { (row.model) } } }
                    span {
                        span class={ "badge " (row.status) } { (row.status) }
                        " " (row.source) " · " (row.requester) " · " (ago(row.created_at))
                    }
                }
            }
        },
    ))
}

#[derive(Deserialize)]
struct NewJob {
    agent: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    system: String,
    prompt: String,
    timeout: Option<i64>,
}

async fn submit(
    State(agents): State<Agents>,
    Extension(ctx): Extension<Ctx>,
    Form(form): Form<NewJob>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let id = agents
        .submit(Request {
            org_id: ctx.org_id,
            agent: form.agent,
            model: form.model.trim().to_owned(),
            system: form.system,
            prompt: form.prompt,
            source: "ui".to_owned(),
            requester: ctx.email.clone(),
            timeout: form.timeout.unwrap_or(DEFAULT_TIMEOUT),
        })
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/{BASE}/{id}"))))
}

async fn job(
    State(agents): State<Agents>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
) -> Result<Html<String>, Failure> {
    let job = agents
        .job(id)
        .await?
        .filter(|job| job.org_id == ctx.org_id)
        .ok_or_else(Failure::not_found)?;
    let title = format!("agent job #{id}");
    let active = matches!(job.status.as_str(), "queued" | "running");
    Ok(org_page(
        &ctx,
        &title,
        html! {
            h1 { (title) }
            dl data-live=[active.then_some("agents")] {
                dt { "status" } dd { span class={ "badge " (job.status) } { (job.status) } }
                dt { "agent" } dd { (job.agent) @if !job.model.is_empty() { " " (job.model) } }
                dt { "source" } dd { (job.source) }
                dt { "requested by" } dd { (job.requester) }
                dt { "timeout" } dd { (job.timeout) "s" }
                dt { "queued" } dd { (utc(job.created_at)) }
                @if let Some(at) = job.started_at { dt { "started" } dd { (utc(at)) } }
                @if let Some(at) = job.finished_at { dt { "ended" } dd { (utc(at)) } }
            }
            @if ctx.role >= Role::Maintainer {
                @if active {
                    form method="post" action={ (BASE) "/" (id) "/cancel" } { button { "cancel" } }
                } @else {
                    form method="post" action={ (BASE) "/" (id) "/retry" } { button { "run again" } }
                }
            }
            @if !job.error.is_empty() { h2 { "Error" } pre { (job.error) } }
            @if !job.output.is_empty() { h2 { "Answer" } pre { (job.output) } }
            @if !job.system.is_empty() { h2 { "System" } pre { (job.system) } }
            h2 { "Prompt" } pre { (job.prompt) }
        },
    ))
}

async fn cancel(
    State(agents): State<Agents>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    agents.cancel(ctx.org_id, id).await?;
    Ok(Redirect::to(&ctx.href(&format!("/{BASE}/{id}"))))
}

async fn retry(
    State(agents): State<Agents>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let old = agents
        .job(id)
        .await?
        .filter(|job| job.org_id == ctx.org_id)
        .ok_or_else(Failure::not_found)?;
    let id = agents
        .submit(Request {
            org_id: ctx.org_id,
            agent: old.agent,
            model: old.model,
            system: old.system,
            prompt: old.prompt,
            source: old.source,
            requester: ctx.email.clone(),
            timeout: old.timeout,
        })
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/{BASE}/{id}"))))
}

async fn account_page(
    State(agents): State<Agents>,
    Extension(ctx): Extension<Ctx>,
    headers: HeaderMap,
) -> Result<Html<String>, Failure> {
    ctx.require(Role::Owner)?;
    let (claude, codex) = tokio::join!(
        agents.account_status("claude"),
        agents.account_status("codex")
    );
    let login = agents.accounts.view(&ctx, &headers);
    let tunnel = accounts::tunnel(&headers);
    Ok(org_page(
        &ctx,
        "agent accounts",
        html! {
            h1 { "agent accounts" }
            @if tunnel { p.error { (accounts::TUNNEL_REFUSED) } }
            div data-live="accounts" {
                @match &login {
                    Some(Err(())) => p.dim { "Another sign-in is running an account login." },
                    Some(Ok(view)) => {
                        h2 { (view.agent) " login" }
                        @if let Some(outcome) = &view.outcome {
                            p { "Login " (outcome) "." }
                        } @else {
                            @if !view.url.is_empty() { p { "Open " a href=(view.url) target="_blank" rel="noopener noreferrer" { (view.url) } } }
                            @if !view.code.is_empty() { p { "and enter the code " code { (view.code) } } }
                            @if view.url.is_empty() && view.code.is_empty() { p.dim { "Waiting for the CLI..." } }
                            @if view.awaiting_code {
                                form method="post" action={ (BASE) "/accounts/session/" (view.id) "/code" } {
                                    label { "code " input name="code" autocomplete="off" required; }
                                    button { "submit" }
                                }
                            }
                            form method="post" action={ (BASE) "/accounts/session/" (view.id) "/cancel" } { button { "cancel" } }
                        }
                    },
                    None => {},
                }
                @for (name, (logged_in, label)) in [("claude", &claude), ("codex", &codex)] {
                    h2 { (name) }
                    p {
                        @if *logged_in { "logged in" @if !label.is_empty() { " · " (label) } } @else { "not logged in" }
                    }
                    @if !tunnel {
                        @let action = if *logged_in { "logout" } else { "login" };
                        form method="post" action={ (BASE) "/accounts/" (name) "/" (action) } {
                            label { "your password " input type="password" name="password" autocomplete="current-password" required; }
                            button { (if *logged_in { "log out" } else { "log in" }) }
                        }
                    }
                }
            }
        },
    ))
}

#[derive(Deserialize)]
struct Reauth {
    password: String,
}

async fn account_action(
    State(agents): State<Agents>,
    Extension(ctx): Extension<Ctx>,
    Path((agent, action)): Path<(String, String)>,
    headers: HeaderMap,
    Form(form): Form<Reauth>,
) -> Result<Redirect, Failure> {
    match action.as_str() {
        "login" => {
            agents
                .begin_login(&ctx, &headers, &agent, form.password)
                .await?
        }
        "logout" => agents.logout(&ctx, &headers, &agent, form.password).await?,
        _ => return Err(Failure::not_found()),
    }
    Ok(Redirect::to(&ctx.href(&format!("/{BASE}/accounts"))))
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

async fn account_code(
    State(agents): State<Agents>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<Code>,
) -> Result<Redirect, Failure> {
    agents.login_code(&ctx, &headers, &id, &form.code).await?;
    Ok(Redirect::to(&ctx.href(&format!("/{BASE}/accounts"))))
}

async fn account_cancel(
    State(agents): State<Agents>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Redirect, Failure> {
    agents.login_cancel(&ctx, &headers, &id)?;
    Ok(Redirect::to(&ctx.href(&format!("/{BASE}/accounts"))))
}

pub const SEARCH_HELP: &str = "agent: status:|is:queued|running|done|failed|cancelled by:requester source: model:";

impl Agents {
    async fn items(
        &self,
        org_id: i64,
        condition: String,
        mut params: Vec<rusqlite::types::Value>,
        limit: i64,
    ) -> Result<Vec<shell::Item>, Failure> {
        params.insert(0, org_id.into());
        params.push(limit.into());
        let jobs: Vec<crate::Job> = self
            .db
            .call(move |conn| {
                conn.prepare(&format!(
                    "SELECT {} FROM jobs WHERE org_id = ? AND {condition} ORDER BY coalesce(finished_at, started_at, created_at) DESC LIMIT ?",
                    crate::JOB_COLUMNS
                ))?
                .query_map(rusqlite::params_from_iter(params), crate::job_row)?
                .collect()
            })
            .await?;
        Ok(jobs
            .into_iter()
            .map(|job| shell::Item {
                at: job.finished_at.or(job.started_at).unwrap_or(job.created_at),
                kind: "agent",
                title: format!("{} · {}", job.agent, job.prompt.lines().find(|line| !line.trim().is_empty()).unwrap_or("").chars().take(120).collect::<String>()),
                url: format!("{BASE}/{}", job.id),
                badge: job.status,
                detail: [job.requester, job.source, job.model]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
            })
            .collect())
    }

    pub async fn find(&self, org_id: i64, query: &str, limit: i64) -> Result<Vec<shell::Item>, Failure> {
        let filter = shell::find::compile(
            query,
            "coalesce(finished_at, started_at, created_at)",
            &["prompt", "output", "error"],
            |term, filter| {
                let lower = || term.lower().into_iter().map(rusqlite::types::Value::from).collect();
                match term.key.as_str() {
                    "agent" => filter.add(term.negated, "lower(agent) IN ({})", lower()),
                    "status" | "is" => filter.add(term.negated, "status IN ({})", lower()),
                    "source" => filter.add(term.negated, "lower(source) IN ({})", lower()),
                    "model" => filter.add(term.negated, "lower(model) IN ({})", lower()),
                    "by" | "requester" => {
                        let sql = vec!["instr(lower(requester), ?) > 0"; term.values.len()].join(" OR ");
                        filter.add(term.negated, &sql, lower());
                    }
                    _ => return Ok(false),
                }
                Ok(true)
            },
        )
        .map_err(|message| Failure::bad_request(&message))?;
        self.items(org_id, filter.condition(), filter.params, limit).await
    }

    pub async fn activity(&self, org_id: i64, before: i64, limit: i64) -> Result<Vec<shell::Item>, Failure> {
        self.items(org_id, "coalesce(finished_at, started_at, created_at) < ?".to_owned(), vec![before.into()], limit).await
    }
}
