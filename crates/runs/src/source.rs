use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde_json::Value;

const NIX_TIMEOUT: Duration = Duration::from_secs(900);

async fn nix(program: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(["--extra-experimental-features", "nix-command flakes"])
        .args(["--option", "allow-import-from-derivation", "false"])
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(NIX_TIMEOUT, command.output())
        .await
        .map_err(|_| format!("nix {} timed out", args.join(" ")))?
        .map_err(|e| format!("{}: {e}", program.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(20).collect();
        return Err(format!(
            "nix {} failed:\n{}",
            args.join(" "),
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub(crate) async fn prefetch(program: &Path, slug: &str, commit: &str) -> Result<PathBuf, String> {
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("{commit:?} is not a full commit sha"));
    }
    let flake = format!("github:{slug}/{commit}");
    let text = nix(program, &["flake", "prefetch", "--json", &flake]).await?;
    let found: Value =
        serde_json::from_str(&text).map_err(|e| format!("nix flake prefetch: {e}"))?;
    found["storePath"]
        .as_str()
        .filter(|path| path.starts_with("/nix/store/") && !path.contains(".."))
        .map(PathBuf::from)
        .ok_or_else(|| format!("nix flake prefetch {flake} printed no store path"))
}

pub(crate) fn github_token(nix_config: &str) -> Option<String> {
    nix_config
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("access-tokens")?
                .trim_start()
                .strip_prefix('=')
        })
        .flat_map(str::split_whitespace)
        .find_map(|pair| pair.strip_prefix("github.com="))
        .map(str::to_owned)
}

fn last_page(link: Option<&str>) -> Option<u64> {
    let last = link?
        .split(',')
        .find(|part| part.contains("rel=\"last\""))?;
    let (_, page) = last
        .split_once("&page=")
        .or_else(|| last.split_once("?page="))?;
    page.split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// How many commits `commit` reaches, for build numbers: GitHub pages its history one
/// commit a page, so the last page number is the count.
pub(crate) async fn commit_count(slug: &str, commit: &str) -> Result<u64, String> {
    let url = format!("https://api.github.com/repos/{slug}/commits?sha={commit}&per_page=1");
    tokio::task::spawn_blocking(move || {
        let mut request = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(60))
            .user_agent("chi")
            .build()
            .get(&url);
        if let Some(token) = std::env::var("NIX_CONFIG")
            .ok()
            .as_deref()
            .and_then(github_token)
        {
            request = request.set("Authorization", &format!("Bearer {token}"));
        }
        let response = request
            .call()
            .map_err(|e| format!("counting commits: {e}"))?;
        if let Some(count) = last_page(response.header("link")) {
            return Ok(count);
        }
        let page: Vec<Value> = response
            .into_json()
            .map_err(|e| format!("counting commits: {e}"))?;
        Ok(page.len() as u64)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) async fn specs(program: &Path, source: &Path, output: &str) -> Result<Value, String> {
    let installable = format!("path:{}#{output}", source.display());
    let text = match nix(program, &["eval", "--json", &installable]).await {
        Err(error) if error.contains("does not provide attribute") => return Ok(Value::Null),
        found => found?,
    };
    serde_json::from_str(&text).map_err(|e| format!("nix eval {installable}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_github_token_and_the_commit_count_come_from_plain_text() {
        assert_eq!(
            github_token("x = y\naccess-tokens = gitlab.com=a github.com=b\n").as_deref(),
            Some("b")
        );
        assert_eq!(github_token("access-tokens = gitlab.com=a"), None);
        let link = r#"<https://api.github.com/repositories/1/commits?sha=c&per_page=1&page=2>; rel="next", <https://api.github.com/repositories/1/commits?sha=c&per_page=1&page=1234>; rel="last""#;
        assert_eq!(last_page(Some(link)), Some(1234));
        assert_eq!(last_page(None), None);
    }
}
