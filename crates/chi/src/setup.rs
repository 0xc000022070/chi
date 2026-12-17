use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use axum::{
    Extension, Json,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{Html, Redirect},
};
use maud::html;
use serde_json::{Value, json};
use shell::{Check, Ctx, Failure, Role, ago, app_icon, now, org_page};

use crate::Apps;

const MIN_FREE_KB: u64 = 2 * 1024 * 1024;

#[derive(Clone)]
struct Report {
    at: i64,
    checks: Vec<Check>,
}

#[derive(Clone)]
pub struct Setup {
    data: Arc<PathBuf>,
    reports: Arc<Mutex<HashMap<i64, Report>>>,
    running: Arc<Mutex<HashSet<i64>>>,
}

impl Setup {
    pub fn new(data: PathBuf) -> Self {
        Self {
            data: Arc::new(data),
            reports: Arc::default(),
            running: Arc::default(),
        }
    }

    fn state(&self, org_id: i64) -> (Option<Report>, bool) {
        let report = self
            .reports
            .lock()
            .expect("never held across a panic")
            .get(&org_id)
            .cloned();
        let running = self
            .running
            .lock()
            .expect("never held across a panic")
            .contains(&org_id);
        (report, running)
    }
}

fn free_kb(df: &str) -> Option<u64> {
    df.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()
}

async fn disk(data: &Path) -> Check {
    let output = tokio::process::Command::new("df")
        .arg("-Pk")
        .arg(data)
        .output()
        .await;
    let outcome = match output
        .ok()
        .and_then(|out| free_kb(&String::from_utf8_lossy(&out.stdout)))
    {
        Some(kb) if kb >= MIN_FREE_KB => {
            Ok(format!("{} GiB free under {}", kb >> 20, data.display()))
        }
        Some(kb) => Err((
            format!("{} MiB free under {}", kb >> 10, data.display()),
            "free at least 2 GiB there".to_owned(),
        )),
        None => Err((
            "df gave no answer".to_owned(),
            "put coreutils on the PATH of the chi service".to_owned(),
        )),
    };
    Check::new("chi", "disk", outcome)
}

fn host_checks(apps: &Apps) -> Vec<Check> {
    let webhook = if apps.tracker.has_github_secret() {
        Ok("set".to_owned())
    } else {
        Err((
            "not set".to_owned(),
            "set services.chi.githubSecretFile or CHI_GITHUB_SECRET".to_owned(),
        ))
    };
    let hooks: Vec<String> = apps
        .shell
        .hooks()
        .iter()
        .filter_map(|hook| Some(hook.file_name()?.to_string_lossy().into_owned()))
        .collect();
    let hooks = match hooks.is_empty() {
        true => Check::info(
            "chi",
            "hooks",
            "none".to_owned(),
            "set services.chi.hooks to hand every event to a program",
        ),
        false => Check::new("chi", "hooks", Ok(hooks.join(", "))),
    };
    let data = apps.setup.data.display();
    vec![
        Check::new("chi", "webhook secret", webhook),
        hooks,
        Check::info(
            "chi",
            "artifact retention",
            format!(
                "files of the newest {} builds per repo and tag",
                builds::KEPT_BUILDS_WITH_FILES
            ),
            "",
        ),
        Check::info(
            "chi",
            "backup",
            "chi backs up nothing itself".to_owned(),
            &format!("back up {data} from the host"),
        ),
    ]
}

fn start(apps: &Apps, org_id: i64) {
    if !apps
        .setup
        .running
        .lock()
        .expect("never held across a panic")
        .insert(org_id)
    {
        return;
    }
    let apps = apps.clone();
    tokio::spawn(async move {
        let (disk, agents, phone, runs) = tokio::join!(
            disk(&apps.setup.data),
            apps.agents.account_checks(),
            apps.devices.phone_check(),
            apps.runs.setup_checks(org_id)
        );
        let checks = [host_checks(&apps), vec![disk], agents, vec![phone], runs].concat();
        let report = Report { at: now(), checks };
        apps.setup
            .reports
            .lock()
            .expect("never held across a panic")
            .insert(org_id, report);
        apps.setup
            .running
            .lock()
            .expect("never held across a panic")
            .remove(&org_id);
        apps.shell.publish(org_id, "setup");
    });
}

fn current(apps: &Apps, ctx: &Ctx) -> Result<(Option<Report>, bool), Failure> {
    ctx.require(Role::Owner)?;
    let (report, running) = apps.setup.state(ctx.org_id);
    if report.is_none() && !running {
        start(apps, ctx.org_id);
    }
    Ok((report.clone(), running || report.is_none()))
}

fn grouped(checks: &[Check]) -> Vec<(&str, Vec<&Check>)> {
    let mut groups: Vec<(&str, Vec<&Check>)> = Vec::new();
    for check in checks {
        match groups.iter_mut().find(|(group, _)| *group == check.group) {
            Some((_, members)) => members.push(check),
            None => groups.push((&check.group, vec![check])),
        }
    }
    groups
}

pub async fn page(
    State(apps): State<Apps>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Html<String>, Failure> {
    let (report, running) = current(&apps, &ctx)?;
    Ok(org_page(
        &ctx,
        "Setup",
        html! {
            header.head {
                h1 { "Setup" }
                form method="post" action="setup/run" { button.ghost disabled[running] { (if running { "Checking…" } else { "Run again" }) } }
                details.display {
                    summary aria-label="options" { (app_icon("more")) }
                    div.pop { a.button href="setup/json" { "View as JSON" } }
                }
            }
            div.panels data-live="setup" {
                @match &report {
                    None => p.dim { "Checking this machine. Results show up here on their own." },
                    Some(report) => {
                        @let failed = report.checks.iter().filter(|check| check.status == "fail").count();
                        p.dim {
                            (match failed { 0 => "Everything works".to_owned(), 1 => "1 check needs attention".to_owned(), n => format!("{n} checks need attention") })
                            " · checked " (ago(report.at))
                        }
                        @for (group, checks) in grouped(&report.checks) {
                            section {
                                h2 { (group) }
                                div.box {
                                    @for check in checks {
                                        div.item {
                                            span class={ "dot " (match check.status { "pass" => "ok", "fail" => "failed", _ => "" }) } title=(check.status) {}
                                            span.title {
                                                strong { (check.name) }
                                                small { (check.reason) }
                                                @if !check.fix.is_empty() { small { "Fix: " (check.fix) } }
                                            }
                                            @if check.status == "fail" { span.badge.failed { "Failed" } }
                                        }
                                    }
                                }
                            }
                        }
                    },
                }
            }
        },
    ))
}

pub async fn as_json(
    State(apps): State<Apps>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Json<Value>, Failure> {
    let (report, running) = current(&apps, &ctx)?;
    Ok(Json(json!({
        "at": report.as_ref().map(|report| report.at),
        "running": running,
        "checks": report.map(|report| report.checks).unwrap_or_default(),
    })))
}

pub async fn run(
    State(apps): State<Apps>,
    Extension(ctx): Extension<Ctx>,
    headers: HeaderMap,
) -> Result<Redirect, Failure> {
    if !agents::same_origin(&headers) {
        return Err(Failure::new(
            StatusCode::FORBIDDEN,
            "cross-origin request refused",
        ));
    }
    ctx.require(Role::Owner)?;
    start(&apps, ctx.org_id);
    Ok(Redirect::to(&ctx.href("/setup")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn df_gives_the_free_kilobytes_and_checks_keep_their_group_order() {
        let df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda2 100 40 3145728 40% /var/lib\n";
        assert_eq!(free_kb(df), Some(3_145_728));
        assert_eq!(free_kb("df: /nope: No such file or directory\n"), None);
        let checks = [
            Check::new("chi", "a", Ok(String::new())),
            Check::new("builder nyx", "b", Ok(String::new())),
            Check::new("chi", "c", Ok(String::new())),
        ];
        let groups: Vec<(&str, usize)> = grouped(&checks)
            .iter()
            .map(|(group, members)| (*group, members.len()))
            .collect();
        assert_eq!(groups, [("chi", 2), ("builder nyx", 1)]);
    }
}
