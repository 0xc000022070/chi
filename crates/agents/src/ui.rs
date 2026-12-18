use axum::{
    Extension, Form, Router,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use maud::{Markup, PreEscaped, html};
use serde::Deserialize;
use shell::{app_icon, Ctx, Failure, Role, Visit, empty, hub_page, markdown, org_page, path, took, when};

use crate::{AGENTS, Agents, DEFAULT_TIMEOUT, Health, OPENAI, Request};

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
        .route("/agents/accounts/key", post(account_key))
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
            html! { a href=(BASE) { (app_icon("agents")) b { (busy) " agent jobs" } "working" } }.into_string()
        })
    }
}

#[derive(Deserialize)]
struct Tab {
    #[serde(default)]
    status: String,
}

fn headline(prompt: &str) -> String {
    let line = prompt.lines().find(|line| !line.trim().is_empty()).unwrap_or("");
    line.chars().take(120).collect()
}

async fn jobs(
    State(agents): State<Agents>,
    Extension(ctx): Extension<Ctx>,
    Extension(visit): Extension<Visit>,
    Query(Tab { status }): Query<Tab>,
) -> Result<Html<String>, Failure> {
    let (rows, health) = tokio::join!(agents.jobs(ctx.org_id, &status, 200), agents.health());
    let rows = rows?;
    let admin = visit.user.as_ref().is_some_and(crate::accounts::admin);
    Ok(org_page(
        &ctx,
        "Agent jobs",
        html! {
            header.head {
                h1 { "Agent jobs" }
                div.actions {
                    @if ctx.role >= Role::Maintainer {
                        details.display.wide {
                            summary data-key="c" { "New job" }
                            form method="post" action=(BASE) {
                                label { "Agent" select name="agent" { @for (name, _) in AGENTS { option { (name) } } } }
                                label { "Prompt" textarea name="prompt" rows="6" required {} }
                                label { "Model" input name="model" placeholder="Default"; }
                                label { "System prompt" textarea name="system" rows="2" {} }
                                label { "Timeout in seconds" input name="timeout" type="number" min="10" max="1800" value=(DEFAULT_TIMEOUT); }
                                button.primary { "Queue job" }
                            }
                        }
                    }
                }
            }
            (card(&health, html! {
                @if admin { a.button href=(ACCOUNTS) { (if health.level == "ok" { "Manage" } else { "Fix" }) } }
                @else if health.level != "ok" { small.dim { "Ask an admin to fix it." } }
            }))
            div.tabs data-live="agents" {
                @for tab in TABS {
                    a href={ (BASE) "?status=" (tab) } aria-current=[(tab == status).then_some("page")] { (if tab.is_empty() { "all" } else { tab }) }
                }
            }
            @if rows.is_empty() { (empty("agents", "No jobs yet", "Mention @codex in a comment on any issue, or queue one with New job. Answers land here.")) }
            @for row in &rows {
                a.line.tall href={ (BASE) "/" (row.id) } {
                    span class={ "dot " (row.status) } {}
                    span.title {
                        b { (headline(&row.prompt)) }
                        small { (row.agent) @if !row.model.is_empty() { " " (row.model) } " · " (row.source) " · " (row.requester) }
                    }
                    @if row.status != "done" { span class={ "badge " (row.status) } { (row.status) } }
                    span.num.took { @if let (Some(start), Some(end)) = (row.started_at, row.finished_at) { (took(end - start)) } }
                    span.when { (when(row.created_at)) }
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
            header.head {
                (path("agents", BASE, "Agents", &format!("#{id}")))
                @if ctx.role >= Role::Maintainer {
                    div.actions {
                        @if active {
                            form.inline method="post" action={ (BASE) "/" (id) "/cancel" } { button { "Cancel" } }
                        } @else {
                            form.inline method="post" action={ (BASE) "/" (id) "/retry" } { button { "Run again" } }
                        }
                    }
                }
            }
            div.split data-live=[active.then_some("agents")] {
                div {
                    h1 { (headline(&job.prompt)) }
                    @if !job.error.is_empty() { p.error { (job.error) } }
                    @if !job.output.is_empty() { h2 { "Answer" } div.md { (markdown(&job.output)) } }
                    @if active { p.dim { "The answer shows up here when the agent is done." } }
                    details.step open[job.output.is_empty()] { summary { "Prompt" } pre { (job.prompt) } }
                    @if !job.system.is_empty() { details.step { summary { "System prompt" } pre { (job.system) } } }
                }
                aside {
                    h3 { "Details" }
                    dl {
                        dt { "Status" } dd { span class={ "badge " (job.status) } { (job.status) } }
                        dt { "Agent" } dd { (job.agent) @if !job.model.is_empty() { " " (job.model) } }
                        dt { "Source" } dd { (job.source) }
                        dt { "Asked by" } dd { (job.requester) }
                        dt { "Queued" } dd { (when(job.created_at)) }
                        @if let (Some(start), Some(end)) = (job.started_at, job.finished_at) { dt { "Took" } dd { (took(end - start)) } }
                        dt { "Timeout" } dd { (took(job.timeout)) }
                    }
                }
            }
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

fn login_progress(login: Option<&Result<crate::accounts::View, ()>>) -> Markup {
    let view = match login {
        None => return html! {},
        Some(Err(())) => return html! { p.dim { "Another session is signing an account in right now." } },
        Some(Ok(view)) => view,
    };
    html! {
        section.said {
            header { strong { "Signing in to " (view.agent) } }
            @if let Some(outcome) = &view.outcome {
                p { "Login " (outcome) "." }
            } @else {
                @if !view.code.is_empty() { p { "Your code" } code.otp { (view.code) } }
                @if !view.url.is_empty() {
                    a.button.primary href=(view.url) target="_blank" rel="noopener noreferrer" { "Open the sign-in page" }
                    small.dim { "Sign in with your ChatGPT account and enter the code. If it refuses the code, turn on device code sign-in for Codex under Security in ChatGPT settings." }
                }
                @if view.url.is_empty() && view.code.is_empty() { p.dim { "Waiting for the CLI…" } }
                @if view.awaiting_code {
                    form method="post" action={ (ACCOUNTS) "/session/" (view.id) "/code" } {
                        label { "Code" input name="code" autocomplete="off" required; }
                        button.primary { "Submit" }
                    }
                }
                form method="post" action={ (ACCOUNTS) "/session/" (view.id) "/cancel" } { button { "Cancel" } }
            }
        }
    }
}

fn card(health: &Health, action: Markup) -> Markup {
    html! {
        div class={ "signin " (health.level) } {
            (PreEscaped(OPENAI))
            div { strong { (health.title) } small { (health.detail) } }
            (action)
        }
    }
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
    let admin = crate::accounts::admin(&user);
    let ((signed_in, _), health) = tokio::join!(agents.account_status("codex"), agents.health());
    let login = agents.accounts.view(&user, &headers);
    let fresh = agents.shell.fresh_sign_in(&headers).await?;
    let running = matches!(&login, Some(Ok(view)) if view.outcome.is_none());
    Ok(hub_page(
        "Agent accounts",
        true,
        html! {
            @if running { script { (PreEscaped("setTimeout(function reload(){document.activeElement.matches('input')?setTimeout(reload,3000):location.reload()},3000)")) } }
            div.gate {
                h1 { "Codex" }
                p.dim { "Every agent job on this server runs as one Codex account." }
                (card(&health, html! {}))
                (login_progress(login.as_ref()))
                @if !admin { p.dim { "Only a server admin can connect Codex." } }
                @else if !running { (connect(fresh, signed_in, &user.email)) }
            }
        },
    )
    .into_response())
}

fn connect(fresh: bool, signed_in: bool, email: &str) -> Markup {
    if !fresh {
        return html! {
            form.key method="post" action="/login" {
                p.dim { "To connect Codex, confirm it's you. You stay signed in either way." }
                input type="hidden" name="email" value=(email);
                input type="hidden" name="next" value=(ACCOUNTS);
                label { "Your chi password" input name="password" type="password" autocomplete="current-password" required; }
                button.primary { "Confirm" }
            }
        };
    }
    html! {
        form method="post" action={ (ACCOUNTS) "/codex/login" } {
            button.primary { "Sign in with ChatGPT" }
            small.dim { "You get a link and a one-time code. Open the link on any device, your phone works, and type the code." }
        }
        details {
            summary { "Use an access key instead" }
            form.key method="post" action={ (ACCOUNTS) "/key" } {
                label { "Access key" input name="key" type="password" autocomplete="off" spellcheck="false" required placeholder="Paste a Codex access key"; }
                button { "Save key" }
            }
        }
        @if signed_in { form method="post" action={ (ACCOUNTS) "/codex/logout" } { button { "Sign out of Codex" } } }
    }
}

#[derive(Deserialize)]
struct Key {
    key: String,
}

async fn account_key(
    State(agents): State<Agents>,
    Extension(visit): Extension<Visit>,
    headers: HeaderMap,
    Form(form): Form<Key>,
) -> Result<Redirect, Failure> {
    let user = visit.user.ok_or_else(Failure::forbidden)?;
    agents.add_key(&user, &headers, &form.key).await?;
    Ok(Redirect::to(ACCOUNTS))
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
                title: format!("{} · {}", job.agent, headline(&job.prompt)),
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
