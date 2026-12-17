use axum::{
    Extension, Form, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{Html, Redirect},
    routing::get,
};
use maud::html;
use serde::Deserialize;
use serde_json::{Value, json};
use shell::{Ctx, Failure, Role, empty, glyph, org_page, path, repo_glyph, took, utc, when};

use crate::{RUN_COLUMNS, Run, Runs, routine, run_row, text};

const BASE: &str = "runs";
const LOG_TAIL: u64 = 64 * 1024;

pub fn routes() -> Router<Runs> {
    Router::new()
        .route("/", get(runs).post(start))
        .route("/{id}", get(run))
}

fn short(commit: &str) -> &str {
    commit.get(..8).unwrap_or(commit)
}

fn routine_of(run: &Run) -> Option<[String; 3]> {
    let spec: Value = serde_json::from_str(&run.spec)
        .ok()
        .filter(|_| run.kind == "routine")?;
    Some([
        text(&spec["skill"]),
        routine::agent(&spec).to_owned(),
        routine::output(&spec).to_owned(),
    ])
}

impl Runs {
    async fn listing(&self, org_id: i64, limit: i64) -> Result<Vec<Run>, Failure> {
        self.db
            .call(move |conn| {
                conn.prepare(&format!(
                    "SELECT {RUN_COLUMNS} FROM runs WHERE org_id = ?1 ORDER BY id DESC LIMIT ?2"
                ))?
                .query_map((org_id, limit), run_row)?
                .collect()
            })
            .await
    }

    async fn owned(&self, ctx: &Ctx, id: i64) -> Result<Run, Failure> {
        self.run(id)
            .await?
            .filter(|run| run.org_id == ctx.org_id)
            .ok_or_else(Failure::not_found)
    }

    async fn log_tail(&self, id: i64) -> String {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let Ok(mut file) = tokio::fs::File::open(self.log(id)).await else {
            return String::new();
        };
        let size = file.metadata().await.map_or(0, |meta| meta.len());
        let _ = file
            .seek(std::io::SeekFrom::Start(size.saturating_sub(LOG_TAIL)))
            .await;
        let mut tail = Vec::new();
        let _ = file.read_to_end(&mut tail).await;
        String::from_utf8_lossy(&tail).into_owned()
    }

    fn run_json(&self, ctx: &Ctx, run: &Run, repos: &[shell::Repo]) -> Value {
        json!({
            "id": run.id,
            "repo": repos.iter().find(|repo| repo.id == run.repo_id).map(|repo| &repo.name),
            "kind": run.kind,
            "name": run.name,
            "commit": run.commit,
            "branch": run.branch,
            "trigger": run.trigger,
            "status": run.status,
            "builder": run.builder,
            "system": run.system,
            "note": run.note,
            "build": run.build_id,
            "routine": routine_of(run),
            "output": run.output,
            "queued": utc(run.queued_at),
            "started": run.started_at.map(utc),
            "finished": run.finished_at.map(utc),
            "url": self.shell.url(&ctx.href(&format!("/{BASE}/{}", run.id))),
        })
    }

    async fn runs_json(&self, ctx: &Ctx, limit: i64) -> Result<Value, Failure> {
        let rows = self.listing(ctx.org_id, limit).await?;
        let repos = self.shell.repos(ctx.org_id).await?;
        Ok(rows
            .iter()
            .map(|run| self.run_json(ctx, run, &repos))
            .collect())
    }

    async fn one_run_json(&self, ctx: &Ctx, id: i64) -> Result<Value, Failure> {
        let run = self.owned(ctx, id).await?;
        let mut found = self.run_json(ctx, &run, &self.shell.repos(ctx.org_id).await?);
        found["log"] = self.log_tail(id).await.into();
        Ok(found)
    }

    async fn start_json(&self, ctx: &Ctx, args: &Value) -> Result<Value, Failure> {
        ctx.require(Role::Maintainer)?;
        let text = |key: &str| args[key].as_str().unwrap_or("");
        let repo = self
            .shell
            .repos(ctx.org_id)
            .await?
            .into_iter()
            .find(|repo| repo.name == text("repo"))
            .ok_or_else(|| Failure::bad_request("repo must be the name of a repo of the org"))?;
        let id = self
            .manual(ctx, repo.id, text("pipeline"), text("ref"), "manual")
            .await?;
        self.one_run_json(ctx, id).await
    }

    pub async fn call(
        &self,
        ctx: &Ctx,
        name: &str,
        args: &Value,
    ) -> Option<Result<Value, Failure>> {
        let limit = args["limit"].as_i64().unwrap_or(25).clamp(1, 100);
        Some(match (name, args["id"].as_i64()) {
            ("list_runs", _) => self.runs_json(ctx, limit).await,
            ("get_run", Some(id)) => self.one_run_json(ctx, id).await,
            ("get_run", None) => Err(Failure::bad_request("id is required")),
            ("start_pipeline", _) => self.start_json(ctx, args).await,
            _ => return None,
        })
    }
}

async fn runs(
    State(runs): State<Runs>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Html<String>, Failure> {
    let rows = runs.listing(ctx.org_id, 200).await?;
    let repos = runs.shell.repos(ctx.org_id).await?;
    let repo = |id: i64| {
        repos
            .iter()
            .find(|repo| repo.id == id)
            .map_or(("--", "?"), |repo| {
                (repo_glyph(&repo.kind), repo.name.as_str())
            })
    };
    Ok(org_page(
        &ctx,
        "Runs",
        html! {
            header.head {
                h1 { "Runs" }
                @if ctx.role >= Role::Maintainer && !repos.is_empty() {
                    details.display {
                        summary data-key="c" { "Start pipeline" }
                        form method="post" action=(BASE) {
                            label { "Repo" select name="repo" { @for repo in &repos { option value=(repo.id) { (repo.name) } } } }
                            label { "Pipeline" input name="pipeline" required; }
                            label { "Branch or commit" input name="reference" required; }
                            @if ctx.role >= Role::Owner {
                                label { "Password, production only" input type="password" name="password" autocomplete="current-password"; }
                            }
                            button.primary { "Start" }
                        }
                    }
                }
            }
            div data-live="runs" {
                @if rows.is_empty() { (empty("runs", "No runs yet", "Pipelines and routines started by a push, a schedule or a person show up here.")) }
                @for row in &rows {
                    @let (kind, name) = repo(row.repo_id);
                    a.line.tall href={ (BASE) "/" (row.id) } {
                        span class={ "dot " (row.status) } {}
                        span.title {
                            b { (name) " " (row.name) }
                            small {
                                (glyph(kind)) (row.branch) " · " (short(&row.commit)) " · " (row.trigger)
                                @if let Some([skill, agent, output]) = routine_of(row) { " · " (skill) " · " (agent) " → " (output) }
                                @if !row.builder.is_empty() { " · " (row.builder) }
                                @if !row.note.is_empty() { " · " (row.note) }
                            }
                        }
                        span.meta { span.chip { (row.kind) } }
                        @if row.status != "ok" { span class={ "badge " (row.status) } { (row.status) } }
                        span.num.took { @if let (Some(start), Some(end)) = (row.started_at, row.finished_at) { (took(end - start)) } }
                        span.when { (when(row.queued_at)) }
                    }
                }
            }
        },
    ))
}

#[derive(Deserialize)]
struct Start {
    repo: i64,
    pipeline: String,
    reference: String,
    #[serde(default)]
    password: String,
}

async fn start(
    State(runs): State<Runs>,
    Extension(ctx): Extension<Ctx>,
    Form(form): Form<Start>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let trigger = if form.password.is_empty() {
        "manual"
    } else {
        ctx.require(Role::Owner)?;
        if !runs.attempts.allow(&ctx.user_id.to_string()) {
            return Err(Failure::new(
                StatusCode::TOO_MANY_REQUESTS,
                "too many password attempts, wait a few minutes",
            ));
        }
        if !runs.shell.password_ok(&ctx, form.password).await? {
            return Err(Failure::new(StatusCode::FORBIDDEN, "wrong password"));
        }
        "owner"
    };
    let id = runs
        .manual(&ctx, form.repo, &form.pipeline, &form.reference, trigger)
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/{BASE}/{id}"))))
}

async fn run(
    State(runs): State<Runs>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
) -> Result<Html<String>, Failure> {
    let run = runs.owned(&ctx, id).await?;
    let repo = runs.shell.repo(ctx.org_id, run.repo_id).await?;
    let log = runs.log_tail(id).await;
    Ok(org_page(
        &ctx,
        &format!("run #{id}"),
        html! {
            header.head { (path("runs", BASE, "Runs", &format!("#{id}"))) }
            div.split data-live="runs" {
                div {
                    h1 { (run.kind) " " (run.name) }
                    @if log.is_empty() { (empty("runs", "No log", "This run wrote no output.")) } @else { h2 { "Log" } pre.log { (log) } }
                }
                aside {
                    h3 { "Details" }
                    dl {
                        dt { "Status" } dd { span class={ "badge " (run.status) } { (run.status) } }
                        @if !run.note.is_empty() { dt { "Note" } dd { (run.note) } }
                        dt { "Repo" } dd { (repo.as_ref().map_or("?", |repo| repo.name.as_str())) }
                        dt { "Branch" } dd { (run.branch) }
                        dt { "Commit" } dd {
                            @match repo.as_ref().filter(|repo| !repo.url.is_empty()) {
                                Some(repo) => a href={ (repo.url) "/commit/" (run.commit) } { (short(&run.commit)) },
                                None => (short(&run.commit)),
                            }
                        }
                        dt { "Trigger" } dd { (run.trigger) }
                        @if !run.builder.is_empty() { dt { "Builder" } dd { (run.builder) " " span.dim { (run.system) } } }
                        dt { "Queued" } dd { (when(run.queued_at)) }
                        @if let Some(at) = run.started_at { dt { "Started" } dd { (when(at)) } }
                        @if let (Some(start), Some(end)) = (run.started_at, run.finished_at) { dt { "Took" } dd { (took(end - start)) } }
                        @if let Some([skill, agent, output]) = routine_of(&run) {
                            dt { "Skill" } dd { (skill) }
                            dt { "Agent" } dd { (agent) }
                            dt { "Output" } dd {
                                @if run.output.starts_with("https://") { a href=(run.output) { (output) " " (run.output) } }
                                @else if run.output.is_empty() { span.dim { (output) } }
                                @else { pre { (run.output) } }
                            }
                        }
                        @if let Some(build) = run.build_id { dt { "Build" } dd { a href=(ctx.href(&format!("/builds/{build}"))) { "#" (build) } } }
                    }
                }
            }
        },
    ))
}
