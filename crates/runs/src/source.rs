use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use builds::Changes;
use serde_json::Value;

const NIX_TIMEOUT: Duration = Duration::from_secs(900);
const GITHUB_FILES: usize = 300;
const MAX_CHANGES: u64 = 32 * 1024 * 1024;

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

fn github(path: &str) -> ureq::Request {
    let request = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(60))
        .user_agent("chi")
        .build()
        .get(&format!("https://api.github.com/repos/{path}"));
    match std::env::var("NIX_CONFIG")
        .ok()
        .as_deref()
        .and_then(github_token)
    {
        Some(token) => request.set("Authorization", &format!("Bearer {token}")),
        None => request,
    }
}

/// How many commits `commit` reaches, for build numbers: GitHub pages its history one
/// commit a page, so the last page number is the count.
pub(crate) async fn commit_count(slug: &str, commit: &str) -> Result<u64, String> {
    let path = format!("{slug}/commits?sha={commit}&per_page=1");
    tokio::task::spawn_blocking(move || {
        let response = github(&path)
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

pub(crate) async fn head(slug: &str, reference: &str) -> Result<String, String> {
    let (path, reference) = (format!("{slug}/commits/{reference}"), reference.to_owned());
    let sha = tokio::task::spawn_blocking(move || {
        github(&path)
            .set("Accept", "application/vnd.github.sha")
            .call()
            .map_err(|e| format!("{reference} is not a branch or commit of the repo: {e}"))?
            .into_string()
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    let sha = sha.trim();
    (sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| sha.to_owned())
        .ok_or_else(|| "GitHub answered no commit sha".to_owned())
}

fn left_out(found: &Value, files: usize) -> String {
    let listed = found["commits"].as_array().map_or(0, Vec::len);
    let total = found["total_commits"].as_u64().unwrap_or(0);
    let mut note = String::new();
    if total > listed as u64 {
        note.push_str(&format!(" (GitHub listed {listed} of {total} commits)\n"));
    }
    if files >= GITHUB_FILES {
        note.push_str(&format!(
            " (GitHub listed {files} files, its limit: there may be more)\n"
        ));
    }
    note
}

fn changes_of(base: &str, found: &Value) -> Changes {
    let commits = found["commits"]
        .as_array()
        .map_or_else(|| vec![found], |all| all.iter().rev().collect());
    let commits = commits
        .into_iter()
        .map(|each| {
            let message = each["commit"]["message"].as_str().unwrap_or("");
            let (subject, body) = message.split_once('\n').unwrap_or((message, ""));
            serde_json::json!({
                "sha": each["sha"],
                "author": each["commit"]["author"]["name"],
                "date": each["commit"]["author"]["date"],
                "subject": subject,
                "body": body.trim(),
            })
        })
        .collect();
    let files = found["files"].as_array().map_or(&[][..], Vec::as_slice);
    let (mut diffstat, mut diff) = (String::new(), String::new());
    for file in files {
        let name = file["filename"].as_str().unwrap_or("?");
        diffstat.push_str(&format!(
            " {name} | +{} -{}\n",
            file["additions"], file["deletions"]
        ));
        let patch = file["patch"]
            .as_str()
            .unwrap_or("(binary or too large, no patch)");
        diff.push_str(&format!("diff --git a/{name} b/{name}\n{patch}\n"));
    }
    diffstat.push_str(&left_out(found, files.len()));
    Changes {
        base: base.to_owned(),
        commits,
        diffstat,
        diff,
    }
}

/// The commits, diffstat and diff since `base`, or of `head` alone without one.
pub(crate) async fn changes(slug: &str, base: Option<&str>, head: &str) -> Result<Changes, String> {
    let path = match base {
        Some(base) => format!("{slug}/compare/{base}...{head}"),
        None => format!("{slug}/commits/{head}"),
    };
    let base = base.unwrap_or("").to_owned();
    tokio::task::spawn_blocking(move || {
        let response = github(&path)
            .call()
            .map_err(|e| format!("reading the changes: {e}"))?;
        let found: Value =
            serde_json::from_reader(std::io::Read::take(response.into_reader(), MAX_CHANGES))
                .map_err(|e| format!("reading the changes: {e}"))?;
        Ok(changes_of(&base, &found))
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

    #[test]
    fn github_changes_read_newest_first_with_a_diff_per_file() {
        let commit = |sha: &str, message: &str| serde_json::json!({ "sha": sha, "commit": { "message": message, "author": { "name": "Ana", "date": "2026-01-01T00:00:00Z" } } });
        let compare = serde_json::json!({
            "commits": [commit("a1", "first"), commit("b2", "fix CHI-1\n\nFixes CHI-1\n")],
            "files": [
                { "filename": "src/a.rs", "additions": 3, "deletions": 1, "patch": "@@ -1 +1 @@" },
                { "filename": "logo.png", "additions": 0, "deletions": 0 },
            ],
        });
        let changes = changes_of("base", &compare);
        assert_eq!(changes.base, "base");
        assert_eq!(changes.commits[0]["sha"], "b2");
        assert_eq!(changes.commits[0]["subject"], "fix CHI-1");
        assert_eq!(changes.commits[0]["body"], "Fixes CHI-1");
        assert_eq!(changes.diffstat, " src/a.rs | +3 -1\n logo.png | +0 -0\n");
        assert!(
            changes
                .diff
                .starts_with("diff --git a/src/a.rs b/src/a.rs\n@@ -1 +1 @@\n")
        );
        let file = serde_json::json!({ "filename": "f", "additions": 1, "deletions": 0 });
        let capped = serde_json::json!({
            "total_commits": 251,
            "commits": [commit("a1", "first")],
            "files": vec![file; GITHUB_FILES],
        });
        let stat = changes_of("base", &capped).diffstat;
        assert!(stat.contains("1 of 251 commits") && stat.contains("300 files, its limit"));
        let single = changes_of("", &commit("c3", "only"));
        assert_eq!(
            (single.commits.len(), single.commits[0]["subject"].as_str()),
            (1, Some("only"))
        );
    }
}
