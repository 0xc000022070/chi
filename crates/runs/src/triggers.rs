use std::time::Duration;

use serde_json::{Value, json};
use shell::{Failure, Repo, now};
use tokio::sync::broadcast::error::RecvError;

use crate::{Queued, Runs, plain, source, text};

pub const USER: &str = "routine";

struct Stored {
    repo_id: i64,
    org_id: i64,
    name: String,
    spec: Value,
    commit: String,
    branch: String,
    fired_at: i64,
}

fn named(specs: &Value) -> impl Iterator<Item = (&String, &Value)> {
    specs
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, _)| plain(name))
}

fn wants(spec: &Value, trigger: &str, event: &Value) -> bool {
    let on = &spec["on"];
    let pipeline = on["pipeline"]
        .as_str()
        .is_none_or(|pipeline| event["pipeline"] == pipeline);
    let ours = event["branch"]
        .as_str()
        .is_some_and(|branch| branch.starts_with("chi/"));
    on["event"] == trigger && pipeline && !ours && event["env"] != "production"
}

fn field(spec: &str, value: u32, min: u32, max: u32) -> bool {
    spec.split(',').any(|part| {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, step.parse().unwrap_or(0)),
            None => (part, 1),
        };
        let bounds = match range.split_once('-') {
            _ if range == "*" => Some((min, max)),
            Some((low, high)) => low.parse().ok().zip(high.parse().ok()),
            None => range
                .parse()
                .ok()
                .map(|low| (low, if part.contains('/') { max } else { low })),
        };
        bounds.is_some_and(|(low, high)| {
            step > 0 && (low..=high).contains(&value) && (value - low).is_multiple_of(step)
        })
    })
}

fn due(cron: &str, at: i64) -> bool {
    let [minute, hour, dom, month, dow] = cron.split_whitespace().collect::<Vec<_>>()[..] else {
        return false;
    };
    let date = shell::utc(at);
    let number = |at: usize| {
        date.get(at..at + 2)
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    };
    let weekday = (at.div_euclid(86_400) + 4).rem_euclid(7) as u32;
    let by_date = field(dom, number(8), 1, 31);
    let by_weekday = field(dow, weekday, 0, 7) || (weekday == 0 && field(dow, 7, 0, 7));
    let day = if dom.starts_with('*') || dow.starts_with('*') {
        by_date && by_weekday
    } else {
        by_date || by_weekday
    };
    field(minute, number(14), 0, 59)
        && field(hour, number(11), 0, 23)
        && field(month, number(5), 1, 12)
        && day
}

fn queued(name: &str, spec: &Value, commit: &str, branch: &str, trigger: &str) -> Queued {
    Queued {
        kind: "routine".to_owned(),
        name: name.to_owned(),
        commit: commit.to_owned(),
        branch: branch.to_owned(),
        trigger: trigger.to_owned(),
        spec: spec.to_string(),
        ..Queued::default()
    }
}

impl Runs {
    pub(crate) fn learn(&self, repo: &Repo, branch: &str, commit: &str, event: &Value) {
        if branch.starts_with("chi/") {
            return;
        }
        let default = event["repository"]["default_branch"] == branch;
        let before = event["before"].clone();
        let (runs, repo, branch, commit) = (
            self.clone(),
            repo.clone(),
            branch.to_owned(),
            commit.to_owned(),
        );
        tokio::spawn(async move {
            if let Err(error) = runs.learned(&repo, &branch, &commit, default, before).await {
                eprintln!("runs: routines of {} not read: {error}", repo.name);
            }
        });
    }

    async fn learned(
        &self,
        repo: &Repo,
        branch: &str,
        commit: &str,
        default: bool,
        before: Value,
    ) -> Result<(), String> {
        let slug = builds::slug(&repo.url).ok_or("the repo has no GitHub url")?;
        let source = source::prefetch(&self.nix, &slug, commit).await?;
        let specs = source::specs(&self.nix, &source, "routines").await?;
        if default {
            self.remember(repo, &specs, commit, branch)
                .await
                .map_err(|f| f.1)?;
        }
        let event = json!({ "branch": branch });
        for (name, spec) in named(&specs).filter(|(_, spec)| wants(spec, "push", &event)) {
            let mut spec = spec.clone();
            spec["before"] = before.clone();
            self.insert(repo, queued(name, &spec, commit, branch, "push"))
                .await
                .map_err(|f| f.1)?;
        }
        Ok(())
    }

    async fn remember(
        &self,
        repo: &Repo,
        specs: &Value,
        commit: &str,
        branch: &str,
    ) -> Result<(), Failure> {
        let rows: Vec<(String, String)> = named(specs)
            .map(|(name, spec)| (name.clone(), spec.to_string()))
            .collect();
        let names = Value::from(
            rows.iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
        )
        .to_string();
        let (repo_id, org_id) = (repo.id, repo.org_id);
        let (commit, branch) = (commit.to_owned(), branch.to_owned());
        self.db
            .call(move |conn| {
                let tx = conn.transaction()?;
                tx.execute(
                    "DELETE FROM routines WHERE repo_id = ?1 AND name NOT IN (SELECT value FROM json_each(?2))",
                    (repo_id, &names),
                )?;
                for (name, spec) in rows {
                    tx.execute(
                        "INSERT INTO routines (repo_id, name, org_id, spec, commit_sha, branch) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                         ON CONFLICT (repo_id, name) DO UPDATE SET org_id = excluded.org_id, spec = excluded.spec,
                           commit_sha = excluded.commit_sha, branch = excluded.branch",
                        (repo_id, name, org_id, spec, &commit, &branch),
                    )?;
                }
                tx.commit()
            })
            .await
    }

    async fn stored(&self) -> Result<Vec<Stored>, Failure> {
        self.db
            .call(|conn| {
                conn.prepare(
                    "SELECT repo_id, org_id, name, spec, commit_sha, branch, fired_at FROM routines ORDER BY repo_id, name",
                )?
                .query_map([], |row| {
                    Ok(Stored {
                        repo_id: row.get(0)?,
                        org_id: row.get(1)?,
                        name: row.get(2)?,
                        spec: serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default(),
                        commit: row.get(4)?,
                        branch: row.get(5)?,
                        fired_at: row.get(6)?,
                    })
                })?
                .collect()
            })
            .await
    }

    pub(crate) async fn triggers(self) {
        let mut events = self.shell.events();
        let mut clock = tokio::time::interval(Duration::from_secs(20));
        loop {
            let handled = tokio::select! {
                event = events.recv() => match event {
                    Ok(event) => self.on_event(&event).await,
                    Err(RecvError::Lagged(_)) => Ok(()),
                    Err(RecvError::Closed) => return,
                },
                _ = clock.tick() => self.on_clock(now()).await,
            };
            if let Err(Failure(_, message)) = handled {
                eprintln!("runs: routines: {message}");
            }
        }
    }

    async fn on_event(&self, event: &Value) -> Result<(), Failure> {
        let trigger = match event["type"].as_str() {
            Some("build.finished") => "build.finished",
            Some("issue.created") if event["by"] != self.shell.agent(USER).await? => "issue.new",
            _ => return Ok(()),
        };
        for row in self.stored().await? {
            let Some(repo) = self.target(&row, trigger, event).await? else {
                continue;
            };
            let mut run = queued(&row.name, &row.spec, &row.commit, &row.branch, trigger);
            if trigger == "build.finished" {
                run.commit = text(&event["commit"]);
                run.branch = text(&event["branch"]);
                run.build_id = event["build_id"].as_i64();
            }
            self.insert(&repo, run).await?;
        }
        Ok(())
    }

    async fn target(
        &self,
        row: &Stored,
        trigger: &str,
        event: &Value,
    ) -> Result<Option<Repo>, Failure> {
        if !wants(&row.spec, trigger, event) {
            return Ok(None);
        }
        let org = self
            .shell
            .org_address(row.org_id)
            .await?
            .map(|(slug, _)| slug);
        let repo = self.shell.repo(row.org_id, row.repo_id).await?;
        Ok(repo.filter(|repo| {
            org.as_deref() == event["org"].as_str()
                && (trigger == "issue.new" || event["repo"] == repo.name.as_str())
        }))
    }

    async fn on_clock(&self, at: i64) -> Result<(), Failure> {
        let minute = at - at.rem_euclid(60);
        for row in self.stored().await? {
            let cron = row.spec["on"]["cron"].as_str().unwrap_or("");
            if row.fired_at >= minute || !due(cron, minute) {
                continue;
            }
            let Some(repo) = self.shell.repo(row.org_id, row.repo_id).await? else {
                continue;
            };
            let (repo_id, name) = (row.repo_id, row.name.clone());
            self.db
                .call(move |conn| {
                    conn.execute(
                        "UPDATE routines SET fired_at = ?3 WHERE repo_id = ?1 AND name = ?2",
                        (repo_id, name, minute),
                    )
                })
                .await?;
            self.insert(
                &repo,
                queued(&row.name, &row.spec, &row.commit, &row.branch, "cron"),
            )
            .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_matches_utc_minutes_steps_ranges_and_either_day_field() {
        let at = 1_794_580_440;
        assert!(due("34 14 13 11 *", at));
        assert!(due("*/2 14 * * *", at));
        assert!(!due("*/5 14 * * *", at));
        assert!(due("30-40/2 9-17 */2 * 1-5", at));
        assert!(due("0,34 14 1 * 5", at));
        assert!(!due("34 14 1 * 1", at));
        assert!(due("0 0 * * 7", 1_794_528_000 - 86_400 * 5));
        assert!(!due("0 0 * * 7", 1_794_528_000));
        assert!(!due("bad", at));
        assert!(!due("x 14 * * *", at));
    }

    #[test]
    fn events_fire_only_their_routines_and_never_production_or_chi_branches() {
        let review = json!({ "on": { "event": "push" } });
        let e2e = json!({ "on": { "event": "build.finished", "pipeline": "staging" } });
        let any = json!({ "on": { "event": "build.finished" } });
        let build = |pipeline: &str, env: &str, branch: &str| json!({ "pipeline": pipeline, "env": env, "branch": branch });
        assert!(wants(&review, "push", &json!({ "branch": "main" })));
        assert!(!wants(
            &review,
            "push",
            &json!({ "branch": "chi/review/abc" })
        ));
        assert!(wants(
            &e2e,
            "build.finished",
            &build("staging", "staging", "main")
        ));
        assert!(!wants(
            &e2e,
            "build.finished",
            &build("dev", "development", "main")
        ));
        assert!(wants(
            &any,
            "build.finished",
            &build("dev", "development", "main")
        ));
        assert!(!wants(
            &any,
            "build.finished",
            &build("prod", "production", "main")
        ));
        assert!(!wants(&any, "issue.new", &json!({})));
        let specs = json!({ "ok": {}, "not ok": {} });
        let names: Vec<&String> = named(&specs).map(|(name, _)| name).collect();
        assert_eq!(names, ["ok"]);
    }
}
