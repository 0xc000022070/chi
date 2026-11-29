use std::{collections::HashSet, path::Path, process::Stdio, time::Duration};

use serde_json::{Value, json};
use shell::{Check, Failure, Repo};
use tokio::io::AsyncWriteExt;

use crate::{
    Runs,
    builders::{self, Builder, Probe, Ssh, quote},
    plain, source,
};

const SSH_TIMEOUT: Duration = Duration::from_secs(60);
const UP: &str = "chi-setup-up";
const NIX: &str = "chi-setup-nix ";
const OPENSSL: &str = r#"{ openssl pkcs12 -in "$1" -passin "file:$2" -nokeys -clcerts || openssl pkcs12 -legacy -in "$1" -passin "file:$2" -nokeys -clcerts; } 2>/dev/null | openssl x509 -noout -fingerprint -sha256"#;

type Reply = Result<(String, bool), String>;

fn script(builder: &Builder) -> String {
    let probe = if builder.probe.is_empty() {
        builders::PROBE
    } else {
        &builder.probe
    };
    let nix = quote(&builder.nix);
    format!(
        "echo {UP} >&2
if [ -x {nix} ]; then echo \"{NIX}$({nix} --version)\" >&2; else echo chi-setup-no-nix >&2; fi
dir=\"$HOME/.cache/chi/setup-$$\"
mkdir -p \"$dir\" && tar -xf - -C \"$dir\" && tar -cf - -C \"$dir\" .
rm -rf \"$dir\"
(
{probe}
) >&2"
    )
}

async fn round_trip(ssh: &Ssh, builder: &Builder, stage: &Path) -> Reply {
    let nonce = shell::secret();
    let dir = stage.join(format!("setup-{}-{nonce}", builder.name));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("chi-setup"), &nonce).map_err(|e| e.to_string())?;
    let tar = tokio::process::Command::new("tar")
        .args(["-cf", "-", "-C"])
        .arg(&dir)
        .arg("chi-setup")
        .output()
        .await
        .map_err(|e| format!("tar: {e}"))?;
    let _ = std::fs::remove_dir_all(&dir);
    let mut child = ssh
        .command(&builder.ssh, &script(builder))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("ssh: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("ssh has no stdin")?;
    let output = tokio::time::timeout(SSH_TIMEOUT, async move {
        let _ = stdin.write_all(&tar.stdout).await;
        drop(stdin);
        child.wait_with_output().await
    })
    .await
    .map_err(|_| format!("no answer in {}s", SSH_TIMEOUT.as_secs()))?
    .map_err(|e| format!("ssh: {e}"))?;
    let back = String::from_utf8_lossy(&output.stdout).contains(&nonce);
    Ok((String::from_utf8_lossy(&output.stderr).into_owned(), back))
}

fn unreachable(group: &str, builder: &Builder, stderr: &str) -> Check {
    if stderr.contains("Host key verification failed")
        || stderr.contains("HOST IDENTIFICATION HAS CHANGED")
    {
        return Check::new(
            group,
            "host key",
            Err((
                "not accepted".to_owned(),
                format!(
                    "add the ssh-keyscan line of {} to services.chi.knownHosts",
                    builder.ssh
                ),
            )),
        );
    }
    let fix = if stderr.contains("Permission denied") {
        "authorize the public half of services.chi.sshKeyFile for the builder's user".to_owned()
    } else {
        format!("check that {} answers ssh from the chi host", builder.ssh)
    };
    let said = stderr.lines().rev().find(|line| !line.trim().is_empty());
    Check::new(
        group,
        "ssh",
        Err((said.unwrap_or("no answer").trim().to_owned(), fix)),
    )
}

fn reply_checks(builder: &Builder, reply: &Reply) -> Vec<Check> {
    let group = format!("builder {}", builder.name);
    let (stderr, back) = match reply {
        Ok((stderr, back)) if stderr.contains(UP) => (stderr, *back),
        Ok((stderr, _)) => return vec![unreachable(&group, builder, stderr)],
        Err(error) => return vec![unreachable(&group, builder, error)],
    };
    let nix = stderr
        .lines()
        .find_map(|line| line.strip_prefix(NIX))
        .map(str::to_owned)
        .ok_or_else(|| {
            (
                format!("{} is not executable", builder.nix),
                format!(
                    "set nix of {} in services.chi.builders to the absolute nix path on it",
                    builder.name
                ),
            )
        });
    let tar = if back {
        Ok("a tar went into $HOME/.cache/chi and came back".to_owned())
    } else {
        Err((
            "the tar did not come back".to_owned(),
            "put tar on the builder's PATH and make $HOME/.cache writable for its user".to_owned(),
        ))
    };
    let probe = builders::parse(stderr)
        .map(|probe| probe.to_string())
        .ok_or_else(|| {
            (
                "printed no chi-probe line".to_owned(),
                format!("fix the probe of {} in services.chi.builders", builder.name),
            )
        });
    vec![
        Check::new(&group, "ssh", Ok(format!("reached {}", builder.ssh))),
        Check::new(&group, "host key", Ok("accepted".to_owned())),
        Check::new(&group, "nix", nix),
        Check::new(&group, "tar", tar),
        Check::new(&group, "probe", probe),
    ]
}

fn choice(
    builders: &[Builder],
    probes: &[Option<Probe>],
    busy: &HashSet<String>,
    index: usize,
) -> Check {
    let builder = &builders[index];
    let best = builders
        .iter()
        .zip(probes)
        .enumerate()
        .filter(|(_, (other, _))| other.system == builder.system && !busy.contains(&other.name))
        .filter_map(|(i, (_, probe))| Some((builders::score(i == 0, probe.as_ref()?), i)))
        .min()
        .map(|(_, i)| i);
    let reason = match best {
        _ if busy.contains(&builder.name) => "busy with a run".to_owned(),
        Some(best) if best == index => format!("would take the next {} run", builder.system),
        Some(best) => format!(
            "{} would take the next {} run",
            builders[best].name, builder.system
        ),
        None => format!("no {} builder answered the probe", builder.system),
    };
    Check::info(&format!("builder {}", builder.name), "choice", reason, "")
}

fn denied(error: ureq::Error, fix: String) -> (String, String) {
    match error {
        ureq::Error::Status(code, _) => (format!("GitHub answered {code}"), fix),
        other => (other.to_string(), String::new()),
    }
}

fn github_access(slug: &str, token: &str) -> [Check; 2] {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .user_agent("chi")
        .build();
    let (auth, base) = (
        format!("Bearer {token}"),
        format!("https://api.github.com/repos/{slug}"),
    );
    let read = agent
        .get(&base)
        .set("Authorization", &auth)
        .call()
        .map(|_| "the token reads it".to_owned())
        .map_err(|e| denied(e, format!("give the token read access to {slug}")));
    let open = match agent
        .post(&format!("{base}/pulls"))
        .set("Authorization", &auth)
        .send_json(json!({}))
    {
        Ok(_) | Err(ureq::Error::Status(422, _)) => {
            Ok("the token may open pull requests".to_owned())
        }
        Err(error) => Err(denied(
            error,
            format!("give the token pull requests: write on {slug}"),
        )),
    };
    [
        Check::new("github", &format!("{slug} read"), read),
        Check::new("github", &format!("{slug} pull request"), open),
    ]
}

async fn fingerprint(store: &Path, password: &Path) -> Result<String, String> {
    let output = tokio::process::Command::new("/bin/sh")
        .args(["-c", OPENSSL, "sh"])
        .arg(store)
        .arg(password)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(30), output)
        .await
        .map_err(|_| "openssl timed out".to_owned())?
        .map_err(|e| format!("openssl: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let sha = text
        .trim()
        .split_once("Fingerprint=")
        .map(|(_, sha)| sha.to_owned());
    sha.map(|sha| format!("certificate SHA-256 {sha}"))
        .ok_or_else(|| "openssl cannot open it as PKCS12 with its password".to_owned())
}

fn missing(group: &str, name: &str, error: &str) -> Check {
    let (reason, fix) = error.split_once(": ").unwrap_or((error, ""));
    Check::new(group, name, Err((reason.to_owned(), fix.to_owned())))
}

async fn pipeline_secrets(
    dir: Option<&Path>,
    repo: &Repo,
    org: &str,
    pipeline: &str,
    spec: &Value,
) -> Vec<Check> {
    let env = spec["env"].as_str().unwrap_or("");
    let group = format!("secrets {} {pipeline} ({env})", repo.name);
    let names: Vec<&str> = spec["secrets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| plain(name))
        .collect();
    let mut checks = Vec::new();
    for name in &names {
        let found = match builds::secret(dir, repo, org, env, name) {
            Ok(path) => path,
            Err(error) => {
                checks.push(missing(&group, name, &error));
                continue;
            }
        };
        let file = found.file_name().unwrap_or_default().to_string_lossy();
        checks.push(Check::new(&group, name, Ok(format!("found as {file}"))));
        let password = format!("{name}-password");
        if names.contains(&password.as_str())
            && let Ok(password) = builds::secret(dir, repo, org, env, &password)
        {
            let opens = fingerprint(&found, &password)
                .await
                .map_err(|reason| (reason, format!("check that {name}-password opens {name}")));
            checks.push(Check::new(&group, &format!("{name} opens"), opens));
        }
    }
    checks
}

impl Runs {
    pub async fn setup_checks(&self, org_id: i64) -> Vec<Check> {
        let (builders, github, secrets) = tokio::join!(
            self.builder_checks(),
            self.github_checks(org_id),
            self.secret_checks(org_id)
        );
        [builders, github, secrets].concat()
    }

    async fn builder_checks(&self) -> Vec<Check> {
        let mut trips = tokio::task::JoinSet::new();
        for (index, builder) in self.builders.iter().cloned().enumerate() {
            let (ssh, stage) = (self.ssh.clone(), self.stage.clone());
            trips.spawn(async move { (index, round_trip(&ssh, &builder, &stage).await) });
        }
        let mut replies = trips.join_all().await;
        replies.sort_by_key(|(index, _)| *index);
        let probes: Vec<Option<Probe>> = replies
            .iter()
            .map(|(_, reply)| builders::parse(&reply.as_ref().ok()?.0))
            .collect();
        let busy = self.busy.lock().expect("never held across a panic").clone();
        let mut checks = Vec::new();
        for (index, reply) in &replies {
            checks.extend(reply_checks(&self.builders[*index], reply));
            checks.push(choice(&self.builders, &probes, &busy, *index));
        }
        if checks.is_empty() {
            checks.push(Check::info(
                "builders",
                "builders",
                "none configured".to_owned(),
                "add services.chi.builders",
            ));
        }
        checks
    }

    async fn github_checks(&self, org_id: i64) -> Vec<Check> {
        let token = std::env::var("NIX_CONFIG")
            .ok()
            .as_deref()
            .and_then(source::github_token);
        let Some(token) = token else {
            return vec![Check::new(
                "github",
                "token",
                Err((
                    "no GitHub token".to_owned(),
                    "add access-tokens = github.com=<token> to the NIX_CONFIG of the chi service"
                        .to_owned(),
                )),
            )];
        };
        let mut checks = vec![Check::new(
            "github",
            "token",
            Ok("found in NIX_CONFIG".to_owned()),
        )];
        let repos = match self.shell.repos(org_id).await {
            Ok(repos) => repos,
            Err(Failure(_, message)) => {
                return vec![Check::new("github", "repos", Err((message, String::new())))];
            }
        };
        for slug in repos.iter().filter_map(|repo| builds::slug(&repo.url)) {
            let token = token.clone();
            if let Ok(found) =
                tokio::task::spawn_blocking(move || github_access(&slug, &token)).await
            {
                checks.extend(found);
            }
        }
        checks
    }

    async fn secret_checks(&self, org_id: i64) -> Vec<Check> {
        let checks = match self.declared_secrets(org_id).await {
            Ok(checks) => checks,
            Err(Failure(_, message)) => vec![Check::new(
                "secrets",
                "pipelines",
                Err((message, String::new())),
            )],
        };
        if !checks.is_empty() {
            return checks;
        }
        vec![Check::info(
            "secrets",
            "pipelines",
            "no build has resolved a pipeline that declares secrets".to_owned(),
            "",
        )]
    }

    async fn declared_secrets(&self, org_id: i64) -> Result<Vec<Check>, Failure> {
        let latest = self
            .db
            .call(move |conn| {
                conn.prepare(
                    "SELECT repo_id, name, spec FROM runs WHERE id IN
                       (SELECT MAX(id) FROM runs WHERE org_id = ?1 AND kind = 'build' AND spec != '' GROUP BY repo_id, name)",
                )?
                .query_map([org_id], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await?;
        let repos = self.shell.repos(org_id).await?;
        let org = self
            .shell
            .org_address(org_id)
            .await?
            .map(|(org, _)| org)
            .unwrap_or_default();
        let dir = builds::secrets_dir();
        let mut checks = Vec::new();
        for (repo_id, pipeline, spec) in latest {
            let Some(repo) = repos.iter().find(|repo| repo.id == repo_id) else {
                continue;
            };
            let spec: Value = serde_json::from_str(&spec).unwrap_or_default();
            checks.extend(pipeline_secrets(dir.as_deref(), repo, &org, &pipeline, &spec).await);
        }
        Ok(checks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builder(name: &str, system: &str) -> Builder {
        Builder {
            name: name.to_owned(),
            ssh: format!("{name}.lan"),
            system: system.to_owned(),
            nix: "/bin/nix".to_owned(),
            probe: String::new(),
        }
    }

    #[test]
    fn a_reply_reads_as_checks() {
        let nyx = builder("nyx", "x86_64-linux");
        let good =
            format!("{UP}\n{NIX}nix (Nix) 2.31\nchi-probe load=1 cores=8 free_mb=9000 game=0\n");
        let checks = reply_checks(&nyx, &Ok((good, true)));
        let status: Vec<&str> = checks.iter().map(|check| check.status).collect();
        assert_eq!(status, ["pass"; 5]);
        assert_eq!(checks[2].reason, "nix (Nix) 2.31");
        let checks = reply_checks(&nyx, &Ok((format!("{UP}\nchi-setup-no-nix\n"), false)));
        assert_eq!(
            checks.iter().filter(|check| check.status == "fail").count(),
            3
        );
        let refused = reply_checks(
            &nyx,
            &Ok(("Host key verification failed.\n".to_owned(), false)),
        );
        assert_eq!(
            (refused[0].name.as_str(), refused[0].status),
            ("host key", "fail")
        );
        let denied = reply_checks(
            &nyx,
            &Ok(("x\nPermission denied (publickey).\n".to_owned(), false)),
        );
        assert_eq!(denied[0].reason, "Permission denied (publickey).");
        assert!(denied[0].fix.contains("sshKeyFile"));
    }

    #[test]
    fn the_choice_follows_the_dispatch_score() {
        let builders = [
            builder("nyx", "x86_64-linux"),
            builder("rose", "aarch64-darwin"),
            builder("box", "x86_64-linux"),
        ];
        let probe = |text: &str| builders::parse(text);
        let probes = [
            probe("chi-probe load=12 cores=8 free_mb=9000 game=0"),
            None,
            probe("chi-probe load=1 cores=8 free_mb=9000 game=0"),
        ];
        let none = HashSet::new();
        assert_eq!(
            choice(&builders, &probes, &none, 0).reason,
            "box would take the next x86_64-linux run"
        );
        assert_eq!(
            choice(&builders, &probes, &none, 2).reason,
            "would take the next x86_64-linux run"
        );
        assert_eq!(
            choice(&builders, &probes, &none, 1).reason,
            "no aarch64-darwin builder answered the probe"
        );
        let busy = HashSet::from(["box".to_owned()]);
        assert_eq!(
            choice(&builders, &probes, &busy, 0).reason,
            "would take the next x86_64-linux run"
        );
        assert_eq!(
            choice(&builders, &probes, &busy, 2).reason,
            "busy with a run"
        );
    }
}
