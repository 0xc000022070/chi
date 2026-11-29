use std::{ffi::OsString, path::PathBuf, process::Stdio, time::Duration};

use serde::Deserialize;

pub(crate) const PROBE: &str = r#"if [ "$(uname -s)" = Darwin ]; then
  cores=$(/usr/sbin/sysctl -n hw.ncpu)
  load=$(/usr/sbin/sysctl -n vm.loadavg | awk '{print $2}')
  free_mb=$(vm_stat | awk '/page size of/ {size=$8} /Pages (free|inactive|speculative)/ {gsub("\\.", "", $NF); pages+=$NF} END {print int(pages*size/1048576)}')
else
  cores=$(getconf _NPROCESSORS_ONLN)
  load=$(cut -d' ' -f1 /proc/loadavg)
  free_mb=$(awk '/MemAvailable/ {print int($2/1024)}' /proc/meminfo)
fi
game=0
if pgrep -f '[S]teamLaunch' >/dev/null 2>&1; then game=1; fi
if command -v gamemoded >/dev/null 2>&1 && gamemoded -s 2>/dev/null | grep -q 'is active'; then game=1; fi
echo "chi-probe load=$load cores=$cores free_mb=$free_mb game=$game""#;

#[derive(Clone, Deserialize)]
pub struct Builder {
    pub name: String,
    pub ssh: String,
    pub system: String,
    pub nix: String,
    #[serde(default)]
    pub probe: String,
}

pub(crate) fn from_env() -> Result<Vec<Builder>, String> {
    let Ok(text) = std::env::var("CHI_BUILDERS") else {
        return Ok(Vec::new());
    };
    let builders: Vec<Builder> =
        serde_json::from_str(&text).map_err(|e| format!("CHI_BUILDERS: {e}"))?;
    for builder in &builders {
        if builder.name == crate::LOCAL {
            return Err(format!(
                "CHI_BUILDERS: {} is chi's own host and never builds; remove it",
                crate::LOCAL
            ));
        }
        let system = builder
            .system
            .split_once('-')
            .is_some_and(|(arch, os)| crate::plain(arch) && crate::plain(os) && !os.contains('-'));
        if !crate::plain(&builder.name)
            || builder.ssh.is_empty()
            || builder.ssh.starts_with('-')
            || builder.ssh.contains(char::is_whitespace)
            || !system
            || !builder.nix.starts_with('/')
        {
            return Err(format!(
                "CHI_BUILDERS: builder {:?} needs a plain name, an ssh destination, a system like x86_64-linux and an absolute nix path",
                builder.name
            ));
        }
    }
    Ok(builders)
}

pub(crate) struct Ssh {
    program: PathBuf,
    args: Vec<OsString>,
    home: PathBuf,
}

impl Ssh {
    pub(crate) fn from_env(home: PathBuf) -> Self {
        let mut args: Vec<OsString> = [
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=8",
            "-o",
            "ServerAliveInterval=30",
        ]
        .map(OsString::from)
        .into();
        let key = std::env::var_os("CREDENTIALS_DIRECTORY")
            .map(|dir| PathBuf::from(dir).join("ssh-key"))
            .filter(|key| key.is_file());
        if let Some(key) = key {
            args.extend([
                "-i".into(),
                key.into(),
                "-o".into(),
                "IdentitiesOnly=yes".into(),
            ]);
        }
        if let Some(known) = std::env::var_os("CHI_KNOWN_HOSTS") {
            let mut option = OsString::from("UserKnownHostsFile=");
            option.push(known);
            args.extend([
                "-o".into(),
                option,
                "-o".into(),
                "StrictHostKeyChecking=yes".into(),
            ]);
        }
        Self {
            program: std::env::var_os("CHI_SSH").map_or_else(|| "ssh".into(), PathBuf::from),
            args,
            home,
        }
    }

    #[cfg(test)]
    pub(crate) fn fake(program: PathBuf) -> Self {
        Self {
            program,
            args: Vec::new(),
            home: PathBuf::new(),
        }
    }

    pub(crate) fn command(&self, host: &str, script: &str) -> tokio::process::Command {
        let mut command = if host.is_empty() {
            let mut local = tokio::process::Command::new("/bin/sh");
            local.arg("-c").arg(script).env("HOME", &self.home);
            local
        } else {
            let mut remote = tokio::process::Command::new(&self.program);
            remote
                .args(&self.args)
                .arg(host)
                .arg("--")
                .arg(format!("/bin/sh -c {}", quote(script)));
            remote
        };
        command.kill_on_drop(true).process_group(0);
        command
    }
}

pub(crate) fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[derive(Debug, PartialEq)]
pub(crate) struct Probe {
    load: f64,
    cores: f64,
    free_mb: f64,
    game: bool,
}

pub(crate) fn parse(text: &str) -> Option<Probe> {
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("chi-probe "))?;
    let field = |key: &str| {
        line.split_whitespace()
            .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
            .and_then(|value| value.parse::<f64>().ok())
    };
    Some(Probe {
        load: field("load")?,
        cores: field("cores")?.max(1.0),
        free_mb: field("free_mb")?,
        game: field("game")? != 0.0,
    })
}

impl std::fmt::Display for Probe {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "load {} on {} cores, {} MB free{}",
            self.load,
            self.cores,
            self.free_mb,
            if self.game { ", a game is running" } else { "" }
        )
    }
}

pub(crate) async fn probe(ssh: &Ssh, builder: &Builder) -> Option<Probe> {
    let script = if builder.probe.is_empty() {
        PROBE
    } else {
        &builder.probe
    };
    let mut command = ssh.command(&builder.ssh, script);
    command.stdin(Stdio::null()).stderr(Stdio::null());
    let output = tokio::time::timeout(Duration::from_secs(30), command.output())
        .await
        .ok()?
        .ok()?;
    parse(&String::from_utf8_lossy(&output.stdout))
}

pub(crate) fn score(primary: bool, probe: &Probe) -> u8 {
    let ratio = probe.load / probe.cores;
    let idle = !probe.game && ratio < 0.5 && probe.free_mb >= 4096.0;
    let busy = probe.game || ratio >= 1.0 || probe.free_mb < 2048.0;
    match (primary, idle, busy, probe.game) {
        (true, true, _, _) => 0,
        (false, _, false, _) => 1,
        (true, _, _, _) => 2,
        (false, _, _, _) => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_are_read_from_their_marker_line() {
        assert_eq!(
            parse("motd\nchi-probe load=1.5 cores=8 free_mb=9000 game=1\n"),
            Some(Probe {
                load: 1.5,
                cores: 8.0,
                free_mb: 9000.0,
                game: true
            })
        );
        assert_eq!(parse("chi-probe load= cores=8 free_mb=1 game=0"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn the_first_builder_wins_while_idle_and_before_a_busy_other_one() {
        let probe = |load: f64, free_mb: f64, game: bool| Probe {
            load,
            cores: 8.0,
            free_mb,
            game,
        };
        let (idle, loaded, gaming) = (
            probe(1.0, 8000.0, false),
            probe(12.0, 8000.0, false),
            probe(1.0, 8000.0, true),
        );
        assert_eq!(score(true, &idle), 0);
        assert_eq!(score(false, &idle), 1);
        assert_eq!(score(true, &loaded), 2);
        assert_eq!(score(false, &loaded), 3);
        assert_eq!(score(false, &probe(1.0, 1000.0, false)), 3);
        assert_eq!(score(true, &gaming), 2);
    }

    #[test]
    fn quoting_survives_single_quotes() {
        let out = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("printf %s {}", quote("it's $HOME")))
            .output()
            .unwrap();
        assert_eq!(out.stdout, b"it's $HOME");
    }
}
