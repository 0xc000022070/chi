use axum::{
    Extension, Form, Router,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use maud::{PreEscaped, html};
use serde::Deserialize;
use shell::{Ctx, Failure, Role, Visit, ago, hub_page, org_page, utc};

use crate::{AGENTS, Agents, DEFAULT_TIMEOUT, Request};

const BASE: &str = "agents";
const ACCOUNTS: &str = "/agents/accounts";
const TABS: [&str; 6] = ["", "queued", "running", "done", "failed", "cancelled"];

pub fn routes() -> Router<Agents> {
    Router::new()
        .route("/", get(jobs).post(submit))
        .route("/{id}", get(job))
        .route("/{id}/cancel", post(cancel))
        .route("/{id}/retry", post(retry))
}

pub fn account_routes() -> Router<Agents> {
    Router::new()
        .route(ACCOUNTS, get(account_page))
        .route("/agents/accounts/{agent}/{action}", post(account_action))
        .route("/agents/accounts/session/{id}/code", post(account_code))
        .route("/agents/accounts/session/{id}/cancel", post(account_cancel))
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
    Extension(visit): Extension<Visit>,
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
            @if visit.user.as_ref().is_some_and(crate::accounts::admin) { p { a href=(ACCOUNTS) { "agent accounts" } } }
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
    Extension(visit): Extension<Visit>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let Some(user) = visit.user else {
        return Ok(
            Redirect::to(&format!("/login?next={}", shell::url_encode(ACCOUNTS))).into_response(),
        );
    };
    if !crate::accounts::admin(&user) {
        return Err(Failure::forbidden());
    }
    let (claude, codex) = tokio::join!(
        agents.account_status("claude"),
        agents.account_status("codex")
    );
    let login = agents.accounts.view(&user, &headers);
    let fresh = agents.shell.fresh_sign_in(&headers).await?;
    let running = matches!(&login, Some(Ok(view)) if view.outcome.is_none());
    Ok(hub_page(
        "agent accounts",
        true,
        html! {
            h1 { "agent accounts" }
            @if running { script { (PreEscaped("setTimeout(function reload(){document.activeElement.matches('input')?setTimeout(reload,3000):location.reload()},3000)")) } }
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
                            form method="post" action={ (ACCOUNTS) "/session/" (view.id) "/code" } {
                                label { "code " input name="code" autocomplete="off" required; }
                                button { "submit" }
                            }
                        }
                        form method="post" action={ (ACCOUNTS) "/session/" (view.id) "/cancel" } { button { "cancel" } }
                    }
                },
                None => {},
            }
            @for (name, (logged_in, label)) in [("claude", &claude), ("codex", &codex)] {
                h2 { (name) }
                p {
                    @if *logged_in { "logged in" @if !label.is_empty() { " · " (label) } } @else { "not logged in" }
                }
                @let action = if *logged_in { "logout" } else { "login" };
                @if fresh {
                    form method="post" action={ (ACCOUNTS) "/" (name) "/" (action) } {
                        button { (if *logged_in { "log out" } else { "log in" }) }
                    }
                }
            }
            @if !fresh {
                form method="post" action={ "/logout?next=" (shell::url_encode(ACCOUNTS)) } {
                    (crate::accounts::STALE) " " button { "sign out" }
                }
            }
        },
    )
    .into_response())
}

async fn account_action(
    State(agents): State<Agents>,
    Extension(visit): Extension<Visit>,
    Path((agent, action)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Redirect, Failure> {
    let user = visit.user.ok_or_else(Failure::forbidden)?;
    match action.as_str() {
        "login" => agents.begin_login(&user, &headers, &agent).await?,
        "logout" => agents.logout(&user, &headers, &agent).await?,
        _ => return Err(Failure::not_found()),
    }
    Ok(Redirect::to(ACCOUNTS))
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

async fn account_code(
    State(agents): State<Agents>,
    Extension(visit): Extension<Visit>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<Code>,
) -> Result<Redirect, Failure> {
    let user = visit.user.ok_or_else(Failure::forbidden)?;
    agents.login_code(&user, &headers, &id, &form.code).await?;
    Ok(Redirect::to(ACCOUNTS))
}

async fn account_cancel(
    State(agents): State<Agents>,
    Extension(visit): Extension<Visit>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Redirect, Failure> {
    let user = visit.user.ok_or_else(Failure::forbidden)?;
    agents.login_cancel(&user, &headers, &id)?;
    Ok(Redirect::to(ACCOUNTS))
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
