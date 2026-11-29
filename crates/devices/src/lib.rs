mod phone;
mod ui;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path as FsPath, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Extension, Json, Router, extract::State, middleware, routing::post};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
use shell::{Ctx, Db, Failure, Role, Shell, now};
use tokio::sync::Notify;

const DEFAULT_POLL: u64 = 600;
const TRACKED_ENVS: [&str; 2] = ["development", "staging"];
const PLATFORMS: [&str; 2] = ["android", "ios"];

pub struct Pipeline {
    pub name: String,
    pub env: String,
    pub apps: Vec<App>,
}

pub struct App {
    pub id: String,
    pub platform: String,
}

pub struct Built {
    pub org_id: i64,
    pub repo_id: i64,
    pub build_id: i64,
    pub version: String,
    pub artifacts: Vec<(String, PathBuf)>,
}

#[derive(Clone)]
pub struct Devices {
    db: Db,
    shell: Shell,
    phone: Arc<PathBuf>,
    poll: Duration,
    wake: Arc<Notify>,
    refreshing: Arc<tokio::sync::Mutex<()>>,
    installing: Arc<tokio::sync::Mutex<()>>,
    polled: Arc<Mutex<Polled>>,
}

#[derive(Clone, Default)]
struct Polled {
    at: Option<i64>,
    error: String,
}

type Tracked = BTreeMap<String, (String, String)>;

fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// An id that any non-development, non-staging pipeline declares is never tracked, even when a staging pipeline declares it too.
fn tracked_apps(declared: &[(String, String, String)]) -> Tracked {
    let tracked_env = |env: &str| TRACKED_ENVS.contains(&env);
    let excluded: BTreeSet<&str> = declared
        .iter()
        .filter(|(_, _, env)| !tracked_env(env))
        .map(|(id, _, _)| id.as_str())
        .collect();
    declared
        .iter()
        .filter(|(id, _, env)| tracked_env(env) && !excluded.contains(id.as_str()))
        .map(|(id, platform, env)| (id.clone(), (platform.clone(), env.clone())))
        .collect()
}

fn tracked(conn: &Connection) -> rusqlite::Result<Tracked> {
    let declared: Vec<(String, String, String)> = conn
        .prepare("SELECT app_id, platform, env FROM apps ORDER BY app_id, env")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(tracked_apps(&declared))
}

fn fresh(online: bool, seen_at: i64, now: i64, poll: i64) -> bool {
    online && now - seen_at <= 2 * poll
}

fn matching_build(newest_first: &[(i64, String)], version: &phone::Version) -> Option<i64> {
    newest_first
        .iter()
        .find(|(_, built)| *built == version.name || *built == version.code)
        .map(|(id, _)| *id)
}

fn store_listed(conn: &mut Connection, listed: &[phone::Listed], at: i64) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    tx.execute("UPDATE devices SET online = 0", [])?;
    for device in listed {
        let online = device.running();
        tx.execute(
            "INSERT INTO devices (id, label, platform, kind, host, reach, held, online, seen_at, listed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT (id) DO UPDATE SET label = excluded.label, platform = excluded.platform, kind = excluded.kind,
               host = excluded.host, reach = excluded.reach, held = excluded.held, online = excluded.online,
               seen_at = coalesce(excluded.seen_at, devices.seen_at), listed_at = excluded.listed_at",
            (
                &device.id,
                &device.label,
                &device.os,
                &device.kind,
                device.host(),
                &device.reach,
                device.held(),
                online,
                online.then_some(at),
                at,
            ),
        )?;
    }
    tx.commit()
}

fn forget_untracked(conn: &Connection, tracked: &Tracked) -> rusqlite::Result<()> {
    let present: Vec<String> = conn
        .prepare("SELECT DISTINCT app_id FROM installs")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for app in present.iter().filter(|app| !tracked.contains_key(*app)) {
        conn.execute("DELETE FROM installs WHERE app_id = ?1", [app])?;
    }
    Ok(())
}

struct Seen {
    device_id: String,
    platform: String,
    host: String,
    app_id: String,
    env: String,
    version: Option<phone::Version>,
    at: i64,
}

fn record_seen(conn: &Connection, seen: &Seen) -> rusqlite::Result<()> {
    let Some(version) = &seen.version else {
        conn.execute(
            "DELETE FROM installs WHERE device_id = ?1 AND app_id = ?2",
            (&seen.device_id, &seen.app_id),
        )?;
        return Ok(());
    };
    let builds: Vec<(i64, String)> = conn
        .prepare("SELECT build_id, version FROM builds WHERE app_id = ?1 ORDER BY build_id DESC")?
        .query_map([&seen.app_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    conn.execute(
        "INSERT OR REPLACE INTO installs (device_id, platform, host, app_id, env, version_name, version_code, build_id, seen_at, source)
         VALUES (?1, ?9, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'phone')",
        (
            &seen.device_id,
            &seen.host,
            &seen.app_id,
            &seen.env,
            &version.name,
            &version.code,
            matching_build(&builds, version),
            seen.at,
            &seen.platform,
        ),
    )?;
    Ok(())
}

impl Devices {
    pub fn open(data: &FsPath, shell: Shell) -> Result<Self, String> {
        let db = Db::open(&data.join("devices.db"), include_str!("schema.sql"))
            .map_err(|e| e.to_string())?;
        let poll = match std::env::var("CHI_DEVICES_POLL") {
            Err(_) => DEFAULT_POLL,
            Ok(value) => value
                .parse::<u64>()
                .map_err(|_| format!("CHI_DEVICES_POLL is a number of seconds, not {value}"))?
                .max(60),
        };
        let devices = Self {
            db,
            shell,
            phone: Arc::new(
                std::env::var_os("CHI_PHONE").map_or_else(|| PathBuf::from("phone"), PathBuf::from),
            ),
            poll: Duration::from_secs(poll),
            wake: Arc::default(),
            refreshing: Arc::default(),
            installing: Arc::default(),
            polled: Arc::default(),
        };
        let poller = devices.clone();
        tokio::spawn(async move {
            let swept = poller
                .db
                .call(|conn| {
                    conn.execute(
                        "UPDATE attempts SET status = 'failed', message = 'chi restarted during the install', finished_at = ?1 WHERE status = 'running'",
                        [now()],
                    )
                })
                .await;
            if let Err(Failure(_, message)) = swept {
                eprintln!("devices: could not fail interrupted installs: {message}");
            }
            loop {
                poller.refresh().await;
                let _ = tokio::time::timeout(poller.poll, poller.wake.notified()).await;
            }
        });
        Ok(devices)
    }

    pub fn ui(&self) -> Router {
        ui::routes(self.clone())
    }

    pub fn api(&self) -> Router {
        Router::new()
            .route("/api/devices/install", post(api_install))
            .route_layer(middleware::from_fn_with_state(
                self.shell.clone(),
                shell::bearer,
            ))
            .with_state(self.clone())
    }

    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub async fn declare(
        &self,
        org_id: i64,
        repo_id: i64,
        pipelines: Vec<Pipeline>,
    ) -> Result<(), Failure> {
        for app in pipelines.iter().flat_map(|pipeline| &pipeline.apps) {
            if !plain_id(&app.id) || !PLATFORMS.contains(&app.platform.as_str()) {
                return Err(Failure::bad_request(&format!(
                    "app {:?} needs a plain id and platform android or ios",
                    app.id
                )));
            }
        }
        self.db
            .call(move |conn| {
                let tx = conn.transaction()?;
                tx.execute("DELETE FROM apps WHERE repo_id = ?1", [repo_id])?;
                for pipeline in &pipelines {
                    for app in &pipeline.apps {
                        tx.execute(
                            "INSERT OR REPLACE INTO apps (org_id, repo_id, pipeline, app_id, platform, env) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                            (org_id, repo_id, &pipeline.name, &app.id, &app.platform, &pipeline.env),
                        )?;
                    }
                }
                tx.commit()
            })
            .await
    }

    pub async fn built(&self, build: &Built) -> Result<(), Failure> {
        let (org_id, repo_id, build_id, version) = (
            build.org_id,
            build.repo_id,
            build.build_id,
            build.version.clone(),
        );
        let artifacts = build.artifacts.clone();
        if artifacts.iter().any(|(_, path)| !path.is_absolute()) {
            return Err(Failure::bad_request("artifact paths are absolute"));
        }
        self.db
            .call(move |conn| {
                let tracked = tracked(conn)?;
                for (app_id, path) in artifacts.iter().filter(|(app_id, _)| tracked.contains_key(app_id)) {
                    conn.execute(
                        "INSERT OR REPLACE INTO builds (build_id, org_id, repo_id, app_id, version, artifact, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        (build_id, org_id, repo_id, app_id, &version, path.to_string_lossy(), now()),
                    )?;
                }
                Ok(())
            })
            .await?;
        self.shell.publish(org_id, "devices");
        Ok(())
    }

    pub async fn auto_install(&self, build: &Built) -> Result<Vec<i64>, Failure> {
        self.built(build).await?;
        let build_id = build.build_id;
        let targets: Vec<(String, String)> = self
            .db
            .call(move |conn| {
                conn.prepare(
                    "SELECT i.device_id, i.app_id FROM installs i
                     JOIN devices d ON d.id = i.device_id
                     JOIN builds b ON b.app_id = i.app_id AND b.build_id = ?1
                     WHERE d.online = 1 AND (i.build_id IS NULL OR i.build_id != ?1)",
                )?
                .query_map([build_id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
            })
            .await?;
        let mut queued = Vec::new();
        for (device_id, app_id) in targets {
            match self
                .queue(
                    build.org_id,
                    device_id.clone(),
                    app_id.clone(),
                    build_id,
                    "auto".to_owned(),
                )
                .await
            {
                Ok(id) => queued.push(id),
                Err(Failure(_, message)) => {
                    eprintln!("devices: not installing {app_id} on {device_id}: {message}")
                }
            }
        }
        Ok(queued)
    }

    pub async fn install(
        &self,
        ctx: &Ctx,
        device_id: String,
        app_id: String,
        build_id: i64,
    ) -> Result<i64, Failure> {
        ctx.require(Role::Maintainer)?;
        self.queue(ctx.org_id, device_id, app_id, build_id, ctx.email.clone())
            .await
    }

    async fn queue(
        &self,
        org_id: i64,
        device_id: String,
        app_id: String,
        build_id: i64,
        requester: String,
    ) -> Result<i64, Failure> {
        let (device, app) = (device_id.clone(), app_id.clone());
        let (platform, ours, artifact, device_platform) = self
            .db
            .call(move |conn| {
                let platform = tracked(conn)?.remove(&app).map(|(platform, _)| platform);
                let ours: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM apps WHERE org_id = ?1 AND app_id = ?2)",
                    (org_id, &app),
                    |row| row.get(0),
                )?;
                let artifact: Option<(String, String)> = conn
                    .query_row(
                        "SELECT artifact, version FROM builds WHERE build_id = ?1 AND app_id = ?2 AND org_id = ?3",
                        (build_id, &app, org_id),
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .ok();
                let device_platform: Option<String> = conn
                    .query_row("SELECT platform FROM devices WHERE id = ?1", [&device], |row| row.get(0))
                    .ok();
                Ok((platform, ours, artifact, device_platform))
            })
            .await?;
        let platform = platform.filter(|_| ours).ok_or_else(|| {
            Failure::bad_request(
                "only development and staging apps this org declares are installed",
            )
        })?;
        let (artifact, version) =
            artifact.ok_or_else(|| Failure::bad_request("no such build of that app"))?;
        if !tokio::fs::try_exists(&artifact).await.unwrap_or(false) {
            return Err(Failure::bad_request(&format!(
                "build {build_id} of {app_id} expired: its artifact is gone, install a newer build"
            )));
        }
        let device_platform = device_platform
            .ok_or_else(|| Failure::bad_request("phone never listed that device"))?;
        if device_platform != platform {
            return Err(Failure::bad_request(&format!(
                "{app_id} is a {platform} app and the device runs {device_platform}"
            )));
        }
        let (device, app, who) = (device_id.clone(), app_id.clone(), requester);
        let id = self
            .db
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO attempts (org_id, device_id, app_id, build_id, requester, started_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    (org_id, &device, &app, build_id, &who, now()),
                )?;
                Ok(conn.last_insert_rowid())
            })
            .await?;
        let devices = self.clone();
        tokio::spawn(async move {
            let attempt = Attempt {
                id,
                org_id,
                device_id,
                app_id,
                build_id,
                artifact: PathBuf::from(artifact),
                version,
            };
            devices.attempt(attempt).await;
        });
        self.shell.publish(org_id, "devices");
        Ok(id)
    }

    async fn attempt(&self, attempt: Attempt) {
        let (status, message) = {
            let _one_at_a_time = self.installing.lock().await;
            self.install_now(&attempt.device_id, &attempt.artifact)
                .await
        };
        let org_id = attempt.org_id;
        let message: String = message.chars().take(2000).collect();
        let saved = self
            .db
            .call(move |conn| {
                conn.execute(
                    "UPDATE attempts SET status = ?2, message = ?3, finished_at = ?4 WHERE id = ?1",
                    (attempt.id, status, &message, now()),
                )?;
                if status == "installed" {
                    conn.execute(
                        "INSERT OR REPLACE INTO installs (device_id, platform, host, app_id, env, version_name, version_code, build_id, seen_at, source)
                         SELECT d.id, d.platform, d.host, ?2, coalesce((SELECT env FROM apps WHERE app_id = ?2 LIMIT 1), ''), ?3, NULL, ?4, ?5, 'chi'
                         FROM devices d WHERE d.id = ?1",
                        (&attempt.device_id, &attempt.app_id, &attempt.version, attempt.build_id, now()),
                    )?;
                }
                Ok(())
            })
            .await;
        if let Err(Failure(_, message)) = saved {
            eprintln!("devices: install {} result lost: {message}", attempt.id);
        }
        self.shell.publish(org_id, "devices");
    }

    async fn install_now(&self, device_id: &str, artifact: &FsPath) -> (&'static str, String) {
        let listed = match phone::list(&self.phone).await {
            Ok(listed) => listed,
            Err(error) => return ("failed", error),
        };
        let Some(device) = listed.iter().find(|device| device.id == device_id) else {
            return ("skipped", format!("phone no longer lists {device_id}"));
        };
        if device.hold.is_some() {
            return (
                "skipped",
                format!(
                    "{} is leased by {}, not installing under another session",
                    device.label,
                    device.held()
                ),
            );
        }
        if !device.running() {
            return ("skipped", format!("{} is {}", device.label, device.reach));
        }
        match phone::install(&self.phone, &device.id, artifact).await {
            Ok(said) => ("installed", said),
            Err(said) => ("failed", said),
        }
    }

    pub async fn phone_check(&self) -> shell::Check {
        let outcome = match phone::list(&self.phone).await {
            Ok(listed) => Ok(format!(
                "lists {} devices, {} running",
                listed.len(),
                listed.iter().filter(|device| device.running()).count()
            )),
            Err(error) => Err((
                error,
                "add phone to services.chi.extraPackages or set CHI_PHONE".to_owned(),
            )),
        };
        shell::Check::new("devices", "phone", outcome)
    }

    async fn refresh(&self) {
        let Ok(_one_at_a_time) = self.refreshing.try_lock() else {
            return;
        };
        let error = self.survey().await.err().unwrap_or_default();
        if !error.is_empty() {
            eprintln!("devices: {error}");
        }
        *self
            .polled
            .lock()
            .expect("no holder of the poll status panics") = Polled {
            at: Some(now()),
            error,
        };
        if let Ok(orgs) = self
            .db
            .call(|conn| {
                conn.prepare("SELECT DISTINCT org_id FROM apps")?
                    .query_map([], |row| row.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await
        {
            for org_id in orgs {
                self.shell.publish(org_id, "devices");
            }
        }
    }

    async fn survey(&self) -> Result<(), String> {
        let listed = phone::list(&self.phone).await?;
        let rows = listed.clone();
        let tracked = self
            .db
            .call(move |conn| {
                store_listed(conn, &rows, now())?;
                let tracked = tracked(conn)?;
                forget_untracked(conn, &tracked)?;
                Ok(tracked)
            })
            .await
            .map_err(|failure| failure.1)?;
        let mut errors = Vec::new();
        for device in listed
            .iter()
            .filter(|device| device.running() && (device.os == "android" || device.kind == "sim"))
        {
            for (app_id, (_, env)) in tracked
                .iter()
                .filter(|(_, (platform, _))| *platform == device.os)
            {
                let version = match phone::version(&self.phone, &device.id, app_id).await {
                    Ok(version) => version,
                    Err(error) => {
                        errors.push(format!("{app_id} on {}: {error}", device.label));
                        continue;
                    }
                };
                let seen = Seen {
                    device_id: device.id.clone(),
                    platform: device.os.clone(),
                    host: device.host().to_owned(),
                    app_id: app_id.clone(),
                    env: env.clone(),
                    version,
                    at: now(),
                };
                self.db
                    .call(move |conn| record_seen(conn, &seen))
                    .await
                    .map_err(|failure| failure.1)?;
            }
        }
        match errors.is_empty() {
            true => Ok(()),
            false => Err(errors.join("; ")),
        }
    }
}

struct Attempt {
    id: i64,
    org_id: i64,
    device_id: String,
    app_id: String,
    build_id: i64,
    artifact: PathBuf,
    version: String,
}

#[derive(Deserialize)]
struct ApiInstall {
    org: String,
    device: String,
    app: String,
    build: i64,
}

async fn api_install(
    State(devices): State<Devices>,
    Extension(orgs): Extension<Vec<Ctx>>,
    Json(body): Json<ApiInstall>,
) -> Result<Json<Value>, Failure> {
    let ctx = orgs
        .iter()
        .find(|ctx| ctx.slug == body.org)
        .ok_or_else(Failure::not_found)?;
    let id = devices
        .install(ctx, body.device, body.app, body.build)
        .await?;
    Ok(Json(json!({
        "attempt": id,
        "status": "running",
        "url": devices.shell.url(&ctx.href("/devices")),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(rows: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
        rows.iter()
            .map(|(id, platform, env)| (id.to_string(), platform.to_string(), env.to_string()))
            .collect()
    }

    #[test]
    fn only_development_and_staging_ids_are_tracked() {
        let tracked = tracked_apps(&declared(&[
            ("app.dev", "android", "development"),
            ("app.stg", "ios", "staging"),
            ("app", "android", "production"),
            ("app.shared", "android", "staging"),
            ("app.shared", "android", "production"),
            ("app.odd", "android", "qa"),
        ]));
        assert_eq!(tracked.keys().collect::<Vec<_>>(), ["app.dev", "app.stg"]);
        assert_eq!(tracked["app.stg"], ("ios".to_owned(), "staging".to_owned()));
    }

    #[test]
    fn a_reading_is_last_known_once_offline_or_old() {
        assert!(fresh(true, 1000, 1000 + 1200, 600));
        assert!(!fresh(true, 1000, 1000 + 1201, 600));
        assert!(!fresh(false, 1000, 1000, 600));
    }

    #[test]
    fn a_version_points_at_the_newest_build_that_carries_it() {
        let builds = [
            (12, "2026.6.21".to_owned()),
            (11, "2026.6.21".to_owned()),
            (9, "231".to_owned()),
        ];
        let version = |name: &str, code: &str| phone::Version {
            name: name.to_owned(),
            code: code.to_owned(),
        };
        assert_eq!(
            matching_build(&builds, &version("2026.6.21", "230")),
            Some(12)
        );
        assert_eq!(matching_build(&builds, &version("x", "231")), Some(9));
        assert_eq!(matching_build(&builds, &version("x", "1")), None);
    }

    #[test]
    fn a_survey_keeps_the_last_sighting_of_a_device_gone_offline() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        let mut listed = phone::parse_list(include_str!("../testdata/device-list.json")).unwrap();
        store_listed(&mut conn, &listed, 100).unwrap();
        listed.retain(|device| device.label != "pavlov");
        store_listed(&mut conn, &listed, 200).unwrap();
        let state = |label: &str| -> (bool, Option<i64>, i64) {
            conn.query_row(
                "SELECT online, seen_at, listed_at FROM devices WHERE label = ?1",
                [label],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
        };
        assert_eq!(state("pavlov"), (false, Some(100), 100));
        assert_eq!(state("faraday"), (true, Some(200), 200));
        assert_eq!(state("qa-1"), (false, None, 200));
    }

    #[test]
    fn untracked_ids_are_forgotten_and_absent_apps_dropped() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        conn.execute(
            "INSERT INTO builds (build_id, org_id, repo_id, app_id, version, artifact, at) VALUES (7, 1, 1, 'app.stg', '2026.6.21', '/a.apk', 0)",
            [],
        )
        .unwrap();
        let seen = |app: &str, version| Seen {
            device_id: "d".to_owned(),
            platform: "android".to_owned(),
            host: "rose".to_owned(),
            app_id: app.to_owned(),
            env: "staging".to_owned(),
            version,
            at: 5,
        };
        let v = || {
            Some(phone::Version {
                name: "2026.6.21".to_owned(),
                code: "230".to_owned(),
            })
        };
        record_seen(&conn, &seen("app.stg", v())).unwrap();
        record_seen(&conn, &seen("app.gone", v())).unwrap();
        let build: Option<i64> = conn
            .query_row(
                "SELECT build_id FROM installs WHERE app_id = 'app.stg'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(build, Some(7));
        let tracked = tracked_apps(&declared(&[("app.stg", "android", "staging")]));
        forget_untracked(&conn, &tracked).unwrap();
        record_seen(&conn, &seen("app.stg", None)).unwrap();
        let left: i64 = conn
            .query_row("SELECT count(*) FROM installs", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }
}
