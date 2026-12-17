pub mod find;
mod markdown;
mod oauth;
mod scim;
mod sso;
mod store;
mod ui;
mod web;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

pub use find::Item;
pub use markdown::{autolink, identifiers, markdown};
pub use oauth::bearer;
pub use store::{Person, Repo, SessionUser};
pub use ui::{APPS, app_icon, empty, glyph, hub_page, org_page, path, repo_glyph};
pub use web::{Visit, session_hash, visit};

#[derive(Debug)]
pub struct Failure(pub StatusCode, pub String);

impl Failure {
    pub fn new(status: StatusCode, message: &str) -> Self {
        Self(status, message.to_owned())
    }

    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not found")
    }

    pub fn bad_request(message: &str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn forbidden() -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden")
    }
}

impl<E: std::error::Error> From<E> for Failure {
    fn from(error: E) -> Self {
        eprintln!("internal error: {error}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub fn open(path: &Path, schema: &str) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "cache_size", -256)?;
        conn.execute_batch(schema)?;
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, Failure> {
        let conn = self.0.clone();
        Ok(tokio::task::spawn_blocking(move || {
            f(&mut conn.lock().expect("a panicking query aborts the process"))
        })
        .await??)
    }
}

pub fn mount<S: Clone + Send + Sync + 'static>(path: &str, routes: Router<S>, state: S) -> Router {
    Router::new().nest(path, routes).with_state(state)
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn utc(ts: i64) -> String {
    let (days, secs) = (ts.div_euclid(86400), ts.rem_euclid(86400));
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}Z",
        secs / 3600,
        secs % 3600 / 60
    )
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

pub fn secret() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("os entropy");
    hex(&bytes)
}

pub fn url_encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn client_ip(headers: &HeaderMap) -> String {
    headers
        .get("cf-connecting-ip")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("local")
        .to_owned()
}

pub struct Limiter {
    buckets: Mutex<HashMap<String, (f64, i64)>>,
    per_second: f64,
    burst: f64,
}

const MAX_KEYS: usize = 20_000;

impl Limiter {
    pub fn new(per_second: f64, burst: f64) -> Self {
        Self {
            buckets: Mutex::new(HashMap::new()),
            per_second,
            burst,
        }
    }

    pub fn allow(&self, key: &str) -> bool {
        self.allow_at(key, now())
    }

    fn allow_at(&self, key: &str, now: i64) -> bool {
        let mut buckets = self
            .buckets
            .lock()
            .expect("no holder of the bucket map panics");
        if buckets.len() >= MAX_KEYS {
            buckets.clear();
        }
        let (tokens, last) = buckets.entry(key.to_owned()).or_insert((self.burst, now));
        *tokens = (*tokens + (now - *last) as f64 * self.per_second).min(self.burst);
        *last = now;
        if *tokens < 1.0 {
            return false;
        }
        *tokens -= 1.0;
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Role {
    Viewer,
    Maintainer,
    Owner,
}

impl Role {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "viewer" => Some(Self::Viewer),
            "maintainer" => Some(Self::Maintainer),
            "owner" => Some(Self::Owner),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Maintainer => "maintainer",
            Self::Owner => "owner",
        }
    }}

#[derive(Clone)]
pub struct Ctx {
    pub org_id: i64,
    pub org_name: String,
    pub slug: String,
    pub user_id: i64,
    pub email: String,
    pub role: Role,
    pub app: &'static str,
    pub apps: Vec<&'static str>,
    pub welcome: bool,
    pub pins: Vec<Pin>,
}

impl Ctx {
    pub fn require(&self, role: Role) -> Result<(), Failure> {
        if self.role >= role {
            Ok(())
        } else {
            Err(Failure::new(
                StatusCode::FORBIDDEN,
                &format!(
                    "this needs the {} role; you are {}",
                    role.as_str(),
                    self.role.as_str()
                ),
            ))
        }
    }

    pub fn href(&self, path: &str) -> String {
        format!("/{}{path}", self.slug)
    }
}

struct Pending {
    provider_id: i64,
    verifier: String,
    next: String,
}

#[derive(Clone)]
pub struct Pin {
    pub id: i64,
    pub name: String,
    pub url: String,
}

pub struct HookResult {
    pub hook: String,
    pub ok: bool,
    pub output: String,
}

#[derive(Clone, serde::Serialize)]
pub struct Check {
    pub group: String,
    pub name: String,
    pub status: &'static str,
    pub reason: String,
    pub fix: String,
}

impl Check {
    pub fn new(group: &str, name: &str, outcome: Result<String, (String, String)>) -> Self {
        let (status, reason, fix) = match outcome {
            Ok(reason) => ("pass", reason, String::new()),
            Err((reason, fix)) => ("fail", reason, fix),
        };
        Self {
            group: group.to_owned(),
            name: name.to_owned(),
            status,
            reason,
            fix,
        }
    }

    pub fn info(group: &str, name: &str, reason: String, fix: &str) -> Self {
        Self {
            status: "info",
            fix: fix.to_owned(),
            ..Self::new(group, name, Ok(reason))
        }
    }
}

#[derive(Clone)]
pub struct Shell {
    db: Db,
    url: Arc<str>,
    pending: Held<Pending>,
    codes: Held<oauth::Code>,
    hooks: Arc<Vec<PathBuf>>,
    logins: Arc<Limiter>,
    live: tokio::sync::broadcast::Sender<(i64, String)>,
    events: tokio::sync::broadcast::Sender<Value>,
}

type Held<T> = Arc<Mutex<HashMap<String, (T, i64)>>>;

const PENDING_TTL: i64 = 300;

fn hold<T>(map: &Mutex<HashMap<String, (T, i64)>>, value: T) -> String {
    let key = secret();
    let now = now();
    let mut map = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.retain(|_, (_, expires)| *expires > now);
    map.insert(key.clone(), (value, now + PENDING_TTL));
    key
}

fn take<T>(map: &Mutex<HashMap<String, (T, i64)>>, key: &str) -> Option<T> {
    let (value, expires) = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(key)?;
    (expires > now()).then_some(value)
}
const HOOK_TIMEOUT: Duration = Duration::from_secs(120);

impl Shell {
    pub fn open(data: &Path, url: &str, hooks: Vec<PathBuf>) -> Result<Self, String> {
        let url = url.trim_end_matches('/');
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(format!(
                "the url must start with http:// or https://: {url}"
            ));
        }
        let db = Db::open(&data.join("chi.db"), include_str!("schema.sql"))
            .map_err(|e| e.to_string())?;
        {
            let conn = db.0.lock().expect("nothing else holds the connection yet");
            add_column(&conn, "repos", "kind", "TEXT NOT NULL DEFAULT ''")
                .map_err(|e| e.to_string())?;
            add_column(&conn, "repos", "pipeline", "TEXT NOT NULL DEFAULT ''")
                .map_err(|e| e.to_string())?;
            add_column(&conn, "users", "kind", "TEXT NOT NULL DEFAULT 'human'")
                .map_err(|e| e.to_string())?;
        }
        Ok(Self {
            db,
            url: url.into(),
            pending: Arc::default(),
            codes: Arc::default(),
            hooks: Arc::new(hooks),
            logins: Arc::new(Limiter::new(0.05, 10.0)),
            live: tokio::sync::broadcast::channel(256).0,
            events: tokio::sync::broadcast::channel(256).0,
        })
    }

    pub fn hooks(&self) -> &[PathBuf] {
        &self.hooks
    }

    pub fn publish(&self, org_id: i64, topic: &str) {
        let _ = self.live.send((org_id, topic.to_owned()));
    }

    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<(i64, String)> {
        self.live.subscribe()
    }

    pub fn events(&self) -> tokio::sync::broadcast::Receiver<Value> {
        self.events.subscribe()
    }

    pub async fn agent(&self, name: &str) -> Result<i64, Failure> {
        let email = format!("{name}@agents");
        self.db
            .call(move |conn| store::ensure_user(conn, &email, "agent"))
            .await
    }

    pub async fn ensure_user(&self, email: &str) -> Result<i64, Failure> {
        let email = email.trim().to_lowercase();
        self.db
            .call(move |conn| store::ensure_user(conn, &email, "human"))
            .await
    }

    pub async fn people(&self, org_id: i64) -> Result<Vec<Person>, Failure> {
        self.db.call(move |conn| store::people(conn, org_id)).await
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.url)
    }

    fn hold(&self, pending: Pending) -> String {
        hold(&self.pending, pending)
    }

    fn take(&self, key: &str) -> Option<Pending> {
        take(&self.pending, key)
    }

    pub async fn repos(&self, org_id: i64) -> Result<Vec<Repo>, Failure> {
        self.db.call(move |conn| store::repos(conn, org_id)).await
    }

    pub async fn repo(&self, org_id: i64, id: i64) -> Result<Option<Repo>, Failure> {
        Ok(self
            .repos(org_id)
            .await?
            .into_iter()
            .find(|repo| repo.id == id))
    }

    pub async fn all_repos(&self) -> Result<Vec<Repo>, Failure> {
        self.db.call(|conn| store::all_repos(conn)).await
    }

    pub async fn repos_by_url(&self, url: &str) -> Result<Vec<Repo>, Failure> {
        let wanted = same_repo(url);
        Ok(self
            .all_repos()
            .await?
            .into_iter()
            .filter(|repo| same_repo(&repo.url) == wanted)
            .collect())
    }

    pub async fn repo_by_token(&self, token: &str) -> Result<Option<Repo>, Failure> {
        let hash = sha256_hex(token.as_bytes());
        self.db
            .call(move |conn| store::repo_by_token(conn, &hash))
            .await
    }

    pub async fn run_token(&self, repo_id: i64, ttl: i64) -> Result<String, Failure> {
        let token = secret();
        let hash = sha256_hex(token.as_bytes());
        self.db
            .call(move |conn| {
                conn.execute("DELETE FROM run_tokens WHERE expires_at <= ?1", [now()])?;
                conn.execute(
                    "INSERT INTO run_tokens (token_hash, repo_id, expires_at) VALUES (?1, ?2, ?3)",
                    (hash, repo_id, now() + ttl),
                )
            })
            .await?;
        Ok(token)
    }

    pub async fn revoke_run_token(&self, token: &str) -> Result<(), Failure> {
        let hash = sha256_hex(token.as_bytes());
        self.db
            .call(move |conn| conn.execute("DELETE FROM run_tokens WHERE token_hash = ?1", [hash]))
            .await
            .map(drop)
    }

    pub async fn org_address(&self, org_id: i64) -> Result<Option<(String, String)>, Failure> {
        let org = self.db.call(move |conn| store::org(conn, org_id)).await?;
        Ok(org.map(|org| {
            let home = self.url(&format!("/{}", org.slug));
            (org.slug, home)
        }))
    }

    pub async fn bootstrap(&self) -> Result<(), Failure> {
        let token = secret();
        let hash = sha256_hex(token.as_bytes());
        let needed = self
            .db
            .call(move |conn| {
                if store::has_admin(conn)? {
                    return Ok(false);
                }
                conn.execute("DELETE FROM invites WHERE org_id IS NULL", [])?;
                store::create_invite(conn, &hash, None, Role::Owner, now() + 86_400)?;
                Ok(true)
            })
            .await?;
        if needed {
            println!(
                "no suite admin yet, create one at: {}",
                self.url(&format!("/invite/{token}"))
            );
        }
        Ok(())
    }

    pub async fn pins(&self, ctx: &Ctx) -> Result<Vec<Pin>, Failure> {
        let (org_id, user_id) = (ctx.org_id, ctx.user_id);
        self.db
            .call(move |conn| store::pins(conn, user_id, org_id))
            .await
    }

    pub async fn run_hooks(&self, event: &Value) -> Vec<HookResult> {
        let _ = self.events.send(event.clone());
        let payload = event.to_string();
        let mut results = Vec::new();
        for hook in self.hooks.iter() {
            let name = hook
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let outcome = tokio::time::timeout(HOOK_TIMEOUT, run_hook(hook, &payload)).await;
            let (ok, output) = match outcome {
                Ok(Ok((ok, output))) => (ok, output),
                Ok(Err(error)) => (false, error.to_string()),
                Err(_) => (false, "timed out".to_owned()),
            };
            if !ok {
                eprintln!("hook {name} failed: {output}");
            }
            results.push(HookResult {
                hook: name,
                ok,
                output,
            });
        }
        results
    }
}

pub fn same_repo(url: &str) -> String {
    let url = url.trim().to_lowercase();
    let url = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
    let url = url
        .strip_prefix("git@")
        .map_or_else(|| url.to_owned(), |rest| rest.replacen(':', "/", 1));
    let url = url.rsplit_once('@').map_or(url.as_str(), |(_, host)| host);
    url.trim_end_matches('/')
        .trim_end_matches(".git")
        .trim_end_matches('/')
        .to_owned()
}

pub fn add_column(
    conn: &Connection,
    table: &str,
    column: &str,
    declaration: &str,
) -> rusqlite::Result<()> {
    let present: bool = conn.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name = ?1)"),
        [column],
        |row| row.get(0),
    )?;
    if !present {
        conn.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {declaration}"),
            [],
        )?;
    }
    Ok(())
}

pub fn when(ts: i64) -> maud::Markup {
    let exact = utc(ts);
    maud::html! { time datetime=(exact.replacen(' ', "T", 1)) title=(exact) { (ago(ts)) } }
}

/// A date as "Dec 31", with the year when it isn't this one. Anything that isn't a date comes back as it is.
pub fn day(date: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = date.get(..10).unwrap_or("").split('-');
    let (Some(year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next()) else {
        return date.to_owned();
    };
    let Some(month) = month
        .parse::<usize>()
        .ok()
        .and_then(|n| MONTHS.get(n.wrapping_sub(1)))
    else {
        return date.to_owned();
    };
    let day = day.trim_start_matches('0');
    if utc(now()).starts_with(year) {
        format!("{month} {day}")
    } else {
        format!("{month} {day}, {year}")
    }
}

pub fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::from(if n < 0 { "-" } else { "" });
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn took(secs: i64) -> String {
    match secs.max(0) {
        secs @ 0..60 => format!("{secs}s"),
        secs @ 60..3600 => format!("{}m {}s", secs / 60, secs % 60),
        secs => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
    }
}

pub fn ago(ts: i64) -> String {
    match (now() - ts).max(0) {
        secs @ 0..60 => format!("{secs}s ago"),
        secs @ 60..3600 => format!("{}m ago", secs / 60),
        secs @ 3600..86_400 => format!("{}h ago", secs / 3600),
        secs => format!("{}d ago", secs / 86_400),
    }
}

async fn run_hook(hook: &Path, payload: &str) -> std::io::Result<(bool, String)> {
    let mut child = tokio::process::Command::new(hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(payload.as_bytes()).await?;
    }
    let output = child.wait_with_output().await?;
    let text = if output.status.success() {
        output.stdout
    } else {
        output.stderr
    };
    let text: String = String::from_utf8_lossy(&text)
        .trim()
        .chars()
        .take(500)
        .collect();
    Ok((output.status.success(), text))
}

pub fn set_password(data: &Path, email: &str, password: &str) -> Result<(), String> {
    if password.len() < web::MIN_PASSWORD {
        return Err(format!(
            "the password needs {}+ characters",
            web::MIN_PASSWORD
        ));
    }
    let email = email.trim().to_lowercase();
    let hash = web::hash_password(password).map_err(|failure| failure.1)?;
    let conn = Connection::open(data.join("chi.db")).map_err(|e| e.to_string())?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    let changed = conn
        .execute(
            "UPDATE users SET password_hash = ?1 WHERE email = ?2",
            (&hash, &email),
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err(format!("no user {email}"));
    }
    for table in ["sessions", "grants"] {
        conn.execute(
            &format!("DELETE FROM {table} WHERE user_id = (SELECT id FROM users WHERE email = ?1)"),
            [&email],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_password_replaces_the_hash_and_ends_sessions() {
        let data = std::env::temp_dir().join(format!("chi-passwd-{}", secret()));
        std::fs::create_dir_all(&data).unwrap();
        let conn = Connection::open(data.join("chi.db")).unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        conn.execute("INSERT INTO users (id, email, password_hash, created_at) VALUES (1, 'a@b.c', 'old', 0)", []).unwrap();
        conn.execute(
            "INSERT INTO sessions (token_hash, user_id, expires_at) VALUES ('t', 1, 9999999999)",
            [],
        )
        .unwrap();

        assert!(set_password(&data, "a@b.c", "short").is_err());
        assert!(set_password(&data, "nobody@b.c", "long enough password").is_err());
        set_password(&data, " A@B.c ", "long enough password").unwrap();

        let hash: String = conn
            .query_row("SELECT password_hash FROM users WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(web::password_matches("long enough password", &hash));
        let sessions: i64 = conn
            .query_row("SELECT count(*) FROM sessions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(sessions, 0);
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn days_and_durations_read_short() {
        assert_eq!(
            [0, 999, 1000, -1_234_567].map(thousands),
            ["0", "999", "1,000", "-1,234,567"]
        );
        let year = utc(now())[..4].to_owned();
        assert_eq!(day(&format!("{year}-03-07")), "Mar 7");
        assert_eq!(day("1999-12-31 10:00Z"), "Dec 31, 1999");
        assert_eq!(day("someday"), "someday");
        assert_eq!(
            (took(59), took(61), took(3720)),
            ("59s".to_owned(), "1m 1s".to_owned(), "1h 2m".to_owned())
        );
    }

    #[test]
    fn a_column_is_added_to_an_old_database_once() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE repos (id INTEGER PRIMARY KEY, name TEXT NOT NULL); INSERT INTO repos VALUES (1, 'a');").unwrap();
        add_column(&conn, "repos", "kind", "TEXT NOT NULL DEFAULT ''").unwrap();
        add_column(&conn, "repos", "kind", "TEXT NOT NULL DEFAULT ''").unwrap();
        let kind: String = conn
            .query_row("SELECT kind FROM repos", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kind, "");
    }

    #[test]
    fn repo_urls_compare_however_spelled() {
        let want = "github.com/a/b";
        for url in [
            "https://github.com/a/b.git",
            "git@github.com:a/b",
            "github.com/A/B/",
            "https://token@github.com/a/b",
        ] {
            assert_eq!(same_repo(url), want, "{url}");
        }
    }

    #[test]
    fn ago_picks_the_largest_unit() {
        assert_eq!(ago(now() - 5), "5s ago");
        assert_eq!(ago(now() - 150), "2m ago");
        assert_eq!(ago(now() - 2 * 86_400), "2d ago");
    }

    #[test]
    fn utc_formats_known_instants() {
        assert_eq!(utc(0), "1970-01-01 00:00Z");
        assert_eq!(utc(1_794_580_440), "2026-11-13 14:34Z");
    }

    #[test]
    fn limiter_spends_the_burst_then_refills_over_time() {
        let limiter = Limiter::new(1.0, 2.0);
        assert!(limiter.allow_at("a", 100));
        assert!(limiter.allow_at("a", 100));
        assert!(!limiter.allow_at("a", 100));
        assert!(limiter.allow_at("b", 100));
        assert!(limiter.allow_at("a", 101));
        assert!(!limiter.allow_at("a", 101));
    }

    #[test]
    fn roles_order_by_power() {
        assert!(Role::Owner > Role::Maintainer && Role::Maintainer > Role::Viewer);
        assert_eq!(
            Role::parse(Role::Maintainer.as_str()),
            Some(Role::Maintainer)
        );
        assert_eq!(Role::parse("admin"), None);
    }
}
