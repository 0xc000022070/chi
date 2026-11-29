use axum::{
    Extension, Form, Json, Router,
    extract::State,
    response::{Html, Redirect},
    routing::{get, post},
};
use maud::html;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use shell::{Ctx, Failure, Role, ago, now, org_page, utc};

use crate::{Devices, fresh, tracked};

const BASE: &str = "devices";

pub fn routes(devices: Devices) -> axum::Router {
    let routes = Router::new()
        .route("/", get(page))
        .route("/json", get(as_json))
        .route("/refresh", post(refresh))
        .route("/install", post(install));
    shell::mount("/devices", routes, devices)
}

#[derive(Serialize)]
struct Device {
    id: String,
    label: String,
    platform: String,
    kind: String,
    host: String,
    reach: String,
    held: String,
    online: bool,
    seen_at: Option<i64>,
    apps: Vec<Install>,
}

#[derive(Serialize)]
struct Install {
    device_id: String,
    app_id: String,
    env: String,
    version_name: String,
    version_code: Option<String>,
    build_id: Option<i64>,
    seen_at: i64,
    source: String,
    fresh: bool,
}

#[derive(Serialize)]
struct App {
    app_id: String,
    platform: String,
    env: String,
    build_id: Option<i64>,
    version: Option<String>,
    behind: Vec<String>,
}

#[derive(Serialize)]
struct Attempt {
    id: i64,
    device_id: String,
    app_id: String,
    build_id: i64,
    requester: String,
    status: String,
    message: String,
    started_at: i64,
    finished_at: Option<i64>,
}

#[derive(Serialize)]
struct Overview {
    polled_at: Option<i64>,
    poll_error: String,
    poll_seconds: u64,
    devices: Vec<Device>,
    apps: Vec<App>,
    attempts: Vec<Attempt>,
}

fn listed(conn: &Connection) -> rusqlite::Result<Vec<Device>> {
    conn.prepare("SELECT id, label, platform, kind, host, reach, held, online, seen_at FROM devices ORDER BY online DESC, label")?
        .query_map([], |row| {
            Ok(Device {
                id: row.get(0)?,
                label: row.get(1)?,
                platform: row.get(2)?,
                kind: row.get(3)?,
                host: row.get(4)?,
                reach: row.get(5)?,
                held: row.get(6)?,
                online: row.get(7)?,
                seen_at: row.get(8)?,
                apps: Vec::new(),
            })
        })?
        .collect()
}

fn seen(conn: &Connection) -> rusqlite::Result<Vec<Install>> {
    conn.prepare("SELECT device_id, app_id, env, version_name, version_code, build_id, seen_at, source FROM installs ORDER BY app_id")?
        .query_map([], |row| {
            Ok(Install {
                device_id: row.get(0)?,
                app_id: row.get(1)?,
                env: row.get(2)?,
                version_name: row.get(3)?,
                version_code: row.get(4)?,
                build_id: row.get(5)?,
                seen_at: row.get(6)?,
                source: row.get(7)?,
                fresh: false,
            })
        })?
        .collect()
}

fn attempts(conn: &Connection, org_id: i64) -> rusqlite::Result<Vec<Attempt>> {
    conn.prepare("SELECT id, device_id, app_id, build_id, requester, status, message, started_at, finished_at FROM attempts WHERE org_id = ?1 ORDER BY id DESC LIMIT 20")?
        .query_map([org_id], |row| {
            Ok(Attempt {
                id: row.get(0)?,
                device_id: row.get(1)?,
                app_id: row.get(2)?,
                build_id: row.get(3)?,
                requester: row.get(4)?,
                status: row.get(5)?,
                message: row.get(6)?,
                started_at: row.get(7)?,
                finished_at: row.get(8)?,
            })
        })?
        .collect()
}

fn apps(
    conn: &Connection,
    org_id: i64,
    ours: &[String],
    installs: &[Install],
    devices: &[Device],
) -> rusqlite::Result<Vec<App>> {
    let mut apps = Vec::new();
    for (app_id, (platform, env)) in tracked(conn)?
        .into_iter()
        .filter(|(app_id, _)| ours.contains(app_id))
    {
        let newest: Option<(i64, String)> = conn
            .query_row(
                "SELECT build_id, version FROM builds WHERE app_id = ?1 AND org_id = ?2 ORDER BY build_id DESC LIMIT 1",
                (&app_id, org_id),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        let behind = installs
            .iter()
            .filter(|install| install.app_id == app_id)
            .filter(|install| {
                newest
                    .as_ref()
                    .is_some_and(|(id, _)| install.build_id != Some(*id))
            })
            .filter_map(|install| devices.iter().find(|device| device.id == install.device_id))
            .map(|device| device.label.clone())
            .collect();
        let (build_id, version) = newest.unzip();
        apps.push(App {
            app_id,
            platform,
            env,
            build_id,
            version,
            behind,
        });
    }
    Ok(apps)
}

fn rows(
    conn: &Connection,
    org_id: i64,
    poll: i64,
) -> rusqlite::Result<(Vec<Device>, Vec<App>, Vec<Attempt>)> {
    let at = now();
    let ours: Vec<String> = conn
        .prepare("SELECT DISTINCT app_id FROM apps WHERE org_id = ?1")?
        .query_map([org_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut devices = listed(conn)?;
    let installs = seen(conn)?;
    let apps = apps(conn, org_id, &ours, &installs, &devices)?;
    for mut install in installs
        .into_iter()
        .filter(|install| ours.contains(&install.app_id))
    {
        if let Some(device) = devices
            .iter_mut()
            .find(|device| device.id == install.device_id)
        {
            install.fresh = fresh(device.online, install.seen_at, at, poll);
            device.apps.push(install);
        }
    }
    Ok((devices, apps, attempts(conn, org_id)?))
}

impl Devices {
    async fn overview(&self, org_id: i64) -> Result<Overview, Failure> {
        let poll = self.poll.as_secs();
        let polled = self
            .polled
            .lock()
            .expect("no holder of the poll status panics")
            .clone();
        let (devices, apps, attempts) = self
            .db
            .call(move |conn| rows(conn, org_id, poll as i64))
            .await?;
        Ok(Overview {
            polled_at: polled.at,
            poll_error: polled.error,
            poll_seconds: poll,
            devices,
            apps,
            attempts,
        })
    }

    pub async fn devices_json(&self, ctx: &Ctx) -> Result<Value, Failure> {
        Ok(serde_json::to_value(self.overview(ctx.org_id).await?)?)
    }
}

async fn page(
    State(devices): State<Devices>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Html<String>, Failure> {
    let view = devices.overview(ctx.org_id).await?;
    let maintainer = ctx.role >= Role::Maintainer;
    let label = |id: &str| {
        view.devices
            .iter()
            .find(|device| device.id == id)
            .map_or_else(|| id.to_owned(), |device| device.label.clone())
    };
    Ok(org_page(
        &ctx,
        "devices",
        html! {
            div data-live="devices" {
                p.dim {
                    @match view.polled_at { Some(at) => { "polled " (ago(at)) }, None => { "not polled yet" } }
                    " · every " (view.poll_seconds / 60) " min · "
                    a href={ (BASE) "/json" } { "json" }
                }
                @if !view.poll_error.is_empty() { p.error { (view.poll_error) } }
                @if maintainer {
                    form.inline method="post" action={ (BASE) "/refresh" } { button { "refresh now" } }
                }
                h2 { "Apps" }
                @if view.apps.is_empty() { p.dim { "No pipeline declares a development or staging app." } }
                @for app in &view.apps {
                    div.row {
                        strong { (app.app_id) " " span.dim { (app.platform) " · " (app.env) } }
                        span {
                            @match (&app.build_id, &app.version) {
                                (Some(build), Some(version)) => { "newest build #" (build) " " (version) }
                                _ => { span.dim { "no good build yet" } }
                            }
                            @if !app.behind.is_empty() { " · " span.badge.warning { "behind" } " " (app.behind.join(", ")) }
                        }
                        @if let (true, Some(build)) = (maintainer, app.build_id) {
                            form.inline method="post" action={ (BASE) "/install" } {
                                input type="hidden" name="app" value=(app.app_id);
                                input type="hidden" name="build" value=(build);
                                select name="device" aria-label="device" {
                                    @for device in view.devices.iter().filter(|device| device.online && device.platform == app.platform) {
                                        option value=(device.id) { (device.label) @if !device.held.is_empty() { " (held)" } }
                                    }
                                }
                                button { "install #" (build) }
                            }
                        }
                    }
                }
                h2 { "Devices" }
                @if view.devices.is_empty() { p.dim { "phone has listed no devices." } }
                @for device in &view.devices {
                    div.row {
                        strong { (device.label) " " span.dim { (device.platform) " " (device.kind) " on " (device.host) } }
                        span {
                            span class={ "badge " (if device.online { "ok" } else { "finished" }) } { (device.reach) }
                            @if !device.online {
                                " " span.dim { @match device.seen_at { Some(at) => { "last seen " (ago(at)) }, None => { "never seen running" } } }
                            }
                            @if !device.held.is_empty() { " · " span.badge.running { "held" } " " (device.held) }
                        }
                        @for install in &device.apps {
                            span {
                                (install.app_id) " " (install.version_name)
                                @if let Some(code) = &install.version_code { " (" (code) ")" }
                                @if let Some(build) = install.build_id { " · build #" (build) }
                                " · " span.dim {
                                    @if install.fresh { (install.source) } @else { "last known " (ago(install.seen_at)) " (" (utc(install.seen_at)) ")" }
                                }
                            }
                        }
                    }
                }
                h2 { "Installs" }
                @if view.attempts.is_empty() { p.dim { "No installs yet." } }
                @for attempt in &view.attempts {
                    div.row {
                        strong { span.dim { "#" (attempt.id) } " " (attempt.app_id) " build #" (attempt.build_id) " to " (label(&attempt.device_id)) }
                        span {
                            span class={ "badge " (match attempt.status.as_str() { "installed" => "ok", "skipped" => "warning", status => status }) } { (attempt.status) }
                            " " (attempt.requester) " · " (ago(attempt.finished_at.unwrap_or(attempt.started_at)))
                        }
                        @if !attempt.message.is_empty() { pre { (attempt.message) } }
                    }
                }
            }
        },
    ))
}

async fn as_json(
    State(devices): State<Devices>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Json<Value>, Failure> {
    Ok(Json(devices.devices_json(&ctx).await?))
}

async fn refresh(
    State(devices): State<Devices>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    devices.wake();
    Ok(Redirect::to(&ctx.href(&format!("/{BASE}"))))
}

#[derive(Deserialize)]
struct InstallForm {
    device: String,
    app: String,
    build: i64,
}

async fn install(
    State(devices): State<Devices>,
    Extension(ctx): Extension<Ctx>,
    Form(form): Form<InstallForm>,
) -> Result<Redirect, Failure> {
    devices
        .install(&ctx, form.device, form.app, form.build)
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/{BASE}"))))
}
