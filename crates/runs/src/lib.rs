mod builders;
mod dispatch;
mod github;
mod recipe;
mod routine;
mod setup;
mod source;
mod triggers;
mod ui;

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use builds::{Builds, RunOutput};
use devices::{App, Built, Devices, Pipeline};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use shell::{Ctx, Db, Failure, Limiter, Repo, Shell, now};
use tokio::sync::{Notify, broadcast, mpsc};

pub use builders::Builder;
pub use recipe::chi_recipe;
pub use routine::Filing;
pub use triggers::USER as ROUTINE_USER;

const KINDS: [&str; 4] = ["build", "recipe", "routine", "install"];
const EVERY: Duration = Duration::from_secs(30);
const TOKEN_TTL: i64 = 4 * 3600;
const LOCAL: &str = "chimera";
const AGENT: &str = "agent";
const RUN_COLUMNS: &str = "id, org_id, repo_id, kind, name, spec, commit_sha, branch, trigger, status, builder, system, note, build_id, queued_at, started_at, finished_at, output, source";

#[derive(Clone)]
pub struct Run {
    pub id: i64,
    pub org_id: i64,
    pub repo_id: i64,
    pub kind: String,
    pub name: String,
    pub spec: String,
    pub commit: String,
    pub branch: String,
    pub trigger: String,
    pub status: String,
    pub builder: String,
    pub system: String,
    pub note: String,
    pub build_id: Option<i64>,
    pub queued_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub output: String,
    pub source: String,
}

fn run_row(row: &rusqlite::Row) -> rusqlite::Result<Run> {
    let (build_id, queued_at, started_at, finished_at, output, source) = run_tail(row)?;
    Ok(Run {
        id: row.get(0)?,
        org_id: row.get(1)?,
        repo_id: row.get(2)?,
        kind: row.get(3)?,
        name: row.get(4)?,
        spec: row.get(5)?,
        commit: row.get(6)?,
        branch: row.get(7)?,
        trigger: row.get(8)?,
        status: row.get(9)?,
        builder: row.get(10)?,
        system: row.get(11)?,
        note: row.get(12)?,
        build_id,
        queued_at,
        started_at,
        finished_at,
        output,
        source,
    })
}

type Tail = (Option<i64>, i64, Option<i64>, Option<i64>, String, String);

fn run_tail(row: &rusqlite::Row) -> rusqlite::Result<Tail> {
    Ok((
        row.get(13)?,
        row.get(14)?,
        row.get(15)?,
        row.get(16)?,
        row.get(17)?,
        row.get(18)?,
    ))
}

pub(crate) fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

#[derive(Clone)]
pub struct Runs {
    db: Db,
    shell: Shell,
    builds: Builds,
    devices: Devices,
    builders: Arc<Vec<Builder>>,
    ssh: Arc<builders::Ssh>,
    nix: Arc<PathBuf>,
    busy: Arc<Mutex<HashSet<String>>>,
    wake: Arc<Notify>,
    done: broadcast::Sender<i64>,
    logs: Arc<PathBuf>,
    stage: Arc<PathBuf>,
    agents: agents::Agents,
    filer: mpsc::Sender<Filing>,
    filings: Arc<Mutex<Option<mpsc::Receiver<Filing>>>>,
    attempts: Arc<Limiter>,
}

#[derive(Default)]
struct Queued {
    kind: String,
    name: String,
    commit: String,
    branch: String,
    trigger: String,
    spec: String,
    source: String,
    build_id: Option<i64>,
}

/// chimera runs programs unsandboxed with chi's own rights, so it never runs a tree an agent wrote.
fn agent_tree(source: &str, builder: &str) -> Option<PathBuf> {
    (!source.is_empty() && builder != LOCAL).then(|| PathBuf::from(source))
}

fn local_system() -> String {
    format!("{}-linux", std::env::consts::ARCH)
}

fn requeue(conn: &mut Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE runs SET status = 'failed', note = 'chi restarted while this ran', finished_at = ?1
         WHERE status = 'running' AND kind IN ('routine', 'recipe')",
        [now()],
    )?;
    conn.execute(
        "UPDATE runs SET status = 'failed', note = 'chi restarted while its routine ran', finished_at = ?1
         WHERE status = 'queued' AND kind = 'recipe' AND trigger LIKE 'routine #%'",
        [now()],
    )?;
    conn.execute(
        "UPDATE runs SET status = 'queued', builder = '', system = '', started_at = NULL,
           note = 'requeued after a chi restart' WHERE status = 'running'",
        [],
    )
}

fn idle_note(
    builders: &[Builder],
    busy: &HashSet<String>,
    fits: impl Fn(&str) -> bool,
) -> &'static str {
    if builders
        .iter()
        .any(|builder| fits(&builder.system) && busy.contains(&builder.name))
    {
        "waiting for a free builder"
    } else {
        "no builder online"
    }
}

fn pushed(event: &Value) -> Option<(&str, &str)> {
    let branch = event["ref"].as_str()?.strip_prefix("refs/heads/")?;
    let commit = event["after"].as_str()?;
    let real = commit.len() == 40 && commit.bytes().any(|b| b != b'0');
    (event["repository"]["fork"] != true && event["deleted"] != true && real)
        .then_some((branch, commit))
}

fn pick(specs: &Value, name: &str, branch: &str) -> Vec<(String, Value)> {
    let Some(specs) = specs.as_object() else {
        return Vec::new();
    };
    specs
        .iter()
        .filter(|(key, spec)| {
            let on_push = spec["on"]["push"]["branches"]
                .as_array()
                .is_some_and(|branches| branches.iter().any(|b| b == branch));
            plain(key)
                && if name.is_empty() {
                    on_push && spec["env"] != "production"
                } else {
                    *key == name
                }
        })
        .map(|(key, spec)| (key.clone(), spec.clone()))
        .collect()
}

fn reference_ok(reference: &str) -> bool {
    !reference.is_empty()
        && reference.len() <= 200
        && !reference.contains("..")
        && !reference.starts_with(['/', '-'])
        && reference
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'))
}

fn manual_allowed(spec: &Value, trigger: &str) -> Result<(), String> {
    if spec["on"]["manual"] != true {
        return Err("the pipeline has no on.manual, so it does not start by hand".to_owned());
    }
    if spec["env"] == "production" && trigger != "owner" {
        return Err("a production pipeline starts only from the runs page, by an owner who re-enters the password".to_owned());
    }
    Ok(())
}

fn apps(spec: &Value) -> impl Iterator<Item = &Value> {
    spec["apps"].as_array().into_iter().flatten()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or("").to_owned()
}

fn pipelines(specs: &Value) -> Vec<Pipeline> {
    let apps = |spec| {
        apps(spec)
            .map(|app| App {
                id: text(&app["id"]),
                platform: text(&app["platform"]),
            })
            .collect()
    };
    specs
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, spec)| Pipeline {
            name: name.clone(),
            env: text(&spec["env"]),
            apps: apps(spec),
        })
        .collect()
}

fn matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        Some((head, tail)) => {
            name.len() >= head.len() + tail.len() && name.starts_with(head) && name.ends_with(tail)
        }
        None => name == pattern,
    }
}

fn artifacts(spec: &Value, files: &[PathBuf]) -> Vec<(String, PathBuf)> {
    apps(spec)
        .flat_map(|app| {
            let pattern = app["artifact"].as_str().unwrap_or("");
            files
                .iter()
                .filter(move |file| {
                    file.file_name()
                        .is_some_and(|name| matches(pattern, &name.to_string_lossy()))
                })
                .map(move |file| (text(&app["id"]), file.clone()))
        })
        .collect()
}

impl Runs {
    pub fn open(
        data: &Path,
        shell: Shell,
        builds: Builds,
        devices: Devices,
        agents: agents::Agents,
    ) -> Result<Self, String> {
        let path = data.join("runs.db");
        let db = Db::open(&path, include_str!("schema.sql")).map_err(|e| e.to_string())?;
        let conn = Connection::open(&path).map_err(|e| e.to_string())?;
        for column in ["output", "source"] {
            shell::add_column(&conn, "runs", column, "TEXT NOT NULL DEFAULT ''")
                .map_err(|e| e.to_string())?;
        }
        let (logs, stage) = (data.join("run-logs"), data.join("dispatch"));
        let _ = std::fs::remove_dir_all(&stage);
        for dir in [&logs, &stage, &data.join("builder")] {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let (filer, filings) = mpsc::channel(8);
        let runs = Self {
            db,
            shell,
            builds,
            devices,
            builders: Arc::new(builders::from_env()?),
            ssh: Arc::new(builders::Ssh::from_env(data.join("builder"))),
            nix: Arc::new(std::env::var_os("CHI_NIX").map_or_else(|| "nix".into(), PathBuf::from)),
            busy: Arc::default(),
            wake: Arc::default(),
            done: broadcast::channel(64).0,
            logs: Arc::new(logs),
            stage: Arc::new(stage),
            agents,
            filer,
            filings: Arc::new(Mutex::new(Some(filings))),
            attempts: Arc::new(Limiter::new(1.0 / 60.0, 5.0)),
        };
        tokio::spawn(runs.clone().work());
        tokio::spawn(runs.clone().triggers());
        Ok(runs)
    }

    pub fn filings(&self) -> Option<mpsc::Receiver<Filing>> {
        self.filings
            .lock()
            .expect("never held across a panic")
            .take()
    }

    pub fn ui(&self) -> axum::Router {
        shell::mount("/runs", ui::routes(), self.clone())
    }

    pub async fn manual(
        &self,
        ctx: &Ctx,
        repo_id: i64,
        name: &str,
        reference: &str,
        trigger: &str,
    ) -> Result<i64, Failure> {
        if !plain(name) || !reference_ok(reference) {
            return Err(Failure::bad_request(
                "the pipeline must be a plain name and the ref a branch or commit",
            ));
        }
        let repo = self
            .shell
            .repo(ctx.org_id, repo_id)
            .await?
            .ok_or_else(Failure::not_found)?;
        let slug = builds::slug(&repo.url)
            .ok_or_else(|| Failure::bad_request("the repo has no GitHub url"))?;
        let commit = source::head(&slug, reference)
            .await
            .map_err(|error| Failure::bad_request(&error))?;
        let source = source::prefetch(&self.nix, &slug, &commit)
            .await
            .map_err(|error| Failure::bad_request(&error))?;
        let specs = source::specs(&self.nix, &source, "pipelines")
            .await
            .map_err(|error| Failure::bad_request(&error))?;
        manual_allowed(&specs[name], trigger).map_err(|error| Failure::bad_request(&error))?;
        let branch = if commit.starts_with(reference) {
            ""
        } else {
            reference
        };
        self.enqueue(&repo, "build", name, &commit, branch, trigger)
            .await
    }

    pub async fn enqueue(
        &self,
        repo: &Repo,
        kind: &str,
        name: &str,
        commit: &str,
        branch: &str,
        trigger: &str,
    ) -> Result<i64, Failure> {
        if !KINDS.contains(&kind) || !(name.is_empty() || plain(name)) || branch.len() > 200 {
            return Err(Failure::bad_request(
                "unknown kind, or a name or branch that is not plain",
            ));
        }
        let [kind, name, commit, branch, trigger] =
            [kind, name, commit, branch, trigger].map(str::to_owned);
        self.insert(
            repo,
            Queued {
                kind,
                name,
                commit,
                branch,
                trigger,
                ..Queued::default()
            },
        )
        .await
    }

    async fn insert(&self, repo: &Repo, queued: Queued) -> Result<i64, Failure> {
        let (org_id, repo_id) = (repo.org_id, repo.id);
        let id = self
            .db
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO runs (org_id, repo_id, kind, name, commit_sha, branch, trigger, spec, source, build_id, status, queued_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'queued', ?11)",
                    rusqlite::params![
                        org_id,
                        repo_id,
                        queued.kind,
                        queued.name,
                        queued.commit,
                        queued.branch,
                        queued.trigger,
                        queued.spec,
                        queued.source,
                        queued.build_id,
                        now()
                    ],
                )?;
                Ok(conn.last_insert_rowid())
            })
            .await?;
        self.wake.notify_one();
        self.shell.publish(org_id, "runs");
        Ok(id)
    }

    pub async fn recipe(&self, repo: &Repo, commit: &str, name: &str) -> Result<i64, Failure> {
        if name.is_empty() {
            return Err(Failure::bad_request("a recipe needs a name"));
        }
        self.enqueue(repo, "recipe", name, commit, "", "routine")
            .await
    }

    pub async fn pushed(&self, repos: &[Repo], event: &Value) -> Result<usize, Failure> {
        let Some((branch, commit)) = pushed(event) else {
            return Ok(0);
        };
        let repos: Vec<&Repo> = repos
            .iter()
            .filter(|repo| builds::slug(&repo.url).is_some())
            .collect();
        for repo in &repos {
            self.enqueue(repo, "build", "", commit, branch, "push")
                .await?;
            self.learn(repo, branch, commit, event);
        }
        Ok(repos.len())
    }

    pub async fn run(&self, id: i64) -> Result<Option<Run>, Failure> {
        self.db
            .call(move |conn| {
                conn.query_row(
                    &format!("SELECT {RUN_COLUMNS} FROM runs WHERE id = ?1"),
                    [id],
                    run_row,
                )
                .optional()
            })
            .await
    }

    pub async fn wait(&self, id: i64) -> Result<Run, Failure> {
        let mut done = self.done.subscribe();
        loop {
            let run = self.run(id).await?.ok_or_else(Failure::not_found)?;
            if !matches!(run.status.as_str(), "queued" | "running") {
                return Ok(run);
            }
            let _ = tokio::time::timeout(EVERY, done.recv()).await;
        }
    }

    fn log(&self, id: i64) -> PathBuf {
        self.logs.join(format!("{id}.log"))
    }

    async fn select(&self, filter: &'static str) -> Result<Vec<Run>, Failure> {
        self.db
            .call(move |conn| {
                conn.prepare(&format!(
                    "SELECT {RUN_COLUMNS} FROM runs WHERE {filter} ORDER BY id"
                ))?
                .query_map([], run_row)?
                .collect()
            })
            .await
    }

    async fn set(
        &self,
        run: &Run,
        status: &'static str,
        note: String,
        build_id: Option<i64>,
    ) -> Result<(), Failure> {
        let id = run.id;
        self.db
            .call(move |conn| {
                conn.execute(
                    "UPDATE runs SET status = ?2, note = ?3, build_id = coalesce(?4, build_id),
                       finished_at = CASE WHEN ?2 IN ('done', 'failed') THEN ?5 ELSE finished_at END
                     WHERE id = ?1",
                    (id, status, note, build_id, now()),
                )
            })
            .await?;
        self.shell.publish(run.org_id, "runs");
        Ok(())
    }

    async fn work(self) {
        if let Err(Failure(_, message)) = self.db.call(requeue).await {
            eprintln!("runs: could not requeue interrupted runs: {message}");
        }
        loop {
            if let Err(Failure(_, message)) = self.tick().await {
                eprintln!("runs: {message}");
            }
            let _ = tokio::time::timeout(EVERY, self.wake.notified()).await;
        }
    }

    async fn tick(&self) -> Result<(), Failure> {
        for run in self
            .select("status = 'queued' AND spec = '' AND kind IN ('build', 'recipe')")
            .await?
        {
            if let Err(error) = self.resolve(&run).await {
                self.set(&run, "failed", error, None).await?;
            }
        }
        self.place_routine().await?;
        let ready = self
            .select("status = 'queued' AND spec != '' AND kind IN ('build', 'recipe')")
            .await?;
        if ready.is_empty() {
            return Ok(());
        }
        let busy = self.busy.lock().expect("never held across a panic").clone();
        let mut up = self.up(&busy).await;
        let mut local_free = !busy.contains(LOCAL);
        for run in ready {
            self.place(run, &mut up, &mut local_free).await?;
        }
        Ok(())
    }

    async fn up(&self, busy: &HashSet<String>) -> Vec<(u8, usize)> {
        let mut probes = tokio::task::JoinSet::new();
        for (index, builder) in self.builders.iter().enumerate() {
            if !busy.contains(&builder.name) {
                let (ssh, builder) = (self.ssh.clone(), builder.clone());
                probes.spawn(async move { (index, builders::probe(&ssh, &builder).await) });
            }
        }
        let mut up: Vec<(u8, usize)> = probes
            .join_all()
            .await
            .into_iter()
            .filter_map(|(index, probe)| Some((builders::score(index == 0, &probe?), index)))
            .collect();
        up.sort();
        up
    }

    async fn place(
        &self,
        run: Run,
        up: &mut Vec<(u8, usize)>,
        local_free: &mut bool,
    ) -> Result<(), Failure> {
        let spec: Value = serde_json::from_str(&run.spec).unwrap_or_default();
        let fits = |system: &str| {
            spec["systems"]
                .as_array()
                .is_some_and(|systems| systems.iter().any(|s| s == system))
        };
        if run.kind == "recipe" && fits(&local_system()) {
            if std::mem::take(local_free) {
                self.start(run, self.local()).await?;
            }
            return Ok(());
        }
        match up
            .iter()
            .position(|(_, index)| fits(&self.builders[*index].system))
        {
            Some(at) => {
                let (_, index) = up.remove(at);
                self.start(run, self.builders[index].clone()).await
            }
            None => {
                let note = {
                    let busy = self.busy.lock().expect("never held across a panic");
                    idle_note(&self.builders, &busy, fits)
                };
                if run.note == note {
                    return Ok(());
                }
                self.set(&run, "queued", note.to_owned(), None).await
            }
        }
    }

    async fn place_routine(&self) -> Result<(), Failure> {
        if self
            .busy
            .lock()
            .expect("never held across a panic")
            .contains(AGENT)
        {
            return Ok(());
        }
        let queued = self
            .select("status = 'queued' AND kind = 'routine'")
            .await?;
        match queued.into_iter().next() {
            Some(run) => {
                let agent = Builder {
                    name: AGENT.to_owned(),
                    ..self.local()
                };
                self.start(run, agent).await
            }
            None => Ok(()),
        }
    }

    fn local(&self) -> Builder {
        Builder {
            name: LOCAL.to_owned(),
            ssh: String::new(),
            system: local_system(),
            nix: self.nix.display().to_string(),
            probe: String::new(),
        }
    }

    async fn resolve(&self, run: &Run) -> Result<(), String> {
        let (repo, slug) = self.source_repo(run).await?;
        let source = source::prefetch(&self.nix, &slug, &run.commit).await?;
        let output = if run.kind == "build" {
            "pipelines"
        } else {
            "recipes"
        };
        let specs = source::specs(&self.nix, &source, output).await?;
        if run.kind == "build" {
            let declared = self
                .devices
                .declare(run.org_id, run.repo_id, pipelines(&specs));
            if let Err(Failure(_, message)) = declared.await {
                eprintln!("runs: apps of run {} not declared: {message}", run.id);
            }
        }
        let picked = pick(&specs, &run.name, &run.branch);
        let (id, first) = (run.id, picked.first().cloned());
        let Some((name, spec)) = first else {
            if run.name.is_empty() {
                self.db
                    .call(move |conn| conn.execute("DELETE FROM runs WHERE id = ?1", [id]))
                    .await
                    .map_err(|f| f.1)?;
                self.shell.publish(run.org_id, "runs");
                return Ok(());
            }
            return Err(format!(
                "the repo flake has no {output}.{} at this commit",
                run.name
            ));
        };
        let spec = spec.to_string();
        self.db
            .call(move |conn| {
                conn.execute(
                    "UPDATE runs SET name = ?2, spec = ?3 WHERE id = ?1",
                    (id, name, spec),
                )
            })
            .await
            .map_err(|f| f.1)?;
        for (name, spec) in picked.into_iter().skip(1) {
            let id = self
                .enqueue(
                    &repo,
                    &run.kind,
                    &name,
                    &run.commit,
                    &run.branch,
                    &run.trigger,
                )
                .await
                .map_err(|f| f.1)?;
            let spec = spec.to_string();
            self.db
                .call(move |conn| {
                    conn.execute("UPDATE runs SET spec = ?2 WHERE id = ?1", (id, spec))
                })
                .await
                .map_err(|f| f.1)?;
        }
        Ok(())
    }

    async fn source_repo(&self, run: &Run) -> Result<(Repo, String), String> {
        let repo = self
            .shell
            .repo(run.org_id, run.repo_id)
            .await
            .map_err(|f| f.1)?
            .ok_or("the repo is gone")?;
        let slug = builds::slug(&repo.url).ok_or("the repo has no GitHub url")?;
        Ok((repo, slug))
    }

    async fn start(&self, run: Run, builder: Builder) -> Result<(), Failure> {
        let (id, name, system) = (run.id, builder.name.clone(), builder.system.clone());
        let claimed = self
            .db
            .call(move |conn| {
                conn.execute(
                    "UPDATE runs SET status = 'running', builder = ?2, system = ?3, note = '', started_at = ?4
                     WHERE id = ?1 AND status = 'queued'",
                    (id, name, system, now()),
                )
            })
            .await?;
        if claimed == 0 {
            return Ok(());
        }
        self.busy
            .lock()
            .expect("never held across a panic")
            .insert(builder.name.clone());
        self.shell.publish(run.org_id, "runs");
        let runs = self.clone();
        tokio::spawn(async move {
            let (status, note, build_id) = runs.outcome(&run, &builder).await;
            let _ = tokio::fs::remove_dir_all(runs.stage.join(run.id.to_string())).await;
            if let Err(Failure(_, message)) = runs.set(&run, status, note, build_id).await {
                eprintln!("runs: run {} not saved: {message}", run.id);
            }
            runs.busy
                .lock()
                .expect("never held across a panic")
                .remove(&builder.name);
            let _ = runs.done.send(run.id);
            runs.wake.notify_one();
        });
        Ok(())
    }

    async fn outcome(&self, run: &Run, builder: &Builder) -> (&'static str, String, Option<i64>) {
        if run.kind == "routine" {
            return match self.routine(run).await {
                Ok(note) => ("done", note, None),
                Err(error) => ("failed", error, None),
            };
        }
        match self.execute(run, builder).await {
            Ok((true, build_id)) => ("done", String::new(), build_id),
            Ok((false, build_id)) => (
                "failed",
                "the program failed: see the log".to_owned(),
                build_id,
            ),
            Err(error) => ("failed", error, None),
        }
    }

    async fn job_source(
        &self,
        run: &Run,
        builder: &Builder,
        slug: &str,
    ) -> Result<(PathBuf, Vec<String>), String> {
        let commit = source::prefetch(&self.nix, slug, &run.commit).await?;
        let Some(checkout) = agent_tree(&run.source, &builder.name) else {
            return Ok((commit, Vec::new()));
        };
        let work = checkout.clone();
        let skip = tokio::task::spawn_blocking(move || github::untracked(&commit, &work))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("reading the checkout: {e}"))?;
        Ok((checkout, skip))
    }

    async fn execute(&self, run: &Run, builder: &Builder) -> Result<(bool, Option<i64>), String> {
        let (repo, slug) = self.source_repo(run).await?;
        let spec: Value = serde_json::from_str(&run.spec).map_err(|e| e.to_string())?;
        let env = spec["env"].as_str().unwrap_or("").to_owned();
        let build = run.kind == "build";
        let org = self
            .shell
            .org_address(run.org_id)
            .await
            .map_err(|f| f.1)?
            .map(|(org, _)| org)
            .unwrap_or_default();
        let secrets_dir = builds::secrets_dir();
        let secrets = spec["secrets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|_| build)
            .map(|name| {
                let name = name
                    .as_str()
                    .filter(|name| plain(name))
                    .ok_or("a secret name is not plain")?;
                builds::secret(secrets_dir.as_deref(), &repo, &org, &env, name)
                    .map(|path| (name.to_owned(), path))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let (source, skip) = self.job_source(run, builder, &slug).await?;
        let job = dispatch::Job {
            id: run.id,
            build,
            name: run.name.clone(),
            source,
            skip,
            commit_count: source::commit_count(&slug, &run.commit).await?,
            slug: slug.clone(),
            commit: run.commit.clone(),
            branch: run.branch.clone(),
            env: env.clone(),
            url: self.shell.url(""),
        };
        let token = self
            .shell
            .run_token(repo.id, TOKEN_TTL)
            .await
            .map_err(|f| f.1)?;
        let stage = self.stage.join(run.id.to_string());
        let ran = dispatch::run(
            &job,
            builder,
            &self.ssh,
            &token,
            &secrets,
            &stage,
            &self.log(run.id),
        )
        .await;
        let _ = self.shell.revoke_run_token(&token).await;
        let ok = ran?;
        if !build {
            return Ok((ok, None));
        }
        let output = RunOutput {
            changes: if ok {
                self.changes(run, &slug).await
            } else {
                None
            },
            repo,
            commit: run.commit.clone(),
            branch: run.branch.clone(),
            builder: builder.name.clone(),
            pipeline: run.name.clone(),
            steps: spec["steps"] == true,
            env,
            ok,
        };
        let (build_id, version, files) = self
            .builds
            .store_run(output, stage.join("out"))
            .await
            .map_err(|f| f.1)?;
        if ok {
            self.hand_over(run, &spec, build_id, version, &files).await;
        }
        Ok((ok, Some(build_id)))
    }

    async fn changes(&self, run: &Run, slug: &str) -> Option<builds::Changes> {
        let base = self
            .builds
            .last_good(run.repo_id, &run.name)
            .await
            .map_err(|failure| failure.1);
        let changes = match base {
            Ok(base) => {
                let base = base.filter(|base| *base != run.commit);
                source::changes(slug, base.as_deref(), &run.commit).await
            }
            Err(error) => Err(error),
        };
        changes
            .inspect_err(|error| eprintln!("runs: changes of run {}: {error}", run.id))
            .ok()
    }

    async fn hand_over(
        &self,
        run: &Run,
        spec: &Value,
        build_id: i64,
        version: String,
        files: &[PathBuf],
    ) {
        let built = Built {
            org_id: run.org_id,
            repo_id: run.repo_id,
            build_id,
            version,
            artifacts: artifacts(spec, files),
        };
        let handed = if spec["install"] == "auto" {
            self.devices.auto_install(&built).await.map(drop)
        } else {
            self.devices.built(&built).await
        };
        if let Err(Failure(_, message)) = handed {
            eprintln!("runs: build {build_id} not handed to devices: {message}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_real_pushes_to_a_branch_of_the_repo_itself_build() {
        let sha = "a".repeat(40);
        let event = |r#ref: &str, after: &str, fork: bool, deleted: bool| json!({ "ref": r#ref, "after": after, "deleted": deleted, "repository": { "fork": fork } });
        assert_eq!(
            pushed(&event("refs/heads/main", &sha, false, false)),
            Some(("main", sha.as_str()))
        );
        assert_eq!(pushed(&event("refs/heads/main", &sha, true, false)), None);
        assert_eq!(pushed(&event("refs/heads/main", &sha, false, true)), None);
        assert_eq!(pushed(&event("refs/tags/v1", &sha, false, false)), None);
        assert_eq!(
            pushed(&event("refs/heads/main", &"0".repeat(40), false, false)),
            None
        );
    }

    #[test]
    fn pushes_pick_their_branch_and_never_production() {
        let specs = json!({
            "dev": { "on": { "push": { "branches": ["main"] } }, "env": "development" },
            "prod": { "on": { "push": { "branches": ["main"] } }, "env": "production" },
            "manual": { "on": { "manual": true }, "env": "staging" },
            "bad name": { "on": { "push": { "branches": ["main"] } }, "env": "staging" },
        });
        let names = |name: &str, branch: &str| -> Vec<String> {
            pick(&specs, name, branch)
                .into_iter()
                .map(|(name, _)| name)
                .collect()
        };
        assert_eq!(names("", "main"), ["dev"]);
        assert!(names("", "feature").is_empty());
        assert_eq!(names("prod", ""), ["prod"]);
        assert_eq!(names("manual", ""), ["manual"]);
        assert!(manual_allowed(&specs["manual"], "manual").is_ok());
        assert!(manual_allowed(&specs["dev"], "owner").is_err());
        let prod = json!({ "on": { "manual": true }, "env": "production" });
        assert!(manual_allowed(&prod, "manual").is_err());
        assert!(manual_allowed(&prod, "owner").is_ok());
        assert!(reference_ok("release/1.2") && reference_ok(&"a".repeat(40)));
        assert!(
            !reference_ok("")
                && !reference_ok("a..b")
                && !reference_ok("-x")
                && !reference_ok("a?b")
        );
    }

    #[test]
    fn artifacts_go_to_the_apps_whose_pattern_they_match() {
        let spec = json!({ "apps": [
            { "id": "app.dev", "platform": "android", "artifact": "*.apk" },
            { "id": "app.ios", "platform": "ios", "artifact": "App.ipa" },
            { "id": "app.none", "platform": "android" },
        ] });
        let files = [
            PathBuf::from("/b/app-dev.apk"),
            PathBuf::from("/b/App.ipa"),
            PathBuf::from("/b/notes.txt"),
        ];
        assert_eq!(
            artifacts(&spec, &files),
            [
                ("app.dev".to_owned(), files[0].clone()),
                ("app.ios".to_owned(), files[1].clone())
            ]
        );
        assert!(!matches("a*a", "a"));
        let declared = pipelines(&json!({ "dev": { "env": "development", "apps": spec["apps"] } }));
        assert_eq!(
            (
                declared[0].name.as_str(),
                declared[0].env.as_str(),
                declared[0].apps.len()
            ),
            ("dev", "development", 3)
        );
    }

    #[test]
    fn only_remote_builders_get_the_agent_tree() {
        assert_eq!(agent_tree("/w", "nyx"), Some(PathBuf::from("/w")));
        assert_eq!(agent_tree("/w", LOCAL), None);
        assert_eq!(agent_tree("", "nyx"), None);
    }

    #[test]
    fn a_restart_requeues_running_builds_and_fails_routines_and_their_recipes() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        conn.execute(
            "INSERT INTO runs (org_id, repo_id, kind, name, commit_sha, branch, trigger, status, builder, queued_at, started_at)
             VALUES (1, 1, 'build', 'dev', 'c', 'main', 'push', 'running', 'nyx', 0, 1),
                    (1, 1, 'routine', 'r', 'c', 'main', 'schedule', 'running', 'agent', 0, 1),
                    (1, 1, 'recipe', 'a', 'c', 'main', 'routine #2', 'running', 'nyx', 0, 1),
                    (1, 1, 'recipe', 'b', 'c', 'main', 'routine #2', 'queued', '', 0, NULL),
                    (1, 1, 'routine', 'q', 'c', 'main', 'schedule', 'queued', '', 0, NULL)",
            [],
        )
        .unwrap();
        assert_eq!(requeue(&mut conn).unwrap(), 1);
        let rows: Vec<(String, String)> = conn
            .prepare("SELECT status, builder FROM runs ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let statuses: Vec<&str> = rows.iter().map(|(status, _)| status.as_str()).collect();
        assert_eq!(statuses, ["queued", "failed", "failed", "failed", "queued"]);
        assert_eq!(rows[0].1, "");
    }

    #[test]
    fn a_queued_run_waits_for_a_busy_builder_of_its_system() {
        let builder = |name: &str, system: &str| Builder {
            name: name.to_owned(),
            ssh: name.to_owned(),
            system: system.to_owned(),
            nix: "/nix".to_owned(),
            probe: String::new(),
        };
        let builders = [
            builder("nyx", "x86_64-linux"),
            builder("rose", "aarch64-darwin"),
        ];
        let busy = HashSet::from(["nyx".to_owned()]);
        let fits = |system: &str| system == "x86_64-linux";
        assert_eq!(
            idle_note(&builders, &busy, fits),
            "waiting for a free builder"
        );
        assert_eq!(
            idle_note(&builders, &HashSet::new(), fits),
            "no builder online"
        );
        assert_eq!(local_system(), format!("{}-linux", std::env::consts::ARCH));
    }
}
