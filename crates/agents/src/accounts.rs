use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};
use shell::{Failure, Limiter, SessionUser};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Child,
    sync::{mpsc, oneshot},
};

use crate::{Agents, run};

pub(crate) const LOGIN_TTL: Duration = Duration::from_secs(300);
const MAX_PROMPT: usize = 64 * 1024;
pub(crate) const STALE: &str = "sign in again to change agent accounts";

#[derive(Clone)]
pub(crate) struct Accounts {
    slot: Arc<Mutex<Option<Login>>>,
    attempts: Arc<Limiter>,
    ttl: Duration,
}

struct Login {
    id: String,
    user_id: i64,
    session: String,
    agent: String,
    url: String,
    code: String,
    outcome: Option<String>,
    input: Option<mpsc::Sender<String>>,
    cancel: Option<oneshot::Sender<()>>,
}

pub(crate) struct View {
    pub id: String,
    pub agent: String,
    pub url: String,
    pub code: String,
    pub outcome: Option<String>,
    pub awaiting_code: bool,
}

impl Accounts {
    pub(crate) fn new(ttl: Duration) -> Self {
        Self {
            slot: Arc::default(),
            attempts: Arc::new(Limiter::new(1.0 / 60.0, 5.0)),
            ttl,
        }
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Login>> {
        self.slot
            .lock()
            .expect("no holder of the login slot panics")
    }

    fn saw(&self, id: &str, seen: &[u8]) {
        let complete = seen
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(&[][..], |end| &seen[..end]);
        let (url, code) = prompt(&plain(complete));
        let mut slot = self.slot();
        let Some(login) = slot.as_mut().filter(|login| login.id == id) else {
            return;
        };
        if login.url.is_empty() {
            login.url = url.unwrap_or_default();
        }
        if login.code.is_empty() {
            login.code = code.unwrap_or_default();
        }
    }

    fn finish(&self, id: &str, outcome: &str) {
        if let Some(login) = self.slot().as_mut().filter(|login| login.id == id) {
            login.outcome = Some(outcome.to_owned());
            login.input = None;
            login.cancel = None;
            login.url.clear();
            login.code.clear();
        }
    }

    pub(crate) fn view(&self, user: &SessionUser, headers: &HeaderMap) -> Option<Result<View, ()>> {
        let session = shell::session_hash(headers)?;
        let slot = self.slot();
        let login = slot.as_ref()?;
        if login.session != session || login.user_id != user.user_id {
            return login.outcome.is_none().then_some(Err(()));
        }
        Some(Ok(View {
            id: login.id.clone(),
            agent: login.agent.clone(),
            url: login.url.clone(),
            code: login.code.clone(),
            outcome: login.outcome.clone(),
            awaiting_code: login.input.is_some() && login.agent == "claude",
        }))
    }

    fn busy(&self) -> bool {
        self.slot()
            .as_ref()
            .is_some_and(|login| login.outcome.is_none())
    }
}

pub(crate) fn command(agent: &str, action: &str) -> Option<&'static [&'static str]> {
    Some(match (agent, action) {
        ("claude", "login") => &["auth", "login", "--claudeai"],
        ("claude", "logout") => &["auth", "logout"],
        ("claude", "status") => &["auth", "status", "--json"],
        ("codex", "login") => &["login", "--device-auth"],
        ("codex", "logout") => &["logout"],
        ("codex", "key") => &["login", "--with-access-token"],
        ("codex", "status") => &["login", "status"],
        _ => return None,
    })
}

pub fn same_origin(headers: &HeaderMap) -> bool {
    let text = |name| {
        headers
            .get(name)
            .and_then(|value: &header::HeaderValue| value.to_str().ok())
    };
    match (text(header::ORIGIN), text(header::HOST)) {
        (Some(origin), Some(host)) => origin
            .split_once("://")
            .is_some_and(|(_, authority)| authority == host),
        _ => false,
    }
}

pub(crate) fn admin(user: &SessionUser) -> bool {
    user.admin && user.provider.is_none()
}

fn check(user: &SessionUser, headers: &HeaderMap) -> Result<String, Failure> {
    if !same_origin(headers) {
        return Err(Failure::new(
            StatusCode::FORBIDDEN,
            "cross-origin request refused",
        ));
    }
    if !admin(user) {
        return Err(Failure::forbidden());
    }
    shell::session_hash(headers).ok_or_else(Failure::forbidden)
}

fn plain(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let (mut out, mut chars) = (String::new(), text.chars());
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                if let Some(opener @ ('[' | ']')) = chars.next() {
                    let _ = chars.by_ref().find(|c| match opener {
                        '[' => ('@'..='~').contains(c),
                        _ => *c == '\x07' || *c == '\x1b',
                    });
                }
            }
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

fn prompt(text: &str) -> (Option<String>, Option<String>) {
    let url = text
        .split_whitespace()
        .find(|word| word.starts_with("https://"))
        .map(str::to_owned);
    let code = text
        .split_whitespace()
        .find(|word| {
            word.split_once('-').is_some_and(|(a, b)| {
                [a, b].iter().all(|part| {
                    part.len() >= 4
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                })
            })
        })
        .map(str::to_owned);
    (url, code)
}

fn last_said(text: &str, entered: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .rev()
        .find(|line| {
            !line.is_empty()
                && (entered.is_empty() || !line.contains(entered))
                && prompt(line).1.is_none()
                && line
                    .split_whitespace()
                    .all(|word| word.len() < 32 && !word.contains("://"))
        })
        .map(|line| line.chars().take(200).collect())
}

fn exited(status: std::io::Result<std::process::ExitStatus>, seen: &[u8], entered: &str) -> String {
    match status.map(|status| status.code()) {
        Ok(Some(0)) => "succeeded".to_owned(),
        Ok(Some(code)) => match last_said(&plain(seen), entered) {
            Some(line) => format!("failed: the CLI exited with status {code}: {line}"),
            None => format!("failed: the CLI exited with status {code}"),
        },
        _ => "failed: the CLI was killed".to_owned(),
    }
}

impl Agents {
    pub(crate) fn cli(&self, agent: &str) -> PathBuf {
        self.clis
            .get(agent)
            .cloned()
            .unwrap_or_else(|| PathBuf::from(agent))
    }

    fn account_event(&self, user: &SessionUser, kind: &str, agent: &str, outcome: &str) {
        let shell = self.shell.clone();
        let event = json!({ "type": kind, "agent": agent, "by": user.email, "outcome": outcome });
        tokio::spawn(async move {
            shell.run_hooks(&event).await;
        });
    }

    async fn reauth(
        &self,
        user: &SessionUser,
        headers: &HeaderMap,
        kind: &str,
        agent: &str,
    ) -> Result<String, Failure> {
        let gate = async {
            let session = check(user, headers)?;
            if !self.accounts.attempts.allow(&user.user_id.to_string()) {
                return Err(Failure::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "too many account attempts, wait a few minutes",
                ));
            }
            if !self.shell.fresh_sign_in(headers).await? {
                return Err(Failure::new(StatusCode::FORBIDDEN, STALE));
            }
            if self.accounts.busy() {
                return Err(Failure::new(
                    StatusCode::CONFLICT,
                    "another account login is running: cancel it or wait for it to end",
                ));
            }
            Ok(session)
        }
        .await;
        if let Err(Failure(_, reason)) = &gate {
            let reason = if reason == STALE {
                "stale sign-in"
            } else {
                reason
            };
            self.account_event(user, kind, agent, &format!("refused: {reason}"));
        }
        gate
    }

    pub async fn account_checks(&self) -> Vec<shell::Check> {
        let mut checks = Vec::new();
        for (agent, _) in crate::AGENTS {
            let outcome = match self.account_status(agent).await {
                (true, label) => Ok(["logged in", &label].join(" ").trim_end().to_owned()),
                (false, label) if label == "status unavailable" => Err((
                    format!("{} does not run", self.cli(agent).display()),
                    format!(
                        "add {agent} to services.chi.agents or set CHI_{}",
                        agent.to_uppercase()
                    ),
                )),
                (false, _) => Err((
                    "not logged in".to_owned(),
                    "log in on /agents/accounts".to_owned(),
                )),
            };
            checks.push(shell::Check::new("agents", agent, outcome));
        }
        checks
    }

    pub(crate) async fn account_status(&self, agent: &str) -> (bool, String) {
        let Some(args) = command(agent, "status") else {
            return (false, String::new());
        };
        let Ok((ok, stdout, stderr)) = run::account(
            self.bwrap.as_deref().map(PathBuf::as_path),
            &self.cli(agent),
            args,
            "",
        )
        .await
        else {
            return (false, "status unavailable".to_owned());
        };
        if agent == "claude" {
            let status: Value = serde_json::from_slice(&stdout).unwrap_or_default();
            let label = [&status["email"], &status["subscriptionType"]]
                .iter()
                .filter_map(|value| value.as_str())
                .collect::<Vec<_>>()
                .join(" · ");
            (status["loggedIn"].as_bool() == Some(true), label)
        } else {
            let text = format!("{}{stderr}", String::from_utf8_lossy(&stdout));
            let label = ["ChatGPT", "API key"]
                .into_iter()
                .find(|method| text.contains(method))
                .unwrap_or("");
            (ok, label.to_owned())
        }
    }

    pub(crate) async fn begin_login(
        &self,
        user: &SessionUser,
        headers: &HeaderMap,
        agent: &str,
    ) -> Result<(), Failure> {
        let args = command(agent, "login")
            .ok_or_else(|| Failure::bad_request("agent is codex"))?;
        let session = self.reauth(user, headers, "account.login", agent).await?;
        let id = shell::secret();
        let (input, typed) = mpsc::channel(1);
        let (cancel, cancelled) = oneshot::channel();
        {
            let mut slot = self.accounts.slot();
            if slot.as_ref().is_some_and(|login| login.outcome.is_none()) {
                drop(slot);
                self.account_event(
                    user,
                    "account.login",
                    agent,
                    "refused: another login is running",
                );
                return Err(Failure::new(
                    StatusCode::CONFLICT,
                    "another account login is running",
                ));
            }
            *slot = Some(Login {
                id: id.clone(),
                user_id: user.user_id,
                session,
                agent: agent.to_owned(),
                url: String::new(),
                code: String::new(),
                outcome: None,
                input: Some(input),
                cancel: Some(cancel),
            });
        }
        let (child, dir) = match run::interactive(
            self.bwrap.as_deref().map(PathBuf::as_path),
            &self.cli(agent),
            args,
        ) {
            Ok(spawned) => spawned,
            Err(error) => {
                eprintln!("agents: account login could not start: {error}");
                self.accounts.finish(&id, "failed: the CLI could not start");
                self.account_event(
                    user,
                    "account.login",
                    agent,
                    "failed: the CLI could not start",
                );
                return Err(Failure::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "the CLI could not start",
                ));
            }
        };
        self.account_event(user, "account.login", agent, "started");
        tokio::spawn(
            self.clone()
                .drive(user.clone(), id, child, dir, typed, cancelled),
        );
        Ok(())
    }

    async fn drive(
        self,
        user: SessionUser,
        id: String,
        mut child: Child,
        dir: PathBuf,
        mut typed: mpsc::Receiver<String>,
        mut cancelled: oneshot::Receiver<()>,
    ) {
        let mut stdin = child.stdin.take();
        let mut stdout = child.stdout.take().expect("stdout is piped");
        let deadline = tokio::time::sleep(self.accounts.ttl);
        tokio::pin!(deadline);
        let (mut seen, mut buf, mut reading) = (Vec::new(), [0u8; 4096], true);
        let mut entered = String::new();
        let outcome = loop {
            tokio::select! {
                biased;
                read = stdout.read(&mut buf), if reading => match read {
                    Ok(0) | Err(_) => reading = false,
                    Ok(n) => {
                        if seen.len() < MAX_PROMPT {
                            seen.extend_from_slice(&buf[..n]);
                            self.accounts.saw(&id, &seen);
                        }
                    }
                },
                Some(code) = typed.recv() => {
                    if let Some(stdin) = stdin.as_mut() {
                        let _ = stdin.write_all(format!("{code}\r").as_bytes()).await;
                    }
                    entered = code;
                }
                status = child.wait() => break exited(status, &seen, &entered),
                () = &mut deadline => break format!("timed out after {}s", self.accounts.ttl.as_secs()),
                _ = &mut cancelled => break "cancelled".to_owned(),
            }
        };
        let _ = child.kill().await;
        drop(seen);
        let _ = std::fs::remove_dir_all(&dir);
        let agent = self
            .accounts
            .slot()
            .as_ref()
            .map(|login| login.agent.clone())
            .unwrap_or_default();
        self.accounts.finish(&id, &outcome);
        self.account_event(&user, "account.login", &agent, &outcome);
    }

    fn own_login<T>(
        &self,
        user: &SessionUser,
        headers: &HeaderMap,
        id: &str,
        take: impl FnOnce(&mut Login) -> Option<T>,
    ) -> Result<T, Failure> {
        let session = check(user, headers)?;
        let mut slot = self.accounts.slot();
        slot.as_mut()
            .filter(|login| {
                login.id == id
                    && login.session == session
                    && login.user_id == user.user_id
                    && login.outcome.is_none()
            })
            .and_then(take)
            .ok_or_else(|| {
                Failure::new(
                    StatusCode::CONFLICT,
                    "this login is over or belongs to another sign-in",
                )
            })
    }

    pub(crate) async fn login_code(
        &self,
        user: &SessionUser,
        headers: &HeaderMap,
        id: &str,
        code: &str,
    ) -> Result<(), Failure> {
        let code = code.trim();
        if code.is_empty() || code.len() > 4096 || code.chars().any(char::is_control) {
            return Err(Failure::bad_request(
                "paste the code the sign-in page shows",
            ));
        }
        let input = self.own_login(user, headers, id, |login| login.input.take())?;
        input
            .send(code.to_owned())
            .await
            .map_err(|_| Failure::new(StatusCode::CONFLICT, "this login is over"))
    }

    pub(crate) fn login_cancel(
        &self,
        user: &SessionUser,
        headers: &HeaderMap,
        id: &str,
    ) -> Result<(), Failure> {
        let cancel = self.own_login(user, headers, id, |login| login.cancel.take())?;
        let _ = cancel.send(());
        Ok(())
    }

    pub(crate) async fn logout(
        &self,
        user: &SessionUser,
        headers: &HeaderMap,
        agent: &str,
    ) -> Result<(), Failure> {
        let args = command(agent, "logout")
            .ok_or_else(|| Failure::bad_request("agent is codex"))?;
        self.settle(user, headers, ("account.logout", agent), args, "").await
    }

    pub(crate) async fn add_key(
        &self,
        user: &SessionUser,
        headers: &HeaderMap,
        key: &str,
    ) -> Result<(), Failure> {
        let key = key.trim();
        if key.is_empty() || key.len() > 8192 || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(Failure::bad_request("paste the whole access key"));
        }
        let args = command("codex", "key").expect("codex takes a key");
        self.settle(user, headers, ("account.key", "codex"), args, key).await
    }

    async fn settle(
        &self,
        user: &SessionUser,
        headers: &HeaderMap,
        (kind, agent): (&str, &str),
        args: &[&str],
        input: &str,
    ) -> Result<(), Failure> {
        self.reauth(user, headers, kind, agent).await?;
        let outcome = match run::account(
            self.bwrap.as_deref().map(PathBuf::as_path),
            &self.cli(agent),
            args,
            input,
        )
        .await
        {
            Ok((true, _, _)) => "succeeded".to_owned(),
            Ok((false, stdout, stderr)) => match last_said(&plain(&[stdout, stderr.into_bytes()].concat()), input) {
                Some(line) => format!("failed: {line}"),
                None => "failed: the CLI exited with an error".to_owned(),
            },
            Err(_) => "failed: the CLI did not run".to_owned(),
        };
        self.account_event(user, kind, agent, &outcome);
        if outcome == "succeeded" {
            Ok(())
        } else {
            Err(Failure::new(
                StatusCode::BAD_GATEWAY,
                &format!("{} {outcome}", kind.trim_start_matches("account.")),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Bench {
        agents: Agents,
        owner: SessionUser,
        dir: PathBuf,
    }

    fn executable(path: &std::path::Path, body: &str) {
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    async fn bench(cli: &str, ttl: Duration) -> Bench {
        let dir = std::env::temp_dir().join(format!("chi-accounts-{}", shell::secret()));
        std::fs::create_dir_all(&dir).unwrap();
        let hook = dir.join("hook");
        executable(
            &hook,
            &format!(
                "cat >> {}/events; echo >> {}/events",
                dir.display(),
                dir.display()
            ),
        );
        let fake = dir.join("claude");
        executable(
            &fake,
            &format!("echo $$ > {0}/pid\nenv > {0}/env\n{cli}", dir.display()),
        );
        let shell = shell::Shell::open(&dir, "http://chi.test", vec![hook]).unwrap();
        let user_id = shell.ensure_user("owner@chi.test").await.unwrap();
        let mut agents = Agents::open(&dir, shell).unwrap();
        agents.clis = Arc::new([("claude", fake.clone()), ("codex", fake)].into());
        agents.bwrap = None;
        agents.accounts = Accounts::new(ttl);
        let owner = SessionUser {
            user_id,
            email: "owner@chi.test".to_owned(),
            admin: true,
            provider: None,
        };
        Bench { agents, owner, dir }
    }

    fn headers(cookie: &str, extra: &[(&'static str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in [
            ("host", "chi.test"),
            ("origin", "http://chi.test"),
            ("cookie", cookie),
        ]
        .into_iter()
        .chain(extra.iter().copied())
        {
            headers.insert(name, value.parse().unwrap());
        }
        headers
    }

    async fn until(what: impl Fn() -> bool) {
        for _ in 0..100 {
            if what() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("condition never held");
    }

    fn sign_in(bench: &Bench, headers: &HeaderMap, provider: Option<i64>, ago: i64) {
        let ttl = if provider.is_some() {
            86_400
        } else {
            30 * 86_400
        };
        rusqlite::Connection::open(bench.dir.join("chi.db"))
            .unwrap()
            .execute(
                "INSERT INTO sessions (token_hash, user_id, provider_id, expires_at) VALUES (?1, ?2, ?3, ?4)",
                (shell::session_hash(headers).unwrap(), bench.owner.user_id, provider, shell::now() - ago + ttl),
            )
            .unwrap();
    }

    fn events(bench: &Bench) -> String {
        std::fs::read_to_string(bench.dir.join("events")).unwrap_or_default()
    }

    const CLAUDE: &str = r#"case "$1 $2" in
"auth login") printf 'visit:\r\n\033]8;;https://example.test/oauth?a=1\007\033[94mhttps://example.test/oauth?a=1\033[39m\033]8;;\007\r\nPaste code here if prompted > '; read code; [ "$code" = good ];;
"auth status") echo '{"loggedIn":true,"email":"me@example.test","subscriptionType":"max"}';;
"auth logout") exit 0;;
"login --with-access-token") read key; [ "$key" = good-key ] || { echo 'Error logging in with access token: rejected'; exit 1; };;
*) exit 9;;
esac"#;

    #[test]
    fn only_a_native_suite_admin_on_the_same_origin_passes() {
        let user = |admin, provider| SessionUser {
            user_id: 1,
            email: String::new(),
            admin,
            provider,
        };
        let admin = user(true, None);
        assert!(check(&admin, &headers("chi_session=a", &[])).is_ok());
        for refused in [user(false, None), user(true, Some((1, 1, true)))] {
            assert!(check(&refused, &headers("chi_session=a", &[])).is_err());
        }
        assert!(
            check(
                &admin,
                &headers("chi_session=a", &[("origin", "https://evil.test")])
            )
            .is_err()
        );
        let mut no_origin = headers("chi_session=a", &[]);
        no_origin.remove("origin");
        assert!(check(&admin, &no_origin).is_err());
        assert!(check(&admin, &headers("other=a", &[])).is_err());
    }

    #[test]
    fn the_prompt_yields_the_link_and_the_device_code_only() {
        let claude = b"visit:\r\n\x1b]8;;https://claude.ai/oauth/authorize?x=1\x07\x1b[94mhttps://claude.ai/oauth/authorize?x=1\x1b[39m\x1b]8;;\x07\r\n";
        assert_eq!(
            prompt(&plain(claude)),
            (
                Some("https://claude.ai/oauth/authorize?x=1".to_owned()),
                None
            )
        );
        let codex = b"1. Open\r\n   \x1b[94mhttps://auth.openai.com/codex/device\x1b[0m\r\n2. Enter this one-time code \x1b[90m(expires in 15 minutes)\x1b[0m\r\n   \x1b[94mAB12-CD34E\x1b[0m\r\n";
        assert_eq!(
            prompt(&plain(codex)),
            (
                Some("https://auth.openai.com/codex/device".to_owned()),
                Some("AB12-CD34E".to_owned())
            )
        );
    }

    #[test]
    fn a_failure_keeps_the_last_line_but_no_link_code_or_token() {
        use std::os::unix::process::ExitStatusExt;
        let failed = || Ok(std::process::ExitStatus::from_raw(256));
        let claude = b"visit:\r\nhttps://claude.ai/oauth/authorize?x=1\r\nPaste code here if prompted > abc#def\r\nOAuth error: Request failed with status code 400\r\nsk-ant-oat01-0123456789abcdef0123456789abcdef\r\n";
        assert_eq!(
            exited(failed(), claude, "abc#def"),
            "failed: the CLI exited with status 1: OAuth error: Request failed with status code 400"
        );
        let codex = b"https://auth.openai.com/codex/device\r\n   AB12-CD34E\r\n";
        assert_eq!(
            exited(failed(), codex, ""),
            "failed: the CLI exited with status 1"
        );
    }

    #[tokio::test]
    async fn a_change_needs_a_fresh_sign_in_and_is_rate_limited() {
        let bench = bench(CLAUDE, LOGIN_TTL).await;
        let (stale, sso, unknown, fresh) = (
            headers("chi_session=stale", &[]),
            headers("chi_session=sso", &[]),
            headers("chi_session=unknown", &[]),
            headers("chi_session=fresh", &[]),
        );
        sign_in(&bench, &stale, None, 11 * 60);
        sign_in(&bench, &sso, Some(1), 11 * 60);
        sign_in(&bench, &fresh, None, 0);
        for own in [&stale, &sso, &unknown, &stale] {
            let Err(Failure(status, reason)) =
                bench.agents.begin_login(&bench.owner, own, "claude").await
            else {
                panic!("a stale sign-in started a login");
            };
            assert_eq!((status, reason.as_str()), (StatusCode::FORBIDDEN, STALE));
        }
        let Err(Failure(status, _)) = bench.agents.logout(&bench.owner, &stale, "claude").await
        else {
            panic!("a stale sign-in logged out");
        };
        assert_eq!(status, StatusCode::FORBIDDEN);
        let Err(Failure(status, _)) = bench
            .agents
            .begin_login(&bench.owner, &fresh, "claude")
            .await
        else {
            panic!("the sixth attempt was not limited");
        };
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        until(|| events(&bench).matches("refused: stale sign-in").count() == 5).await;
        assert!(events(&bench).contains("refused: too many account attempts"));
        assert!(bench.agents.accounts.view(&bench.owner, &fresh).is_none());
        std::fs::remove_dir_all(&bench.dir).unwrap();
    }

    #[tokio::test]
    async fn one_login_runs_at_a_time_and_its_code_is_taken_once_from_its_own_session() {
        let bench = bench(CLAUDE, LOGIN_TTL).await;
        let (own, other) = (
            headers("chi_session=mine", &[]),
            headers("chi_session=other", &[]),
        );
        sign_in(&bench, &own, None, 0);
        assert_eq!(
            bench.agents.account_status("claude").await,
            (true, "me@example.test · max".to_owned())
        );
        bench
            .agents
            .begin_login(&bench.owner, &own, "claude")
            .await
            .unwrap();
        let view = || {
            bench
                .agents
                .accounts
                .view(&bench.owner, &own)
                .unwrap()
                .unwrap()
        };
        until(|| !view().url.is_empty()).await;
        assert_eq!(view().url, "https://example.test/oauth?a=1");
        assert!(view().awaiting_code);
        assert!(matches!(
            bench.agents.accounts.view(&bench.owner, &other),
            Some(Err(()))
        ));

        let Err(Failure(status, _)) = bench.agents.begin_login(&bench.owner, &own, "codex").await
        else {
            panic!("a second login started");
        };
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(
            bench
                .agents
                .login_code(&bench.owner, &other, &view().id, "good")
                .await
                .is_err()
        );
        assert!(
            bench
                .agents
                .login_cancel(&bench.owner, &other, &view().id)
                .is_err()
        );
        assert!(
            bench
                .agents
                .login_code(&bench.owner, &own, "guess", "good")
                .await
                .is_err()
        );

        let id = view().id;
        bench
            .agents
            .login_code(&bench.owner, &own, &id, "good")
            .await
            .unwrap();
        assert!(
            bench
                .agents
                .login_code(&bench.owner, &own, &id, "good")
                .await
                .is_err()
        );
        until(|| view().outcome.is_some()).await;
        assert_eq!(view().outcome.as_deref(), Some("succeeded"));
        assert!(view().url.is_empty());
        until(|| events(&bench).contains(r#""outcome":"succeeded""#)).await;
        let log = events(&bench);
        assert!(
            log.contains(r#""outcome":"started""#)
                && log.contains("refused: another account login is running")
        );
        assert!(!log.contains("example.test/oauth") && !log.contains("good"));

        bench
            .agents
            .logout(&bench.owner, &own, "claude")
            .await
            .unwrap();
        until(|| events(&bench).contains("account.logout")).await;
        std::fs::remove_dir_all(&bench.dir).unwrap();
    }

    #[tokio::test]
    async fn an_access_key_goes_in_on_stdin_and_never_into_the_log() {
        let bench = bench(CLAUDE, LOGIN_TTL).await;
        let own = headers("chi_session=mine", &[]);
        sign_in(&bench, &own, None, 0);
        assert!(bench.agents.add_key(&bench.owner, &own, "two words").await.is_err());
        let Err(Failure(_, reason)) = bench.agents.add_key(&bench.owner, &own, "bad-key").await else {
            panic!("a rejected key passed");
        };
        assert_eq!(reason, "key failed: Error logging in with access token: rejected");
        bench.agents.add_key(&bench.owner, &own, "good-key").await.unwrap();
        until(|| events(&bench).matches("account.key").count() == 2).await;
        assert!(!events(&bench).contains("bad-key") && !events(&bench).contains("good-key"));
        std::fs::remove_dir_all(&bench.dir).unwrap();
    }

    #[tokio::test]
    async fn a_login_is_killed_when_it_times_out() {
        let bench = bench("sleep 60", Duration::from_secs(1)).await;
        let own = headers("chi_session=mine", &[]);
        sign_in(&bench, &own, Some(1), 9 * 60);
        bench
            .agents
            .begin_login(&bench.owner, &own, "claude")
            .await
            .unwrap();
        let view = || {
            bench
                .agents
                .accounts
                .view(&bench.owner, &own)
                .unwrap()
                .unwrap()
        };
        until(|| view().outcome.is_some()).await;
        assert_eq!(view().outcome.as_deref(), Some("timed out after 1s"));
        assert!(
            !std::fs::read_to_string(bench.dir.join("env"))
                .unwrap()
                .contains("CARGO_MANIFEST_DIR")
        );
        let pid = std::fs::read_to_string(bench.dir.join("pid")).unwrap();
        until(|| !std::path::Path::new(&format!("/proc/{}", pid.trim())).exists()).await;
        until(|| events(&bench).contains("timed out")).await;
        assert!(!bench.agents.accounts.busy());
        std::fs::remove_dir_all(&bench.dir).unwrap();
    }
}
