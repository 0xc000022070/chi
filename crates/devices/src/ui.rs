use axum::{
    Extension, Form, Json, Router,
    extract::State,
    response::{Html, Redirect},
    routing::{get, post},
};
use maud::{Markup, html};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use shell::{Ctx, Failure, Role, ago, app_icon, empty, now, org_page, utc, when};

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

fn app_row(app: &App, devices: &[Device], maintainer: bool) -> Markup {
    html! {
        div.item {
            span.title {
                strong { (app.app_id) }
                small {
                    (app.platform) " · " (app.env) " · "
                    @match (&app.build_id, &app.version) {
                        (Some(build), Some(version)) => { "newest build #" (build) " " (version) }
                        _ => { "no good build yet" }
                    }
                    @if !app.behind.is_empty() { " · behind on " (app.behind.join(", ")) }
                }
            }
            @if !app.behind.is_empty() { span.badge.warning { "Behind" } }
            @if let (true, Some(build)) = (maintainer, app.build_id) {
                details.display {
                    summary { "Install" }
                    form method="post" action={ (BASE) "/install" } {
                        input type="hidden" name="app" value=(app.app_id);
                        input type="hidden" name="build" value=(build);
                        label {
                            "Device"
                            select name="device" required {
                                @for device in devices.iter().filter(|device| device.online && device.platform == app.platform) {
                                    option value=(device.id) { (device.label) @if !device.held.is_empty() { " (held)" } }
                                }
                            }
                        }
                        button.primary { "Install build #" (build) }
                    }
                }
            }
        }
    }
}

fn device_row(device: &Device) -> Markup {
    html! {
        div.item {
            span class={ "dot " @if device.online { "ok" } } {}
            span.title {
                strong { (device.label) }
                small { (device.platform) " " (device.kind) " on " (device.host) @if !device.held.is_empty() { " · held by " (device.held) } }
                @for install in &device.apps {
                    small {
                        (install.app_id) " " (install.version_name)
                        @if let Some(code) = &install.version_code { " (" (code) ")" }
                        @if let Some(build) = install.build_id { " · build #" (build) }
                        " · "
                        @if install.fresh { (install.source) } @else { span title=(utc(install.seen_at)) { "last known " (ago(install.seen_at)) } }
                    }
                }
            }
            span.dim {
                (device.reach)
                @if !device.online { " · " @match device.seen_at { Some(at) => { "seen " (ago(at)) }, None => { "never seen" } } }
            }
        }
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
        "Devices",
        html! {
            header.head {
                h1 { "Devices" }
                @if maintainer { form method="post" action={ (BASE) "/refresh" } { button.ghost { "Refresh" } } }
                details.display {
                    summary aria-label="options" { (app_icon("more")) }
                    div.pop { a.button href={ (BASE) "/json" } { "View as JSON" } }
                }
            }
            div.panels data-live="devices" {
                @if !view.poll_error.is_empty() { p.error { (view.poll_error) } }
                section {
                    header { div {
                        h2 { "Devices" }
                        p.dim {
                            @match view.polled_at { Some(at) => { "Checked " (ago(at)) }, None => { "Not checked yet" } }
                            ", every " (view.poll_seconds / 60) " minutes."
                        }
                    } }
                    @if view.devices.is_empty() { (empty("devices", "No devices yet", "Phones, emulators and simulators the phone CLI can reach show up here.")) } @else {
                        div.box { @for device in &view.devices { (device_row(device)) } }
                    }
                }
                section {
                    header { div { h2 { "Apps" } p.dim { "Development and staging apps your pipelines build." } } }
                    div.box {
                        @if view.apps.is_empty() { p.item.dim { "No pipeline declares a development or staging app." } }
                        @for app in &view.apps { (app_row(app, &view.devices, maintainer)) }
                    }
                }
                section {
                    header { div { h2 { "Installs" } p.dim { "The last 20 builds sent to a device." } } }
                    div.box {
                        @if view.attempts.is_empty() { p.item.dim { "Nothing installed yet." } }
                        @for attempt in &view.attempts {
                            div.item {
                                span class={ "dot " (match attempt.status.as_str() { "installed" => "ok", "skipped" => "warning", status => status }) } {}
                                span.title {
                                    strong { (attempt.app_id) " build #" (attempt.build_id) " to " (label(&attempt.device_id)) }
                                    small { (attempt.status) " · " (attempt.requester) }
                                    @if !attempt.message.is_empty() { pre { (attempt.message) } }
                                }
                                span.dim { (when(attempt.finished_at.unwrap_or(attempt.started_at))) }
                            }
                        }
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
