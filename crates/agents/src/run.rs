use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::oneshot,
};

use crate::Job;

const MAX_OUTPUT: usize = 4 * 1024 * 1024;
const MAX_STDERR: usize = 64 * 1024;
const ANSWER: &str = "answer.txt";
const RECIPE_BIN: &str = "/run/chi/bin";
pub const RECIPE_SOCKET: &str = "/run/chi/recipe.sock";
const TOOLS: &str = "Read,Edit,Write,Glob,Grep,Bash";
const ALLOWED: &str = "Read Edit Write Glob Grep Bash(chi-recipe *)";

pub struct Task {
    pub agent: String,
    pub model: String,
    pub prompt: String,
    pub timeout: i64,
    pub dir: PathBuf,
    pub bin: PathBuf,
    pub socket: PathBuf,
}

type Env = Vec<(&'static str, OsString)>;
type Ran = (bool, Vec<u8>, bool, String);

pub enum Stop {
    Cancelled,
    Failed(String),
}

fn invocation(job: &Job) -> (Vec<String>, String) {
    let mut args: Vec<String> = Vec::new();

    let input = if job.agent == "codex" {
        args.extend(
            [
                "exec",
                "--skip-git-repo-check",
                "--ephemeral",
                "--sandbox",
                "read-only",
                "--color",
                "never",
                "-o",
                ANSWER,
            ]
            .map(String::from),
        );
        if !job.model.is_empty() {
            args.extend(["-m".to_owned(), job.model.clone()]);
        }
        args.push("-".to_owned());
        if job.system.is_empty() {
            job.prompt.clone()
        } else {
            format!("{}\n\n{}", job.system, job.prompt)
        }
    } else {
        args.extend(
            [
                "--print",
                "--tools",
                "",
                "--strict-mcp-config",
                "--no-session-persistence",
            ]
            .map(String::from),
        );
        if !job.model.is_empty() {
            args.extend(["--model".to_owned(), job.model.clone()]);
        }
        if !job.system.is_empty() {
            args.extend(["--system-prompt".to_owned(), job.system.clone()]);
        }
        job.prompt.clone()
    };
    (args, input)
}

fn task_invocation(task: &Task, sandboxed: bool) -> Vec<String> {
    let codex = task.agent == "codex";
    let mut args: Vec<String> = if codex {
        let isolation: &[&str] = if sandboxed {
            &["--dangerously-bypass-approvals-and-sandbox"]
        } else {
            &["--sandbox", "workspace-write"]
        };
        [
            "exec",
            "--skip-git-repo-check",
            "--ephemeral",
            "--color",
            "never",
        ]
        .iter()
        .chain(isolation)
        .map(|arg| (*arg).to_owned())
        .collect()
    } else {
        [
            "--print",
            "--tools",
            TOOLS,
            "--allowedTools",
            ALLOWED,
            "--permission-mode",
            "dontAsk",
            "--setting-sources",
            "",
            "--strict-mcp-config",
            "--no-session-persistence",
        ]
        .map(String::from)
        .into()
    };
    if !task.model.is_empty() {
        args.extend([
            if codex { "-m" } else { "--model" }.to_owned(),
            task.model.clone(),
        ]);
    }
    if codex {
        args.push("-".to_owned());
    }
    args
}

fn recipe_view(task: &Task, sandboxed: bool) -> (Vec<OsString>, Env) {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let (bin, socket) = if sandboxed {
        (PathBuf::from(RECIPE_BIN), PathBuf::from(RECIPE_SOCKET))
    } else {
        (task.bin.clone(), task.socket.clone())
    };
    let mut joined = bin.into_os_string();
    joined.push(":");
    joined.push(path);
    let binds = if sandboxed {
        [
            "--ro-bind".into(),
            task.bin.clone().into(),
            RECIPE_BIN.into(),
            "--bind".into(),
            task.socket.clone().into(),
            RECIPE_SOCKET.into(),
        ]
        .into()
    } else {
        Vec::new()
    };
    (
        binds,
        vec![("PATH", joined), ("CHI_RECIPE_SOCKET", socket.into())],
    )
}

async fn read_capped(
    mut from: impl AsyncRead + Unpin,
    cap: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let (mut kept, mut buf, mut over) = (Vec::new(), [0u8; 8192], false);
    loop {
        let n = from.read(&mut buf).await?;
        if n == 0 {
            return Ok((kept, over));
        }
        let room = cap - kept.len();
        kept.extend_from_slice(&buf[..n.min(room)]);
        over |= n > room;
    }
}

fn environment(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)> {
    let mut kept: Vec<(OsString, OsString)> = vars
        .filter(|(key, _)| {
            let name = key.to_string_lossy();
            ["PATH", "HOME", "LANG", "TERM"].contains(&name.as_ref())
                || (["ANTHROPIC_", "CLAUDE_", "OPENAI_", "CODEX_"]
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
                    && !["CLAUDE_CONFIG_DIR", "CODEX_HOME"].contains(&name.as_ref()))
        })
        .collect();
    kept.push(("SHELL".into(), "/bin/sh".into()));
    kept
}

/// The CLI sees the store, its scratch dir and `$HOME`, where its login lives, but not chi's data,
/// credentials or environment. Killing bubblewrap takes every process the CLI started with it.
fn sandbox(dir: &Path, cli: &Path, extra: Vec<OsString>) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--unshare-all",
        "--share-net",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--ro-bind",
        "/nix/store",
        "/nix/store",
        "--ro-bind-try",
        "/run/current-system",
        "/run/current-system",
        "--ro-bind-try",
        "/bin",
        "/bin",
        "--ro-bind-try",
        "/usr",
        "/usr",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]
    .map(Into::into)
    .into();
    for etc in [
        "resolv.conf",
        "hosts",
        "ssl",
        "static",
        "nsswitch.conf",
        "passwd",
        "group",
    ] {
        let path = format!("/etc/{etc}");
        args.extend(["--ro-bind-try".into(), path.clone().into(), path.into()]);
    }
    for (key, value) in environment(std::env::vars_os()) {
        if key == "HOME" {
            args.extend(["--bind".into(), value.clone(), value.clone()]);
        }
        args.extend(["--setenv".into(), key, value]);
    }
    args.extend(extra);
    args.extend([
        "--bind".into(),
        dir.into(),
        dir.into(),
        "--chdir".into(),
        dir.into(),
        cli.into(),
    ]);
    args
}

async fn execute(
    bwrap: Option<&Path>,
    cli: &Path,
    dir: &Path,
    args: Vec<String>,
    input: String,
    (binds, env): (Vec<OsString>, Env),
) -> Result<Ran, String> {
    let mut command = match bwrap {
        Some(bwrap) => {
            let mut extra = binds;
            for (key, value) in env {
                extra.extend(["--setenv".into(), key.into(), value]);
            }
            let mut command = Command::new(bwrap);
            command.args(sandbox(dir, cli, extra));
            command
        }
        None => {
            let mut command = Command::new(cli);
            command
                .env_clear()
                .envs(environment(std::env::vars_os()))
                .envs(env);
            command
        }
    };
    let mut child = command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("{}: {e}", cli.display()))?;
    let (mut stdin, stdout, stderr) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let feed = async move {
        if let Some(stdin) = stdin.as_mut() {
            let _ = stdin.write_all(input.as_bytes()).await;
        }
        drop(stdin);
    };
    let (_, out, err, status) = tokio::join!(
        feed,
        read_capped(stdout.expect("stdout is piped"), MAX_OUTPUT),
        read_capped(stderr.expect("stderr is piped"), MAX_STDERR),
        child.wait(),
    );
    let ((out, over), (err, _)) = (
        out.map_err(|e| e.to_string())?,
        err.map_err(|e| e.to_string())?,
    );
    let status = status.map_err(|e| e.to_string())?;
    Ok((
        status.success(),
        out,
        over,
        String::from_utf8_lossy(&err).trim().to_owned(),
    ))
}

fn scratch(name: &str) -> Result<std::path::PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("chi-{name}-{}", shell::secret()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

pub async fn account(
    bwrap: Option<&Path>,
    cli: &Path,
    args: &[&str],
    input: &str,
) -> Result<(bool, Vec<u8>, String), String> {
    let dir = scratch("account")?;
    let args = args.iter().map(|arg| (*arg).to_owned()).collect();
    let outcome = tokio::time::timeout(
        Duration::from_secs(30),
        execute(bwrap, cli, &dir, args, input.to_owned(), Default::default()),
    )
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    let (ok, stdout, _, stderr) = outcome.map_err(|_| "timed out".to_owned())??;
    Ok((ok, stdout, stderr))
}

pub fn interactive(
    bwrap: Option<&Path>,
    cli: &Path,
    args: &[&str],
) -> Result<(tokio::process::Child, std::path::PathBuf), String> {
    let dir = scratch("login")?;
    let line = std::iter::once(cli.to_string_lossy().into_owned())
        .chain(args.iter().map(|arg| (*arg).to_owned()))
        .map(|word| format!("'{}'", word.replace('\'', r"'\''")))
        .collect::<Vec<_>>()
        .join(" ");
    let mut command = match bwrap {
        Some(bwrap) => {
            let mut command = Command::new(bwrap);
            command.args(sandbox(&dir, Path::new("script"), Vec::new()));
            command
        }
        None => {
            let mut command = Command::new("script");
            command.env_clear().envs(environment(std::env::vars_os()));
            command
        }
    };
    let spawned = command
        .args(["-qfe", "-E", "never", "-c"])
        .arg(format!("stty cols 4000 rows 50; exec {line}"))
        .arg("/dev/null")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn();
    match spawned {
        Ok(child) => Ok((child, dir)),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(format!("script: {e}"))
        }
    }
}

fn finished(
    done: Result<Result<Ran, String>, tokio::time::error::Elapsed>,
    timeout: i64,
) -> Result<(Vec<u8>, bool), String> {
    match done {
        Err(_) => Err(format!("timed out after {timeout}s")),
        Ok(Err(error)) => Err(error),
        Ok(Ok((false, _, _, stderr))) if stderr.is_empty() => {
            Err("the CLI failed without a message".to_owned())
        }
        Ok(Ok((false, _, _, stderr))) => Err(stderr),
        Ok(Ok((true, stdout, over, _))) => Ok((stdout, over)),
    }
}

pub async fn task(bwrap: Option<&Path>, cli: &Path, task: &Task) -> Result<String, String> {
    let sandboxed = bwrap.is_some();
    let limit = Duration::from_secs(task.timeout.max(1).unsigned_abs());
    let running = execute(
        bwrap,
        cli,
        &task.dir,
        task_invocation(task, sandboxed),
        task.prompt.clone(),
        recipe_view(task, sandboxed),
    );
    let (stdout, _) = finished(tokio::time::timeout(limit, running).await, task.timeout)?;
    Ok(String::from_utf8_lossy(&stdout).trim().to_owned())
}

pub async fn run(
    bwrap: Option<&Path>,
    cli: &Path,
    job: &Job,
    cancelled: oneshot::Receiver<()>,
) -> Result<String, Stop> {
    let dir = scratch(&format!("agent-{}", job.id)).map_err(Stop::Failed)?;
    let (args, input) = invocation(job);
    let limit = Duration::from_secs(job.timeout.max(1).unsigned_abs());
    let outcome = tokio::select! {
        done = tokio::time::timeout(limit, execute(bwrap, cli, &dir, args, input, Default::default())) => match finished(done, job.timeout) {
            Err(error) => Err(Stop::Failed(error)),
            Ok((_, true)) => Err(Stop::Failed("the answer is over 4 MiB".to_owned())),
            Ok((stdout, false)) => {
                let answer = if job.agent == "codex" { std::fs::read(dir.join(ANSWER)).unwrap_or(stdout) } else { stdout };
                Ok(String::from_utf8_lossy(&answer).trim().to_owned())
            }
        },
        Ok(()) = cancelled => Err(Stop::Cancelled),
    };
    let _ = std::fs::remove_dir_all(&dir);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn job(agent: &str, timeout: i64) -> Job {
        Job {
            id: 1,
            org_id: 1,
            agent: agent.to_owned(),
            model: "m".to_owned(),
            system: "be brief".to_owned(),
            prompt: "hello".to_owned(),
            source: String::new(),
            requester: String::new(),
            timeout,
            status: "running".to_owned(),
            output: String::new(),
            error: String::new(),
            created_at: 0,
            started_at: None,
            finished_at: None,
        }
    }

    fn script(name: &str, body: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("chi-fake-{name}-{}", shell::secret()));
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn the_sandbox_hides_chi_and_keeps_the_cli_login() {
        let args: Vec<String> = sandbox(Path::new("/tmp/job"), Path::new("claude"), Vec::new())
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.windows(3)
                .any(|w| w == ["--bind", "/tmp/job", "/tmp/job"])
        );
        assert!(
            !args
                .iter()
                .any(|arg| arg.contains("credentials") || arg == "/var/lib/chi")
        );
        assert_eq!(args.last().map(String::as_str), Some("claude"));
        assert!(args.contains(&"--clearenv".to_owned()));
    }

    #[tokio::test]
    async fn only_the_cli_variables_reach_it_and_none_moves_its_login() {
        let vars = [
            "HOME",
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "CLAUDE_CODE_USE_BEDROCK",
            "OPENAI_API_KEY",
            "CHI_SECRET",
        ]
        .map(|name| (OsString::from(name), OsString::from("v")));
        let kept: Vec<_> = environment(vars.into_iter())
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        assert_eq!(
            kept,
            ["HOME", "CLAUDE_CODE_USE_BEDROCK", "OPENAI_API_KEY", "SHELL"]
        );
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        let env = script("env", "env");
        let (_, out, _, _) = execute(
            None,
            &env,
            Path::new("/tmp"),
            Vec::new(),
            String::new(),
            Default::default(),
        )
        .await
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains("SHELL=/bin/sh") && !out.contains("CARGO_MANIFEST_DIR"),
            "{out}"
        );
        std::fs::remove_file(env).unwrap();
    }

    #[test]
    fn claude_gets_the_system_prompt_as_a_flag_and_codex_inline() {
        let (args, input) = invocation(&job("claude", 5));
        assert_eq!(
            args,
            [
                "--print",
                "--tools",
                "",
                "--strict-mcp-config",
                "--no-session-persistence",
                "--model",
                "m",
                "--system-prompt",
                "be brief"
            ]
        );
        assert_eq!(input, "hello");
        let (args, input) = invocation(&job("codex", 5));
        assert_eq!(args.last().map(String::as_str), Some("-"));
        assert!(args.contains(&"read-only".to_owned()));
        assert_eq!(input, "be brief\n\nhello");
    }

    #[tokio::test]
    async fn a_routine_agent_edits_its_checkout_and_finds_chi_recipe() {
        let dir = std::env::temp_dir().join(format!("chi-task-{}", shell::secret()));
        std::fs::create_dir_all(&dir).unwrap();
        let cli = script(
            "task",
            "cat > prompt.txt\necho \"$*\" > args.txt\ncommand -v chi-recipe\necho \"$CHI_RECIPE_SOCKET\"",
        );
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::copy(&cli, dir.join("bin/chi-recipe")).unwrap();
        let task = Task {
            agent: "claude".to_owned(),
            model: String::new(),
            prompt: "update deps".to_owned(),
            timeout: 5,
            dir: dir.clone(),
            bin: dir.join("bin"),
            socket: dir.join("recipe.sock"),
        };
        let answer = super::task(None, &cli, &task).await.unwrap();
        assert_eq!(
            answer,
            format!(
                "{}\n{}",
                dir.join("bin/chi-recipe").display(),
                dir.join("recipe.sock").display()
            )
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("prompt.txt")).unwrap(),
            "update deps"
        );
        let args = std::fs::read_to_string(dir.join("args.txt")).unwrap();
        assert!(
            args.contains("--permission-mode dontAsk") && args.contains("Bash(chi-recipe *)"),
            "{args}"
        );
        let sandboxed = task_invocation(
            &Task {
                agent: "codex".to_owned(),
                ..task
            },
            true,
        );
        assert!(sandboxed.contains(&"--dangerously-bypass-approvals-and-sandbox".to_owned()));
        let (binds, _) = recipe_view(
            &Task {
                agent: "codex".to_owned(),
                model: String::new(),
                prompt: String::new(),
                timeout: 1,
                dir: dir.clone(),
                bin: dir.join("bin"),
                socket: dir.join("s"),
            },
            true,
        );
        let argv: Vec<String> = sandbox(&dir, Path::new("codex"), binds)
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let sources = |flags: &[&str]| -> Vec<String> {
            argv.windows(2)
                .filter(|w| flags.contains(&w[0].as_str()))
                .map(|w| w[1].clone())
                .collect()
        };
        let mut writable = std::env::var("HOME").into_iter().collect::<Vec<_>>();
        writable.extend([dir.join("s"), dir.clone()].map(|p| p.display().to_string()));
        assert_eq!(sources(&["--bind"]), writable);
        let readable = sources(&["--ro-bind", "--ro-bind-try"]);
        assert!(
            readable
                .iter()
                .all(|path| ["/nix/store", "/run/current-system", "/bin", "/usr"]
                    .contains(&path.as_str())
                    || path.starts_with("/etc/")
                    || *path == dir.join("bin").display().to_string()),
            "{readable:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_file(cli).unwrap();
    }

    #[tokio::test]
    async fn the_answer_is_stdout_and_failures_carry_stderr() {
        let echo = script("echo", "cat");
        assert!(
            matches!(run(None, &echo, &job("claude", 5), oneshot::channel().1).await, Ok(answer) if answer == "hello")
        );
        let fail = script("fail", "echo broken >&2; exit 3");
        assert!(
            matches!(run(None, &fail, &job("claude", 5), oneshot::channel().1).await, Err(Stop::Failed(error)) if error == "broken")
        );
        let slow = script("slow", "sleep 5");
        assert!(
            matches!(run(None, &slow, &job("claude", 1), oneshot::channel().1).await, Err(Stop::Failed(error)) if error.starts_with("timed out"))
        );
        let (stop, cancelled) = oneshot::channel();
        stop.send(()).unwrap();
        assert!(matches!(
            run(None, &slow, &job("claude", 5), cancelled).await,
            Err(Stop::Cancelled)
        ));
        for path in [echo, fail, slow] {
            std::fs::remove_file(path).unwrap();
        }
    }
}
