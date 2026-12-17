use std::{ffi::OsStr, path::Path, process::Stdio, time::Duration};

use serde::Deserialize;

pub const LIST_TIMEOUT: u64 = 120;
pub const INFO_TIMEOUT: u64 = 60;
pub const INSTALL_TIMEOUT: u64 = 900;

#[derive(Clone, Debug, Deserialize)]
pub struct Listed {
    pub id: String,
    pub label: String,
    pub os: String,
    pub kind: String,
    pub reach: String,
    pub host: Option<String>,
    pub hold: Option<Hold>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Hold {
    pub agent: String,
    pub host: String,
    #[serde(default)]
    pub why: Option<String>,
}

impl Listed {
    pub fn running(&self) -> bool {
        self.reach.starts_with("attached") || self.reach == "online"
    }

    pub fn host(&self) -> &str {
        self.host.as_deref().unwrap_or("local")
    }

    pub fn held(&self) -> String {
        self.hold.as_ref().map_or_else(String::new, |hold| {
            let why = hold
                .why
                .as_ref()
                .map(|why| format!(" for \"{why}\""))
                .unwrap_or_default();
            format!("{} on {}{why}", hold.agent, hold.host)
        })
    }
}

#[derive(Debug, PartialEq)]
pub struct Version {
    pub name: String,
    pub code: String,
}

#[derive(Deserialize)]
struct Read {
    installed: bool,
    version: Option<String>,
    build: Option<String>,
}

pub fn parse_read(json: &str) -> Result<Option<Version>, String> {
    let read: Read = serde_json::from_str(json).map_err(|e| format!("phone app version: {e}"))?;
    Ok(read.installed.then(|| Version {
        name: read.version.unwrap_or_default(),
        code: read.build.unwrap_or_default(),
    }))
}

pub fn parse_list(json: &str) -> Result<Vec<Listed>, String> {
    serde_json::from_str(json).map_err(|e| format!("phone device list --json: {e}"))
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

pub fn parse_version(dump: &str, app: &str) -> Option<Version> {
    let header = format!("Package [{app}]");
    let mut lines = dump
        .lines()
        .skip_while(|line| !line.trim_start().starts_with(&header));
    let depth = indent(lines.next()?);
    let (mut name, mut code) = (None, None);
    for line in lines.take_while(|line| line.trim().is_empty() || indent(line) > depth) {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("versionCode=") {
            code = rest.split_whitespace().next().map(str::to_owned);
        } else if let Some(rest) = line.strip_prefix("versionName=") {
            name = Some(rest.to_owned());
        }
    }
    Some(Version {
        name: name.unwrap_or_default(),
        code: code?,
    })
}

pub struct Ran {
    pub ok: bool,
    pub stdout: String,
    pub said: String,
}

pub async fn run(phone: &Path, args: &[&OsStr], secs: u64) -> Result<Ran, String> {
    let child = tokio::process::Command::new(phone)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(secs), child)
        .await
        .map_err(|_| format!("phone timed out after {secs}s"))?
        .map_err(|e| format!("{}: {e}", phone.display()))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let said = stderr.trim().lines().rev().take(20).collect::<Vec<_>>();
    let said = said.into_iter().rev().collect::<Vec<_>>().join("\n");
    let ok = out.status.success();
    Ok(Ran {
        said: if said.is_empty() && !ok {
            out.status.to_string()
        } else {
            said
        },
        ok,
        stdout,
    })
}

pub async fn list(phone: &Path) -> Result<Vec<Listed>, String> {
    let ran = run(
        phone,
        &["device", "list", "--json"].map(OsStr::new),
        LIST_TIMEOUT,
    )
    .await?;
    if !ran.ok {
        return Err(format!("phone device list failed: {}", ran.said));
    }
    parse_list(&ran.stdout)
}

pub async fn version(phone: &Path, device: &str, app: &str) -> Result<Option<Version>, String> {
    let ran = run(
        phone,
        &["app", "version", "-t", device, app].map(OsStr::new),
        INFO_TIMEOUT,
    )
    .await?;
    if ran.ok {
        return parse_read(&ran.stdout);
    }
    if !ran.said.contains("unrecognized subcommand") {
        return Err(ran.said);
    }
    let ran = run(
        phone,
        &["app", "info", "-t", device, app].map(OsStr::new),
        INFO_TIMEOUT,
    )
    .await?;
    if !ran.ok {
        return Err(ran.said);
    }
    Ok(parse_version(&ran.stdout, app))
}

pub async fn install(phone: &Path, device: &str, artifact: &Path) -> Result<String, String> {
    let ran = run(
        phone,
        &[
            OsStr::new("app"),
            OsStr::new("install"),
            OsStr::new("-t"),
            OsStr::new(device),
            artifact.as_os_str(),
        ],
        INSTALL_TIMEOUT,
    )
    .await?;
    match ran.ok {
        true => Ok(ran.said),
        false => Err(ran.said),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_captured_device_list_parses() {
        let listed = parse_list(include_str!("../testdata/device-list.json")).unwrap();
        let by = |label: &str| listed.iter().find(|d| d.label == label).unwrap();
        let (faraday, pavlov, emu, sim) = (
            by("faraday"),
            by("pavlov"),
            by("pixel_7-api36"),
            by("cue309-iphone17pro"),
        );
        assert!(faraday.running() && pavlov.running());
        assert_eq!(
            (pavlov.host(), pavlov.os.as_str(), pavlov.kind.as_str()),
            ("chimera", "android", "phys")
        );
        assert!(!emu.running() && !by("qa-1").running() && !by("watson").running());
        assert_eq!(
            (sim.os.as_str(), sim.kind.as_str(), sim.host()),
            ("ios", "sim", "rose")
        );
        assert!(listed.iter().all(|d| d.held().is_empty()));
    }

    #[test]
    fn a_lease_names_its_holder() {
        let json = r#"[{"id":"a","label":"a","os":"android","kind":"emu","reach":"attached/emu","host":null,
            "hold":{"agent":"claude-1","label":"a","host":"nyx","since":1,"last_seen":2,"ttl":600,"why":"qa"}}]"#;
        let listed = parse_list(json).unwrap();
        assert_eq!(listed[0].held(), "claude-1 on nyx for \"qa\"");
        assert_eq!(listed[0].host(), "local");
    }

    #[test]
    fn the_version_comes_from_the_package_record_only() {
        let dump = include_str!("../testdata/dumpsys-staging.txt");
        assert_eq!(
            parse_version(dump, "app.cuentacero.staging"),
            Some(Version {
                name: "2026.6.21".to_owned(),
                code: "230".to_owned()
            })
        );
        assert_eq!(parse_version(dump, "app.cuentacero"), None);
        let absent = include_str!("../testdata/dumpsys-absent.txt");
        assert_eq!(parse_version(absent, "app.cuentacero.staging"), None);
        assert_eq!(parse_version(absent, "com.example.absent.app"), None);
    }

    #[test]
    fn an_app_version_read_maps_to_a_version_or_nothing() {
        let read = r#"{"app":"app.cuentacero.staging","device":"cue309-iphone17pro","installed":true,"version":"2026.6.21","build":"230"}"#;
        assert_eq!(
            parse_read(read).unwrap(),
            Some(Version {
                name: "2026.6.21".to_owned(),
                code: "230".to_owned()
            })
        );
        let absent = r#"{"app":"a","device":"d","installed":false,"version":null,"build":null}"#;
        assert_eq!(parse_read(absent).unwrap(), None);
    }
}
