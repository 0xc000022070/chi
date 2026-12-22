use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

use crate::builders::{Builder, Ssh, quote};

const RUN_TIMEOUT: Duration = Duration::from_secs(3 * 3600);
const MAX_LOG: u64 = 4 * 1024 * 1024;

/// The run's staging dir usually sits in the host's `/tmp`, so it is mounted back in; the inner user
/// namespace restores the real uid.
const PRIVATE_TMP: &str = r#"mkdir -p "$root/tmp/${tmp##*/}"
  unshare -rm /bin/sh -ec 'mount --bind "$1" "$2/${1##*/}"; mount --rbind "$2" /tmp; u=$3 g=$4; shift 4; exec unshare -U --map-user="$u" --map-group="$g" -- "$@"' sh "$tmp" "$root/tmp" "$(id -u)" "$(id -g)" "#;

pub(crate) struct Job {
    pub id: i64,
    pub build: bool,
    pub name: String,
    pub slug: String,
    pub commit: String,
    pub commit_count: u64,
    pub branch: String,
    pub env: String,
    pub url: String,
    pub source: PathBuf,
    pub skip: Vec<String>,
}

fn script(job: &Job, builder: &Builder, nonce: &str) -> String {
    let (package, program) = if job.build {
        (format!("pipeline-{}", job.name), "build")
    } else {
        (format!("recipe-{}", job.name), "run")
    };
    let attr = format!("packages.{}.\"{package}\"", builder.system);
    let mut env: Vec<(&str, String)> = vec![
        ("CHI_URL", quote(&job.url)),
        ("CHI_TOKEN", "\"$(cat \"$tmp/chi/token\")\"".to_owned()),
        ("CHI_ENV", quote(&job.env)),
        ("CHI_REPO", quote(&job.slug)),
        ("CHI_COMMIT", quote(&job.commit)),
        ("CHI_COMMIT_COUNT", job.commit_count.to_string()),
        ("CHI_BRANCH", quote(&job.branch)),
        ("CHI_BUILD", job.id.to_string()),
        ("CHI_BUILDER", quote(&builder.name)),
        ("CHI_SYSTEM", quote(&builder.system)),
        ("TMPDIR", "\"$root/tmp\"".to_owned()),
    ];
    if job.build {
        env.push(("CHI_OUT", "\"$tmp/out\"".to_owned()));
        env.push(("CHI_SECRETS", "\"$tmp/chi/secrets\"".to_owned()));
    }
    let exports: String = env
        .iter()
        .map(|(key, value)| format!("  export {key}={value}\n"))
        .collect();
    let private_tmp = if builder.system.ends_with("-linux") {
        PRIVATE_TMP
    } else {
        ""
    };
    let send_back = if job.build {
        "[ \"$status\" = 0 ] && tar -cf - -C \"$tmp/out\" .\n"
    } else {
        ""
    };
    format!(
        r#"set -u
umask 077
tmp=$(mktemp -d) || exit 1
root="$HOME/.cache/chi/"{slug}
( trap 'kill "$s"; exit' TERM; sleep {timeout} & s=$!; wait "$s"; kill -TERM 0 ) </dev/null >/dev/null 2>&1 &
watchdog=$!
trap 'kill "$watchdog" 2>/dev/null; chmod -R u+w "$tmp"; rm -rf "$tmp"; rmdir "$root/tmp/${{tmp##*/}}" 2>/dev/null' EXIT
trap 'exit 129' HUP INT TERM PIPE
lock="$root.pid"
mkdir -p "$root"
if [ -f "$lock" ] && read -r old stale < "$lock" &&
  ps -A -ww -o pgid= -o args= | awk -v g="$old" -v n="chi-run-$stale " '$1 == g && index($0, n) {{ found = 1 }} END {{ exit !found }}'; then
  kill -TERM -"$old" 2>/dev/null
  i=0; while kill -0 -"$old" 2>/dev/null && [ "$i" -lt 30 ]; do sleep 1; i=$((i + 1)); done
  kill -KILL -"$old" 2>/dev/null
fi
echo "$(ps -o pgid= -p $$ | tr -d ' ') {nonce}" > "$lock"
(
  set -e
  cd "$tmp"
  tar -xf -
  mkdir -p "$root/work" "$root/tmp" "$tmp/out"
  if [ -d "$root/flake" ]; then chmod -R u+w "$root/flake"; rm -rf "$root/flake"; fi
  mv "$tmp/src" "$root/flake"
  cd "$root/flake"
  find . ! -type d | LC_ALL=C sort > "$tmp/tracked"
  if [ -f "$root/tracked" ]; then
    LC_ALL=C comm -23 "$root/tracked" "$tmp/tracked" | (cd "$root/work" && while IFS= read -r gone; do rm -f -- "$gone"; done)
  fi
  tar -cf - . | (cd "$root/work" && tar -xf -)
  mv "$tmp/tracked" "$root/tracked"
  {nix} --extra-experimental-features 'nix-command flakes' build --no-link --print-out-paths "path:$root/flake#"{attr} > "$tmp/package"
  package=$(tail -n 1 "$tmp/package")
{exports}  cd "$root/work"
  {private_tmp}"$package/bin/{program}" < /dev/null
) >&2
status=$?
echo "chi-run-{nonce} status=$status" >&2
{send_back}"#,
        slug = quote(&job.slug),
        nix = quote(&builder.nix),
        attr = quote(&attr),
        timeout = RUN_TIMEOUT.as_secs(),
    )
}

async fn stage_files(
    stage: &Path,
    token: &str,
    secrets: &[(String, PathBuf)],
    skip: &[String],
) -> std::io::Result<()> {
    let chi = stage.join("chi");
    tokio::fs::create_dir_all(chi.join("secrets")).await?;
    tokio::fs::create_dir_all(stage.join("out")).await?;
    tokio::fs::write(chi.join("token"), token).await?;
    let skip: String = skip
        .iter()
        .map(|path| format!("./{}\n", path.trim_end_matches('/')))
        .collect();
    tokio::fs::write(stage.join("skip"), skip).await?;
    for (name, path) in secrets {
        tokio::fs::copy(path, chi.join("secrets").join(name)).await?;
    }
    Ok(())
}

fn pack(stage: &Path, source: &Path) -> std::io::Result<tokio::process::Child> {
    tokio::process::Command::new("tar")
        .args([
            "--mode=u+w",
            "--exclude=./.git",
            "--anchored",
            "--no-wildcards",
            "--exclude-from",
        ])
        .arg(stage.join("skip"))
        .args(["--transform", "s,^\\.,src,S", "-cf", "-", "-C"])
        .arg(stage)
        .arg("chi")
        .arg("-C")
        .arg(source)
        .arg(".")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
}

fn unpack(into: &Path, input: Stdio) -> std::io::Result<tokio::process::Child> {
    tokio::process::Command::new("tar")
        .args(["-xf", "-", "-C"])
        .arg(into)
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
}

async fn follow(
    remote: &mut tokio::process::Child,
    log: &Path,
    marker: &str,
) -> std::io::Result<Option<i32>> {
    let stderr = remote.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
    let mut lines = tokio::io::BufReader::new(stderr);
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .await?;
    let (mut line, mut written, mut status) = (Vec::new(), 0u64, None);
    while lines.read_until(b'\n', &mut line).await? > 0 {
        let text = String::from_utf8_lossy(&line);
        if let Some(found) = text.trim_end().strip_prefix(marker) {
            status = found.parse::<i32>().ok();
        } else if written < MAX_LOG {
            file.write_all(&line).await?;
            written += line.len() as u64;
        }
        line.clear();
    }
    if let Some(code) = status {
        file.write_all(format!("[exit {code}]\n").as_bytes())
            .await?;
    }
    file.flush().await?;
    Ok(status)
}

/// Success is the marker line the script prints, never ssh's exit code.
pub(crate) async fn run(
    job: &Job,
    builder: &Builder,
    ssh: &Ssh,
    token: &str,
    secrets: &[(String, PathBuf)],
    stage: &Path,
    log: &Path,
) -> Result<bool, String> {
    let io = |e: std::io::Error| e.to_string();
    stage_files(stage, token, secrets, &job.skip)
        .await
        .map_err(io)?;
    let nonce = shell::secret();
    let mut pack = pack(stage, &job.source).map_err(|e| format!("tar: {e}"))?;
    let sent: Stdio = pack
        .stdout
        .take()
        .ok_or("tar has no stdout")?
        .try_into()
        .map_err(io)?;
    let mut remote = ssh
        .command(&builder.ssh, &script(job, builder, &nonce))
        .stdin(sent)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("ssh: {e}"))?;
    let received: Stdio = remote
        .stdout
        .take()
        .ok_or("ssh has no stdout")?
        .try_into()
        .map_err(io)?;
    let mut unpack = unpack(&stage.join("out"), received).map_err(|e| format!("tar: {e}"))?;
    let marker = format!("chi-run-{nonce} status=");
    let all = async {
        let status = follow(&mut remote, log, &marker).await?;
        remote.wait().await?;
        unpack.wait().await?;
        pack.wait().await?;
        Ok::<_, std::io::Error>(status)
    };
    let status = tokio::time::timeout(RUN_TIMEOUT, all)
        .await
        .map_err(|_| format!("the run took longer than {}s", RUN_TIMEOUT.as_secs()))?
        .map_err(io)?;
    status.map(|code| code == 0).ok_or_else(|| {
        format!(
            "{} never reported an exit status: ssh failed or the connection dropped",
            builder.name
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn executable(path: &Path, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn a_linux_job_sees_its_own_tmp_and_its_staging_dir() {
        let namespaces = std::process::Command::new("unshare")
            .args(["-rm", "true"])
            .status();
        if !namespaces.is_ok_and(|status| status.success()) {
            eprintln!("skipped: no user namespaces here");
            return;
        }
        let name = format!("chi-private-{}", shell::secret());
        let root = std::env::temp_dir().join(format!("{name}-root"));
        let tmp = Path::new("/tmp").join(&name);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("secret"), "s").unwrap();
        let job = r#"/bin/sh -ec 'id -u; cat "$0/secret"; touch "$0/out" "/tmp/claimed-${0##*/}"' "$tmp""#;
        let out = std::process::Command::new("/bin/sh")
            .args(["-ec", &format!("id -u\n{PRIVATE_TMP}{job}")])
            .env("tmp", &tmp)
            .env("root", &root)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{out:?}");
        let (outside, inside) = text.split_once('\n').unwrap();
        assert_eq!(inside, format!("{outside}\ns"));
        let claimed = format!("claimed-{name}");
        assert!(tmp.join("out").exists());
        assert!(root.join("tmp").join(&claimed).exists());
        assert!(!Path::new("/tmp").join(&claimed).exists());
        std::fs::remove_dir_all(&tmp).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn a_fake_builder_gets_the_source_and_secrets_and_sends_artifacts_back() {
        let dir = std::env::temp_dir().join(format!("chi-dispatch-{}", shell::secret()));
        let (home, source, package) = (dir.join("home"), dir.join("source"), dir.join("package"));
        for each in [&home, &source, &package.join("bin")] {
            std::fs::create_dir_all(each).unwrap();
        }
        std::fs::write(source.join("tracked.txt"), "v1\n").unwrap();
        executable(
            &package.join("bin/build"),
            "#!/bin/sh\nset -e\ncat tracked.txt\necho \"$CHI_REPO $CHI_ENV $CHI_BUILDER $CHI_COMMIT_COUNT\"\ncp \"$CHI_SECRETS/key\" \"$CHI_OUT/app.apk\"\necho 1.0 > \"$CHI_OUT/version\"\ntouch cache\n",
        );
        executable(
            &dir.join("nix"),
            &format!("#!/bin/sh\necho {}\n", package.display()),
        );
        executable(
            &dir.join("ssh"),
            &format!(
                "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexport HOME={}\nexec /bin/sh -c \"$*\"\n",
                home.display()
            ),
        );
        std::fs::write(dir.join("key"), "signed").unwrap();
        let builder = Builder {
            name: "nyx".to_owned(),
            ssh: "nyx".to_owned(),
            system: "aarch64-darwin".to_owned(),
            nix: dir.join("nix").display().to_string(),
            probe: String::new(),
        };
        let ssh = Ssh::fake(dir.join("ssh"));
        std::fs::create_dir_all(source.join("node_modules/zod")).unwrap();
        std::fs::write(source.join("node_modules/zod/index.js"), "agent").unwrap();
        std::fs::write(source.join("a[1].log"), "agent").unwrap();
        let installed = home.join(".cache/chi/acme/app/work/node_modules/zod/index.js");
        std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
        std::fs::write(&installed, "builder").unwrap();
        let job = Job {
            id: 7,
            build: true,
            name: "dev".to_owned(),
            slug: "acme/app".to_owned(),
            commit: "c".repeat(40),
            commit_count: 42,
            branch: "main".to_owned(),
            env: "staging".to_owned(),
            url: "http://chi".to_owned(),
            source: source.clone(),
            skip: vec!["a[1].log".to_owned(), "node_modules/".to_owned()],
        };
        let secrets = [("key".to_owned(), dir.join("key"))];
        let (stage, log) = (dir.join("stage"), dir.join("log"));
        use std::os::unix::process::CommandExt;
        let mut stale = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 300; : chi-run-old status="])
            .process_group(0)
            .spawn()
            .unwrap();
        std::fs::create_dir_all(home.join(".cache/chi/acme")).unwrap();
        std::fs::write(
            home.join(".cache/chi/acme/app.pid"),
            format!("{} old\n", stale.id()),
        )
        .unwrap();
        assert_eq!(
            run(&job, &builder, &ssh, "t", &secrets, &stage, &log).await,
            Ok(true)
        );
        assert_eq!(
            std::fs::read_to_string(stage.join("out/app.apk")).unwrap(),
            "signed"
        );
        assert_eq!(
            std::fs::read_to_string(stage.join("out/version")).unwrap(),
            "1.0\n"
        );
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("v1\nacme/app staging nyx 42"), "{text}");
        let work = home.join(".cache/chi/acme/app/work");
        assert!(work.join("cache").exists() && !work.join("a[1].log").exists());
        assert!(
            stale.try_wait().unwrap().is_some(),
            "the stale run still runs"
        );

        std::fs::remove_file(source.join("tracked.txt")).unwrap();
        std::fs::write(source.join("other.txt"), "v2").unwrap();
        executable(&package.join("bin/build"), "#!/bin/sh\nexit 3\n");
        let stage = dir.join("stage2");
        assert_eq!(
            run(&job, &builder, &ssh, "t", &secrets, &stage, &log).await,
            Ok(false)
        );
        assert!(!work.join("tracked.txt").exists());
        assert!(work.join("other.txt").exists() && work.join("cache").exists());
        assert!(!stage.join("out/app.apk").exists());
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "builder");
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.ends_with("[exit 3]\n"), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
