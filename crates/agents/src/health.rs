use std::path::{Path, PathBuf};

use rusqlite::OptionalExtension;
use serde_json::Value;
use shell::{day, now, utc};

use crate::Agents;

pub const OPENAI: &str = r#"<svg class="openai" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z"/></svg>"#;
const SOON: i64 = 7 * 86_400;
const REJECTED: [&str; 7] = ["401", "unauthorized", "not logged in", "log in", "login", "refresh token", "token expired"];

pub struct Health {
    pub level: &'static str,
    pub title: String,
    pub detail: String,
}

fn health(level: &'static str, title: &str, detail: String) -> Health {
    Health { level, title: title.to_owned(), detail }
}

fn installed(cli: &Path) -> bool {
    if cli.components().count() > 1 {
        return cli.is_file();
    }
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(cli).is_file()))
}

/// Where the codex CLI keeps its login: the sandbox drops CODEX_HOME, so always `$HOME/.codex`.
fn auth_file() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex/auth.json"))
}

fn base64url(text: &str) -> Option<Vec<u8>> {
    let mut bits = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut held) = (0u32, 0);
    for byte in text.trim_end_matches('=').bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        acc = acc << 6 | u32::from(value);
        held += 6;
        if held >= 8 {
            held -= 8;
            bits.push((acc >> held) as u8);
        }
    }
    Some(bits)
}

fn claims(jwt: &str) -> Value {
    jwt.split('.')
        .nth(1)
        .and_then(base64url)
        .and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or_default()
}

fn account(auth: &Value) -> String {
    let id = claims(auth["tokens"]["id_token"].as_str().unwrap_or(""));
    let plan = id["https://api.openai.com/auth"]["chatgpt_plan_type"].as_str().filter(|plan| !plan.is_empty()).map(|plan| {
        let mut plan = plan.to_owned();
        plan[..1].make_ascii_uppercase();
        format!("{plan} plan")
    });
    [id["email"].as_str().map(str::to_owned), plan].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn access_key(who: &str, exp: i64, at: i64) -> Health {
    let until = day(&utc(exp)[..10]);
    if exp <= at {
        return health("bad", "Codex access key expired", format!("{who}It stopped working on {until}. Add a new one."));
    }
    if exp - at >= SOON {
        return health("ok", "Codex connected with an access key", format!("{who}Valid until {until}."));
    }
    let days = (exp - at + 86_399) / 86_400;
    health("warn", &format!("Codex access key expires in {days} day{}", if days == 1 { "" } else { "s" }), format!("{who}Add a new one before {until}."))
}

fn status(auth: &Value, at: i64, rejected: bool) -> Health {
    let (how, token) = match auth["auth_mode"].as_str() {
        Some("personalAccessToken") => ("access key", auth["personal_access_token"].as_str()),
        Some("apikey") => ("API key", None),
        _ if auth["tokens"].is_object() => ("ChatGPT", auth["tokens"]["access_token"].as_str()),
        _ if auth["OPENAI_API_KEY"].is_string() => ("API key", None),
        _ => return health("bad", "Codex isn't connected", "Add an access key so agents can run.".to_owned()),
    };
    if rejected {
        return health("bad", "Codex sign-in was rejected", format!("The last job could not authenticate with its {how}. Add a new access key."));
    }
    let token = token.map(claims).unwrap_or_default();
    let expires = token["exp"].as_i64();
    let who = account(auth);
    let who = if who.is_empty() { String::new() } else { format!("{who} · ") };
    let until = |at: i64| day(&utc(at)[..10]);
    match (how, expires) {
        ("access key", Some(exp)) => access_key(&who, exp, at),
        ("ChatGPT", _) => {
            let renewed = token["iat"].as_i64().map_or(String::new(), |iat| format!(" Last renewed {}.", until(iat)));
            health("ok", "Codex connected with ChatGPT", format!("{who}The session renews itself while jobs run.{renewed}"))
        }
        ("API key", _) => health("ok", "Codex connected with an API key", "Jobs bill the API key, not a ChatGPT plan.".to_owned()),
        _ => health("ok", &format!("Codex connected with an {how}"), format!("{who}No expiry date on record.")),
    }
}

impl Agents {
    /// What blocks codex from running jobs, read from its login file and the last job it ran.
    pub async fn health(&self) -> Health {
        let cli = self.cli("codex");
        if !installed(&cli) {
            return health("bad", "Codex isn't installed", format!("chi can't find {}. Add codex to services.chi.agents or set CHI_CODEX.", cli.display()));
        }
        let file = auth_file();
        let read = file.as_deref().and_then(|file| Some((std::fs::read(file).ok()?, std::fs::metadata(file).and_then(|meta| meta.modified()).ok()?)));
        let Some((auth, changed)) = read.and_then(|(bytes, changed)| Some((serde_json::from_slice::<Value>(&bytes).ok()?, changed))) else {
            return health("bad", "Codex isn't connected", "Add an access key so agents can run.".to_owned());
        };
        let since = changed.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let last = self
            .db
            .call(move |conn| {
                conn.query_row(
                    "SELECT error FROM jobs WHERE agent = 'codex' AND status IN ('done', 'failed') AND finished_at > ?1 ORDER BY finished_at DESC LIMIT 1",
                    [since],
                    |row| row.get::<_, String>(0),
                )
                .optional()
            })
            .await
            .ok()
            .flatten()
            .unwrap_or_default()
            .to_lowercase();
        status(&auth, now(), REJECTED.iter().any(|word| last.contains(word)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn jwt(claims: &Value) -> String {
        const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let bytes = claims.to_string().into_bytes();
        let body: String = bytes
            .chunks(3)
            .flat_map(|chunk| {
                let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
                (0..=chunk.len()).map(move |i| ABC[(n >> (18 - 6 * i) & 63) as usize] as char)
            })
            .collect();
        format!("h.{body}.s")
    }

    #[test]
    fn the_login_file_tells_connection_account_and_expiry() {
        let day = 86_400;
        assert_eq!(status(&json!({}), 0, false).title, "Codex isn't connected");
        let key = |exp: i64| json!({ "auth_mode": "personalAccessToken", "personal_access_token": jwt(&json!({ "exp": exp })) });
        assert_eq!(status(&key(10 * day), 0, false).level, "ok");
        let soon = status(&key(3 * day - 5), 0, false);
        assert_eq!((soon.level, soon.title.as_str()), ("warn", "Codex access key expires in 3 days"));
        assert_eq!(status(&key(day), 2 * day, false).title, "Codex access key expired");
        let chatgpt = json!({ "tokens": {
            "id_token": jwt(&json!({ "email": "a@b.c", "https://api.openai.com/auth": { "chatgpt_plan_type": "plus" } })),
            "access_token": jwt(&json!({ "exp": 1, "iat": 0 })),
        } });
        let signed = status(&chatgpt, 5 * day, false);
        assert_eq!((signed.level, signed.detail.starts_with("a@b.c · Plus plan · ")), ("ok", true));
        assert_eq!(status(&chatgpt, 0, true).level, "bad");
        assert_eq!(status(&json!({ "OPENAI_API_KEY": "sk" }), 0, false).title, "Codex connected with an API key");
    }
}
