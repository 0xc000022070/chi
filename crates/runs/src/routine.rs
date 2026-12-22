use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use shell::Repo;
use tokio::{process::Command, sync::oneshot};

use crate::{Run, Runs, github, plain, recipe, source, text};

const SKILLS: [&str; 3] = [".claude/skills", "skills", ".agents/skills"];
const MAX_DIFF: usize = 200 * 1024;
const OUTPUTS: [&str; 4] = ["pr", "issue", "note", "ntfy"];

pub struct Filing {
    pub org_id: i64,
    pub title: String,
    pub body: String,
    pub done: oneshot::Sender<Result<String, String>>,
}

pub(crate) fn agent(spec: &Value) -> &str {
    spec["agent"].as_str().unwrap_or("codex")
}

pub(crate) fn output(spec: &Value) -> &str {
    spec["output"].as_str().unwrap_or("note")
}

fn recipes(spec: &Value) -> Vec<String> {
    spec["recipes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| plain(name))
        .map(str::to_owned)
        .collect()
}

fn skill(dir: &Path, name: &str) -> Result<String, String> {
    let places = SKILLS.map(|base| format!("{base}/{name}/SKILL.md"));
    places
        .iter()
        .filter(|_| plain(name))
        .find_map(|place| std::fs::read_to_string(dir.join(place)).ok())
        .ok_or_else(|| format!("no skill {name:?} in {}", places.join(", ")))
}

fn before(spec: &Value) -> Option<&str> {
    spec["before"].as_str().filter(|sha| {
        sha.len() == 40
            && sha.bytes().all(|b| b.is_ascii_hexdigit())
            && sha.bytes().any(|b| b != b'0')
    })
}

fn push(changes: &builds::Changes, head: &str) -> String {
    let range = if changes.base.is_empty() {
        format!("The push names no earlier commit, so this is {head} alone.")
    } else {
        format!("The pushed range is {}..{head}.", changes.base)
    };
    let commits: String = changes
        .commits
        .iter()
        .map(|each| {
            format!(
                "{} {}\n{}\n",
                text(&each["sha"]),
                text(&each["subject"]),
                text(&each["body"])
            )
        })
        .collect();
    let shown = &changes.diff[..changes.diff.floor_char_boundary(MAX_DIFF)];
    let cut = if shown.len() < changes.diff.len() {
        "\nThe diff is cut here: read the other files of the diffstat in the checkout, and name them in the report as read without their diff.\n"
    } else {
        ""
    };
    format!(
        "\n\n# The push\n\n{range} The checkout has no git history: the commits, newest first, and their combined diff are below.\n\n\
         {commits}\n{}\n{shown}{cut}",
        changes.diffstat
    )
}

fn pushed(changes: Result<builds::Changes, String>, head: &str) -> String {
    match changes {
        Ok(changes) => push(&changes, head),
        Err(error) => format!(
            "\n\n# The push\n\nchi could not read the pushed range ({error}) and the checkout has no git history. Work from the checkout alone and say so in the report.\n"
        ),
    }
}

fn prompt(run: &Run, slug: &str, spec: &Value, skill: &str) -> String {
    let allowed = recipes(spec);
    let allowed = if allowed.is_empty() {
        "none".to_owned()
    } else {
        allowed.join(", ")
    };
    let output = match output(spec) {
        "pr" => {
            "Leave your changes in the checkout and do not commit or push: chi opens a pull request with them, your report as its description, so do not describe their commit state."
        }
        "issue" => "Your report is filed as an issue: its first line is the title.",
        _ => "Your report is attached to this run.",
    };
    format!(
        "You are the chi routine {name} of {slug} at commit {commit} on branch {branch}, started by {trigger}.\n\
         The working directory is a writable checkout of that commit. Heavy work runs only through `chi-recipe <name>`, \
         which runs a recipe of this repo against your checkout on a chi builder and prints its log. Allowed recipes: {allowed}.\n\
         {output} End with a short report.\n\n{skill}",
        name = run.name,
        commit = run.commit,
        branch = run.branch,
        trigger = run.trigger,
    )
}

async fn briefing(run: &Run, slug: &str, spec: &Value, work: &Path) -> Result<String, String> {
    let skill = skill(work, text(&spec["skill"]).as_str())?;
    let prompt = prompt(run, slug, spec, &skill);
    if run.trigger != "push" {
        return Ok(prompt);
    }
    let changes = source::changes(slug, before(spec), &run.commit).await;
    Ok(prompt + &pushed(changes, &run.commit))
}

async fn command(dir: &Path, program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .kill_on_drop(true)
        .status()
        .await
        .map_err(|e| format!("{program}: {e}"))?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| format!("{program} {} failed", args.join(" ")))
}

async fn checkout(source: &Path, work: &Path) -> Result<(), String> {
    let (from, to) = (source.display().to_string(), work.display().to_string());
    let stage = work.parent().ok_or("the checkout has no parent")?;
    tokio::fs::create_dir_all(stage)
        .await
        .map_err(|e| e.to_string())?;
    command(stage, "cp", &["-R", &from, &to]).await?;
    command(stage, "chmod", &["-R", "u+w", &to]).await
}

struct Made {
    org: String,
    repo: Repo,
    slug: String,
    link: String,
    token: String,
    source: PathBuf,
    work: PathBuf,
    report: String,
}

impl Runs {
    pub(crate) async fn routine(&self, run: &Run) -> Result<String, String> {
        let spec: Value = serde_json::from_str(&run.spec).map_err(|e| e.to_string())?;
        if !OUTPUTS.contains(&output(&spec)) {
            return Err(format!(
                "output {} is not one of {}",
                output(&spec),
                OUTPUTS.join(", ")
            ));
        }
        let (repo, slug) = self.source_repo(run).await?;
        let (org, home) = self
            .shell
            .org_address(run.org_id)
            .await
            .map_err(|f| f.1)?
            .ok_or("the org is gone")?;
        let token = match output(&spec) {
            "pr" => self.github_token(&repo, &org)?,
            _ => String::new(),
        };
        let stage = self.stage.join(run.id.to_string());
        let (work, bin, socket) = (
            stage.join("work"),
            stage.join("bin"),
            stage.join("recipe.sock"),
        );
        let source = source::prefetch(&self.nix, &slug, &run.commit).await?;
        checkout(&source, &work).await?;
        let prompt = briefing(run, &slug, &spec, &work).await?;
        let listener = recipe::listen(&bin, &socket)?;
        let server = tokio::spawn(self.clone().serve_recipes(
            listener,
            run.clone(),
            work.clone(),
            recipes(&spec),
        ));
        let task = agents::Task {
            agent: agent(&spec).to_owned(),
            model: text(&spec["model"]),
            prompt,
            timeout: spec["timeout"].as_i64().unwrap_or(1800).clamp(60, 10_800),
            dir: work.clone(),
            bin,
            socket,
        };
        let report = self.agents.routine(task).await;
        server.abort();
        let report = report?;
        let _ = tokio::fs::write(self.log(run.id), &report).await;
        let link = format!("{home}/runs/{}", run.id);
        let made = Made {
            org,
            repo,
            slug,
            link,
            token,
            source,
            work,
            report,
        };
        let (kept, note) = self.deliver(run, output(&spec), made).await?;
        let id = run.id;
        self.db
            .call(move |conn| conn.execute("UPDATE runs SET output = ?2 WHERE id = ?1", (id, kept)))
            .await
            .map_err(|f| f.1)?;
        Ok(note)
    }

    fn github_token(&self, repo: &Repo, org: &str) -> Result<String, String> {
        builds::secret(
            builds::secrets_dir().as_deref(),
            repo,
            org,
            "",
            "github-token",
        )
        .and_then(|path| {
            std::fs::read_to_string(&path)
                .map(|token| token.trim().to_owned())
                .map_err(|e| format!("{}: {e}", path.display()))
        })
        .or_else(|missing| {
            std::env::var("NIX_CONFIG")
                .ok()
                .as_deref()
                .and_then(source::github_token)
                .ok_or(missing)
        })
    }

    async fn deliver(
        &self,
        run: &Run,
        output: &str,
        made: Made,
    ) -> Result<(String, String), String> {
        match output {
            "pr" => self.pull_request(run, made).await,
            "issue" => Ok((self.file_issue(run, &made).await?, String::new())),
            "ntfy" => {
                let event = json!({
                    "type": "routine.finished",
                    "org": made.org,
                    "repo": made.repo.name,
                    "routine": run.name,
                    "run": run.id,
                    "url": made.link,
                    "report": made.report,
                });
                self.shell.run_hooks(&event).await;
                Ok((made.report, String::new()))
            }
            _ => Ok((made.report, String::new())),
        }
    }

    async fn pull_request(&self, run: &Run, made: Made) -> Result<(String, String), String> {
        let (source, work) = (made.source.clone(), made.work.clone());
        let changes = tokio::task::spawn_blocking(move || github::changes(&source, &work))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("reading the checkout: {e}"))?;
        if changes.is_empty() {
            return Ok((String::new(), "no changes: no pull request".to_owned()));
        }
        let short = run.commit.get(..7).unwrap_or(&run.commit);
        let pr = github::Pr {
            slug: made.slug,
            token: made.token,
            branch: format!("chi/{}/{short}", run.name),
            base: run.branch.clone(),
            commit: run.commit.clone(),
            title: format!("{}: routine changes at {short}", run.name),
            body: format!("{}\n\n{}", made.report, made.link),
            changes,
        };
        let url = tokio::task::spawn_blocking(move || github::open(&pr))
            .await
            .map_err(|e| e.to_string())??;
        Ok((url, String::new()))
    }

    async fn file_issue(&self, run: &Run, made: &Made) -> Result<String, String> {
        let (first, rest) = made.report.split_once('\n').unwrap_or((&made.report, ""));
        let title: String = first
            .trim()
            .trim_start_matches('#')
            .trim()
            .chars()
            .take(120)
            .collect();
        let title = if title.is_empty() {
            format!("{} report", run.name)
        } else {
            title
        };
        let (done, answer) = oneshot::channel();
        let filing = Filing {
            org_id: run.org_id,
            title,
            body: format!("{}\n\n{}", rest.trim(), made.link),
            done,
        };
        self.filer
            .send(filing)
            .await
            .map_err(|_| "the tracker is not running")?;
        answer
            .await
            .map_err(|_| "the tracker dropped the issue".to_owned())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_push_prompt_carries_the_range_and_says_when_the_diff_is_cut() {
        let sha = "a".repeat(40);
        assert_eq!(before(&json!({ "before": sha })), Some(sha.as_str()));
        assert_eq!(before(&json!({ "before": "0".repeat(40) })), None);
        assert_eq!(before(&json!({ "before": null })), None);
        let mut changes = builds::Changes {
            base: sha.clone(),
            commits: vec![json!({ "sha": "b2", "subject": "fix it", "body": "why" })],
            diffstat: " a.rs | +1 -0\n".to_owned(),
            diff: "diff --git a/a.rs b/a.rs\n+x\n".to_owned(),
        };
        let whole = push(&changes, "b2");
        assert!(whole.contains(&format!("{sha}..b2")) && whole.contains("b2 fix it\nwhy\n"));
        assert!(whole.ends_with("+x\n"));
        changes.base.clear();
        changes.diff = "é".repeat(MAX_DIFF);
        let cut = push(&changes, "b2");
        assert!(cut.contains("b2 alone") && cut.contains("The diff is cut here"));
        assert!(cut.len() < MAX_DIFF + 1024);
        assert!(
            pushed(Err("404".to_owned()), "b2").contains("could not read the pushed range (404)")
        );
    }

    #[test]
    fn skills_resolve_from_claude_then_skills_then_agents_dirs() {
        let dir = std::env::temp_dir().join(format!("chi-skills-{}", shell::secret()));
        let place = |base: &str, text: &str| {
            std::fs::create_dir_all(dir.join(base).join("review")).unwrap();
            std::fs::write(dir.join(base).join("review/SKILL.md"), text).unwrap();
        };
        place(".agents/skills", "agents");
        assert_eq!(skill(&dir, "review").as_deref(), Ok("agents"));
        place("skills", "plain");
        assert_eq!(skill(&dir, "review").as_deref(), Ok("plain"));
        place(".claude/skills", "claude");
        assert_eq!(skill(&dir, "review").as_deref(), Ok("claude"));
        assert!(skill(&dir, "../review").is_err());
        assert!(
            skill(&dir, "missing")
                .unwrap_err()
                .contains(".claude/skills/missing/SKILL.md")
        );
        let spec = json!({ "recipes": ["check", "bad name"], "output": "pr" });
        assert_eq!(recipes(&spec), ["check"]);
        assert_eq!((agent(&spec), output(&json!({}))), ("codex", "note"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
