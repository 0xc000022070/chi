use std::{
    collections::BTreeMap,
    io,
    os::unix::{ffi::OsStringExt, fs::PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::{Value, json};

const MAX_CHANGES: usize = 500;
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const LINK: &str = "120000";

pub(crate) struct Change {
    pub path: String,
    pub mode: &'static str,
    pub content: Option<Vec<u8>>,
}

type Entry = (&'static str, PathBuf, u64);

fn mode(meta: &std::fs::Metadata) -> Option<&'static str> {
    match meta.permissions().mode() {
        _ if meta.file_type().is_symlink() => Some(LINK),
        _ if !meta.is_file() => None,
        mode if mode & 0o111 != 0 => Some("100755"),
        _ => Some("100644"),
    }
}

fn files(root: &Path) -> io::Result<BTreeMap<String, Entry>> {
    let (mut found, mut dirs) = (BTreeMap::new(), vec![String::new()]);
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(root.join(&dir))? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| io::Error::other("a file name is not UTF-8"))?;
            let path = if dir.is_empty() {
                name
            } else {
                format!("{dir}/{name}")
            };
            let meta = std::fs::symlink_metadata(entry.path())?;
            if meta.is_dir() && path != ".git" {
                dirs.push(path);
            } else if let Some(mode) = mode(&meta).filter(|_| path != ".git") {
                found.insert(path, (mode, entry.path(), meta.len()));
            }
        }
    }
    Ok(found)
}

fn content(mode: &str, path: &Path) -> io::Result<Vec<u8>> {
    if mode == LINK {
        Ok(std::fs::read_link(path)?.into_os_string().into_vec())
    } else {
        std::fs::read(path)
    }
}

fn ignored(work: &Path) -> io::Result<Vec<String>> {
    let git = work.with_extension(format!("git-{}", shell::secret()));
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("--git-dir")
            .arg(&git)
            .arg("--work-tree")
            .arg(work)
            .args(args)
            .output()
    };
    let listed = run(&["init", "-q"]).and_then(|_| {
        run(&[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ])
    });
    let _ = std::fs::remove_dir_all(&git);
    let listed = listed?;
    if !listed.status.success() {
        return Err(io::Error::other("git ls-files failed"));
    }
    Ok(listed
        .stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect())
}

/// Gitignored paths the agent's checkout has and the commit does not, such as `node_modules`.
pub(crate) fn untracked(source: &Path, work: &Path) -> io::Result<Vec<String>> {
    let mut ignored = ignored(work)?;
    ignored.retain(|path| {
        source
            .join(path.trim_end_matches('/'))
            .symlink_metadata()
            .is_err()
    });
    Ok(ignored)
}

fn drop_ignored(
    work: &Path,
    before: &BTreeMap<String, Entry>,
    after: &mut BTreeMap<String, Entry>,
) -> io::Result<()> {
    let ignored = ignored(work)?;
    after.retain(|path, _| {
        before.contains_key(path)
            || !ignored
                .iter()
                .any(|i| path == i || (i.ends_with('/') && path.starts_with(i.as_str())))
    });
    Ok(())
}

pub(crate) fn changes(source: &Path, work: &Path) -> io::Result<Vec<Change>> {
    let (before, mut after) = (files(source)?, files(work)?);
    drop_ignored(work, &before, &mut after)?;
    let (mut changes, mut bytes) = (Vec::new(), 0);
    for (path, (mode, file, len)) in &after {
        let same = match before.get(path) {
            Some((old_mode, old, old_len)) if old_mode == mode && old_len == len => {
                content(mode, old)? == content(mode, file)?
            }
            _ => false,
        };
        if !same {
            bytes += len;
            if bytes > MAX_BYTES {
                return Err(io::Error::other("the changes are over 64 MiB"));
            }
            let content = Some(content(mode, file)?);
            changes.push(Change {
                path: path.clone(),
                mode,
                content,
            });
        }
    }
    for (path, (mode, _, _)) in before.iter().filter(|(path, _)| !after.contains_key(*path)) {
        changes.push(Change {
            path: path.clone(),
            mode,
            content: None,
        });
    }
    if changes.len() > MAX_CHANGES {
        return Err(io::Error::other(format!(
            "more than {MAX_CHANGES} files changed"
        )));
    }
    Ok(changes)
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, byte)| n | u32::from(*byte) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                char::from(LETTERS[(n >> (18 - 6 * i) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

pub(crate) struct Pr {
    pub slug: String,
    pub token: String,
    pub branch: String,
    pub base: String,
    pub commit: String,
    pub title: String,
    pub body: String,
    pub changes: Vec<Change>,
}

type Answer = Result<Value, (u16, String)>;

struct Hub {
    agent: ureq::Agent,
    token: String,
    root: String,
}

impl Hub {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Answer {
        let request = self
            .agent
            .request(method, &format!("{}{path}", self.root))
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Accept", "application/vnd.github+json");
        let response = match body {
            Some(body) => request.send_json(body),
            None => request.call(),
        };
        match response {
            Ok(response) => response.into_json().map_err(|e| (0, e.to_string())),
            Err(ureq::Error::Status(code, response)) => {
                let text = response
                    .into_string()
                    .unwrap_or_default()
                    .replace('\n', " ");
                let text: String = text.chars().take(300).collect();
                Err((
                    code,
                    format!("GitHub answered {code} to {method} {path}: {text}"),
                ))
            }
            Err(error) => Err((0, format!("{method} {path}: {error}"))),
        }
    }

    fn entry(&self, change: &Change) -> Answer {
        let sha = match &change.content {
            Some(bytes) => {
                let blob = json!({ "content": base64(bytes), "encoding": "base64" });
                self.call("POST", "/git/blobs", Some(&blob))?["sha"].clone()
            }
            None => Value::Null,
        };
        Ok(json!({ "path": change.path, "mode": change.mode, "type": "blob", "sha": sha }))
    }

    fn point(&self, branch: &str, sha: &Value) -> Answer {
        let made = json!({ "ref": format!("refs/heads/{branch}"), "sha": sha });
        match self.call("POST", "/git/refs", Some(&made)) {
            Err((422, _)) => {
                let moved = json!({ "sha": sha, "force": true });
                self.call("PATCH", &format!("/git/refs/heads/{branch}"), Some(&moved))
            }
            done => done,
        }
    }

    fn pull(&self, pr: &Pr, base: &str) -> Answer {
        let asked = json!({ "title": pr.title, "head": pr.branch, "base": base, "body": pr.body });
        match self.call("POST", "/pulls", Some(&asked)) {
            Err((422, _)) => {
                let owner = pr.slug.split('/').next().unwrap_or("");
                let open = format!("/pulls?state=open&head={owner}:{}", pr.branch);
                Ok(self.call("GET", &open, None)?[0].clone())
            }
            made => made,
        }
    }
}

pub(crate) fn open(pr: &Pr) -> Result<String, String> {
    let hub = Hub {
        agent: ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(60))
            .user_agent("chi")
            .build(),
        token: pr.token.clone(),
        root: format!("https://api.github.com/repos/{}", pr.slug),
    };
    let fail = |(_, message): (u16, String)| message;
    let default = hub.call("GET", "", None).map_err(fail)?["default_branch"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    if default.is_empty() || pr.branch == default {
        return Err(format!(
            "refusing to push {} to the default branch",
            pr.branch
        ));
    }
    let base = if pr.base.is_empty() {
        &default
    } else {
        &pr.base
    };
    let tree = hub
        .call("GET", &format!("/git/commits/{}", pr.commit), None)
        .map_err(fail)?["tree"]["sha"]
        .clone();
    let entries = pr
        .changes
        .iter()
        .map(|change| hub.entry(change))
        .collect::<Result<Vec<_>, _>>()
        .map_err(fail)?;
    let tree = json!({ "base_tree": tree, "tree": entries });
    let tree = hub.call("POST", "/git/trees", Some(&tree)).map_err(fail)?["sha"].clone();
    let commit = json!({ "message": pr.title, "tree": tree, "parents": [pr.commit] });
    let commit = hub
        .call("POST", "/git/commits", Some(&commit))
        .map_err(fail)?["sha"]
        .clone();
    hub.point(&pr.branch, &commit).map_err(fail)?;
    hub.pull(pr, base).map_err(fail)?["html_url"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "GitHub returned no pull request url".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_list_edits_new_files_modes_links_and_deletions_but_never_git_or_ignored() {
        let dir = std::env::temp_dir().join(format!("chi-changes-{}", shell::secret()));
        let (source, work) = (dir.join("source"), dir.join("work"));
        for root in [&source, &work] {
            std::fs::create_dir_all(root.join("src")).unwrap();
            std::fs::write(root.join("same.txt"), "same").unwrap();
            std::fs::write(root.join("src/run.sh"), "echo").unwrap();
            std::fs::write(root.join(".gitignore"), "node_modules/\ndist/\n*.log\n").unwrap();
        }
        std::fs::create_dir_all(work.join("node_modules/pkg")).unwrap();
        std::fs::write(work.join("node_modules/pkg/index.js"), "x").unwrap();
        for root in [&source, &work] {
            std::fs::create_dir_all(root.join("dist")).unwrap();
            std::fs::write(root.join("dist/kept.js"), "x").unwrap();
        }
        std::fs::write(work.join("a[1].log"), "x").unwrap();
        assert_eq!(
            untracked(&source, &work).unwrap(),
            ["a[1].log", "node_modules/"]
        );
        std::fs::write(source.join("gone.txt"), "x").unwrap();
        std::fs::write(source.join("edit.txt"), "old").unwrap();
        std::fs::write(work.join("edit.txt"), "new").unwrap();
        std::fs::create_dir_all(work.join(".git")).unwrap();
        std::fs::write(work.join(".git/HEAD"), "ref").unwrap();
        std::fs::set_permissions(
            work.join("src/run.sh"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        std::os::unix::fs::symlink("same.txt", work.join("link")).unwrap();
        let fifo = std::process::Command::new("mkfifo")
            .arg(work.join("fifo"))
            .status();
        assert!(fifo.unwrap().success());
        let found: Vec<(String, &str, Option<String>)> = changes(&source, &work)
            .unwrap()
            .into_iter()
            .map(|c| {
                (
                    c.path,
                    c.mode,
                    c.content.map(|b| String::from_utf8(b).unwrap()),
                )
            })
            .collect();
        let expect = |path: &str, mode, content: Option<&str>| {
            (path.to_owned(), mode, content.map(str::to_owned))
        };
        assert_eq!(
            found,
            [
                expect("edit.txt", "100644", Some("new")),
                expect("link", "120000", Some("same.txt")),
                expect("src/run.sh", "100755", Some("echo")),
                expect("gone.txt", "100644", None),
            ]
        );
        assert!(changes(&source, &source).unwrap().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn base64_matches_rfc_4648_vectors() {
        let vectors = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ];
        for (plain, encoded) in vectors {
            assert_eq!(base64(plain.as_bytes()), encoded);
        }
    }
}
