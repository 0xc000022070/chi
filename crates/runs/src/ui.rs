use axum::{
    Extension, Router,
    extract::{Path, State},
    response::Html,
    routing::get,
};
use maud::html;
use serde_json::{Value, json};
use shell::{Ctx, Failure, glyph, org_page, repo_glyph, utc};

use crate::{RUN_COLUMNS, Run, Runs, routine, run_row, text};

const BASE: &str = "runs";
const LOG_TAIL: u64 = 64 * 1024;

pub fn routes() -> Router<Runs> {
    Router::new().route("/", get(runs)).route("/{id}", get(run))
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
        "runs",
        html! {
            div data-live="runs" {
                @if rows.is_empty() { p.dim { "No runs." } }
                @for row in &rows {
                    @let (kind, name) = repo(row.repo_id);
                    a.row href={ (BASE) "/" (row.id) } {
                        strong { (glyph(kind)) (name) " " (row.kind) " " (row.name) " " span.dim { "#" (row.id) } }
                        span {
                            span class={ "badge " (row.status) } { (row.status) }
                            " " (row.branch) " " (short(&row.commit)) " · " (row.trigger)
                            " · " (utc(row.queued_at))
                            @if let Some([skill, agent, output]) = routine_of(row) { " · " (skill) " · " (agent) " → " (output) }
                            @if !row.builder.is_empty() { " · " (row.builder) }
                            @if !row.note.is_empty() { " · " span.dim { (row.note) } }
                        }
                    }
                }
            }
        },
    ))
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
            div data-live="runs" {
                h1 { (run.kind) " " (run.name) " " span.dim { "#" (run.id) } }
                dl {
                    dt { "status" } dd { span class={ "badge " (run.status) } { (run.status) } }
                    @if !run.note.is_empty() { dt { "note" } dd { (run.note) } }
                    dt { "repo" } dd { (repo.as_ref().map_or("?", |repo| repo.name.as_str())) }
                    dt { "branch" } dd { (run.branch) }
                    dt { "commit" } dd {
                        @match repo.as_ref().filter(|repo| !repo.url.is_empty()) {
                            Some(repo) => a href={ (repo.url) "/commit/" (run.commit) } { (run.commit) },
                            None => (run.commit),
                        }
                    }
                    dt { "trigger" } dd { (run.trigger) }
                    @if !run.builder.is_empty() { dt { "builder" } dd { (run.builder) " " span.dim { (run.system) } } }
                    dt { "queued" } dd { (utc(run.queued_at)) }
                    @if let Some(at) = run.started_at { dt { "started" } dd { (utc(at)) } }
                    @if let Some(at) = run.finished_at { dt { "finished" } dd { (utc(at)) } }
                    @if let Some([skill, agent, output]) = routine_of(&run) {
                        dt { "skill" } dd { (skill) }
                        dt { "agent" } dd { (agent) }
                        dt { "output" } dd {
                            @if run.output.starts_with("https://") { a href=(run.output) { (output) " " (run.output) } }
                            @else if run.output.is_empty() { span.dim { (output) } }
                            @else { pre { (run.output) } }
                        }
                    }
                    @if let Some(build) = run.build_id { dt { "build" } dd { a href=(ctx.href(&format!("/builds/{build}"))) { "#" (build) } } }
                }
                @if !log.is_empty() { h2 { "Log" } pre { (log) } }
            }
        },
    ))
}
