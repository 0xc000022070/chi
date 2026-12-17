use axum::{
    Extension, Router,
    extract::{DefaultBodyLimit, Multipart, Query, State},
    response::{Html, Redirect},
    routing::get,
};
use maud::html;
use serde::Deserialize;
use shell::{Ctx, Failure, Role, org_page, url_encode};

use crate::{Changes, People, Tracker, store};

const MAX_ROWS: usize = 10_000;

pub fn routes() -> Router<Tracker> {
    Router::new().route("/import", get(page).post(import).layer(DefaultBodyLimit::max(32 * 1024 * 1024)))
}

#[derive(Deserialize)]
struct Done {
    #[serde(default)]
    team: String,
    imported: Option<usize>,
}

async fn page(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Query(done): Query<Done>) -> Result<Html<String>, Failure> {
    ctx.require(Role::Maintainer)?;
    let (org_id, viewer) = (ctx.org_id, ctx.user_id);
    let teams = tracker.db.call(move |conn| store::projects(conn, org_id, viewer)).await?;
    Ok(org_page(
        &ctx,
        "Import issues",
        html! {
            header.head { h1 { "Import issues" } }
            @if let Some(count) = done.imported {
                p.flash { "Imported " (count) " issues into " a href={ "team/" (done.team) } { (done.team) } "." }
            }
            div.panels {
            p.dim { "Status, priority, assignee (matched by email), labels, issue type, estimate and due date carry over. Every row is imported or none is." }
            dl {
                dt { "Jira" } dd { "Filters, Export, CSV all fields" }
                dt { "Asana" } dd { "Export, CSV" }
                dt { "Shortcut" } dd { "Settings, Export data" }
                dt { "Anything else" } dd { "A CSV with a Title column" }
                dt { "GitHub Issues" } dd { "The JSON from " code { "gh issue list --state all --limit 10000 --json number,title,body,state,stateReason,labels,assignees,url" } }
            }
            form.stack method="post" action="import" enctype="multipart/form-data" {
                label { "Team" select name="team" {
                    @for team in &teams { option value=(team.prefix) selected[team.prefix == done.team] { (team.name) " (" (team.prefix) ")" } }
                } }
                label { "CSV or JSON file" input type="file" name="file" accept=".csv,text/csv,.json,application/json" required; }
                button.primary { "Import" }
            }
            }
        },
    ))
}

async fn import(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, mut form: Multipart) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let (team, bytes) = upload(&mut form).await?;
    let text = String::from_utf8(bytes).map_err(|_| Failure::bad_request("the file must be UTF-8"))?;
    let who = tracker.people(ctx.org_id).await?;
    let changes = rows(&text, &team, &who).map_err(|message| Failure::bad_request(&message))?;
    let (org_id, actor, key, count) = (ctx.org_id, ctx.user_id, team.clone(), changes.len());
    tracker
        .db
        .call(move |conn| {
            if !store::projects(conn, org_id, actor)?.iter().any(|team| team.prefix == key) {
                return Ok(Err(format!("no team {key}")));
            }
            store::atomic(conn, |tx| {
                for (n, change) in changes.into_iter().enumerate() {
                    store::save(tx, org_id, Some(actor), &who, None, change, None).map_err(|problem| match problem {
                        store::Problem::Invalid(message) => store::Problem::Invalid(format!("row {}: {message}", n + 2)),
                        db => db,
                    })?;
                }
                Ok(())
            })
        })
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/import?team={}&imported={count}", url_encode(&team)))))
}

async fn upload(form: &mut Multipart) -> Result<(String, Vec<u8>), Failure> {
    let bad = |e: axum::extract::multipart::MultipartError| Failure::bad_request(&e.body_text());
    let (mut team, mut bytes) = (String::new(), Vec::new());
    while let Some(field) = form.next_field().await.map_err(bad)? {
        match field.name() {
            Some("team") => team = field.text().await.map_err(bad)?,
            Some("file") => bytes = field.bytes().await.map_err(bad)?.to_vec(),
            // ignored: no other form field is read
            _ => {}
        }
    }
    Ok((team, bytes))
}

fn parse(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut field, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            ('"', _) => quoted = !quoted,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            ('\r', false) => {}
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|row| row.iter().any(|field| !field.trim().is_empty()));
    rows
}

struct Columns(Vec<String>);

impl Columns {
    fn all<'a>(&self, row: &'a [String], names: &[&str]) -> Vec<&'a str> {
        self.0
            .iter()
            .zip(row)
            .filter(|(head, _)| names.contains(&head.as_str()))
            .map(|(_, value)| value.trim())
            .filter(|value| !value.is_empty())
            .collect()
    }

    fn first<'a>(&self, row: &'a [String], names: &[&str]) -> &'a str {
        names.iter().find_map(|name| self.all(row, &[name]).first().copied()).unwrap_or("")
    }

    fn source(&self) -> &'static str {
        let has = |name: &str| self.0.iter().any(|head| head == name);
        if has("issue key") {
            "Jira"
        } else if has("task id") {
            "Asana"
        } else if has("is_completed") || has("app_url") {
            "Shortcut"
        } else {
            "CSV"
        }
    }
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
struct Login {
    login: String,
}

#[derive(Deserialize)]
struct GitHub {
    number: i64,
    title: String,
    #[serde(default)]
    body: Option<String>,
    state: String,
    #[serde(default, rename = "stateReason", alias = "state_reason")]
    reason: Option<String>,
    #[serde(default)]
    labels: Vec<Named>,
    #[serde(default)]
    assignees: Vec<Login>,
    #[serde(default, alias = "html_url")]
    url: String,
    pull_request: Option<serde::de::IgnoredAny>,
}

fn github(text: &str, team: &str, who: &People) -> Result<Vec<Changes>, String> {
    let all: Vec<GitHub> = serde_json::from_str(text).map_err(|e| format!("not a GitHub issues export: {e}"))?;
    if all.len() > MAX_ROWS {
        return Err(format!("up to {MAX_ROWS} issues per import"));
    }
    Ok(all.into_iter().filter(|gh| gh.pull_request.is_none()).map(|gh| github_issue(gh, team, who)).collect())
}

fn github_issue(gh: GitHub, team: &str, who: &People) -> Changes {
    let owner = gh.assignees.first().map(|a| a.login.as_str()).unwrap_or("");
    let person = who.find(owner).map(|person| person.email.clone());
    let mut footer = format!("Imported from GitHub #{} {}", gh.number, gh.url);
    if person.is_none() && !owner.is_empty() {
        footer.push_str(&format!(" (assignee there: {owner})"));
    }
    let not_planned = gh.reason.as_deref().is_some_and(|reason| reason.eq_ignore_ascii_case("not_planned"));
    let status = match (gh.state.eq_ignore_ascii_case("closed"), not_planned) {
        (true, true) => "cancelled",
        (true, false) => "done",
        _ => "todo",
    };
    let names: Vec<&str> = gh.labels.iter().map(|l| l.name.as_str()).collect();
    Changes {
        title: Some(gh.title.chars().take(500).collect()),
        description: Some(format!("{}\n\n{}.", gh.body.unwrap_or_default(), footer.trim_end()).trim_start().to_owned()),
        status: Some(status.to_owned()),
        priority: Some(priority(&names.join(" ")).to_owned()),
        assignee: person,
        project: Some(team.to_owned()),
        labels: Some(labels(&names)),
        ..Changes::default()
    }
}

fn rows(text: &str, team: &str, who: &People) -> Result<Vec<Changes>, String> {
    if text.trim_start().starts_with('[') {
        return github(text, team, who);
    }
    let rows = parse(text);
    let (head, body) = rows.split_first().ok_or("the file is empty")?;
    if body.len() > MAX_ROWS {
        return Err(format!("up to {MAX_ROWS} rows per import"));
    }
    let columns = Columns(head.iter().map(|name| name.trim().to_lowercase()).collect());
    if !columns.0.iter().any(|head| ["summary", "name", "title"].contains(&head.as_str())) {
        return Err("no Summary, Name or Title column".to_owned());
    }
    Ok(body.iter().map(|row| issue(&columns, row, team, who)).collect())
}

fn issue(columns: &Columns, row: &[String], team: &str, who: &People) -> Changes {
    let field = |names: &[&str]| columns.first(row, names);
    let completed = !field(&["completed at"]).is_empty() || field(&["is_completed", "completed"]).eq_ignore_ascii_case("true");
    let owner = field(&["assignee email", "assignee", "owners", "owner"]).split(',').next().unwrap_or("").trim();
    let person = who.find(owner).map(|person| person.email.clone());
    let mut footer = vec![format!("Imported from {}", columns.source())];
    footer.extend(Some(field(&["issue key", "task id", "id"])).filter(|key| !key.is_empty()).map(str::to_owned));
    if person.is_none() && !owner.is_empty() {
        footer.push(format!("(assignee there: {owner})"));
    }
    let description = field(&["description", "notes"]);
    let estimate = field(&["story points", "custom field (story points)", "story point estimate", "custom field (story point estimate)", "estimate"]);
    let due = field(&["due date", "due on", "deadline", "due"]).get(..10).filter(|date| store::valid_date(date));
    Changes {
        title: Some(field(&["summary", "name", "title"]).chars().take(500).collect()),
        description: Some(format!("{description}\n\n{}.", footer.join(" ")).trim_start().to_owned()),
        status: Some(status(field(&["status", "state", "section/column"]), completed).to_owned()),
        priority: Some(priority(field(&["priority"])).to_owned()),
        estimate: estimate.parse::<f64>().ok().map(|points| (points.round() as i64).clamp(0, 1000).to_string()),
        assignee: person,
        project: Some(team.to_owned()),
        due_date: due.map(str::to_owned),
        labels: Some(labels(&columns.all(row, &["labels", "label", "tags", "issue type", "type"]))),
        ..Changes::default()
    }
}

fn labels(values: &[&str]) -> Vec<String> {
    values
        .iter()
        .flat_map(|value| value.split([',', ';']))
        .map(|name| name.trim().chars().take(50).collect::<String>())
        .filter(|name| !name.is_empty())
        .collect()
}

fn status(text: &str, completed: bool) -> &'static str {
    let text = text.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|word| text.contains(word));
    if any(&["cancel", "won't", "wont do", "duplicate", "rejected"]) {
        "cancelled"
    } else if completed || any(&["done", "closed", "resolved", "complete", "finished", "shipped", "released"]) {
        "done"
    } else if any(&["review", "qa", "testing", "verif"]) {
        "in_review"
    } else if any(&["progress", "started", "doing", "development"]) {
        "in_progress"
    } else if any(&["backlog", "icebox", "later", "unscheduled"]) {
        "backlog"
    } else {
        "todo"
    }
}

fn priority(text: &str) -> &'static str {
    let text = text.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|word| text.contains(word));
    if any(&["urgent", "highest", "critical", "blocker", "p0", "p1"]) {
        "urgent"
    } else if any(&["high", "major", "p2"]) {
        "high"
    } else if any(&["medium", "normal", "p3"]) {
        "medium"
    } else if any(&["low", "minor", "trivial", "p4"]) {
        "low"
    } else {
        "none"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jira_rows_map_to_issues() {
        let csv = "\u{feff}Summary,Issue key,Status,Priority,Labels,Labels,Issue Type,Custom field (Story Points),Due Date,Description\r\n\
                   \"Fix, \"\"login\"\"\",ENG-7,In Progress,Highest,auth,web,Bug,2.5,2024-12-05 10:00,\"line one\nline two\"\r\n";
        let issues = rows(csv, "ENG", &People(Vec::new())).unwrap();
        let issue = &issues[0];
        assert_eq!(issue.title.as_deref(), Some("Fix, \"login\""));
        assert_eq!(issue.status.as_deref(), Some("in_progress"));
        assert_eq!(issue.priority.as_deref(), Some("urgent"));
        assert_eq!(issue.estimate.as_deref(), Some("3"));
        assert_eq!(issue.due_date.as_deref(), Some("2024-12-05"));
        assert_eq!(issue.labels.as_deref(), Some(&["auth".to_owned(), "web".to_owned(), "Bug".to_owned()][..]));
        assert_eq!(issue.description.as_deref(), Some("line one\nline two\n\nImported from Jira ENG-7."));
        assert!(rows("Foo\nbar\n", "ENG", &People(Vec::new())).is_err());
        assert_eq!(status("", true), "done");
        assert_eq!(status("Won't Do", false), "cancelled");
    }

    #[test]
    fn github_exports_from_gh_and_the_rest_api_map_to_issues() {
        let gh = r#"[{"number":4,"title":"Crash","body":"stack","state":"CLOSED","stateReason":"NOT_PLANNED","labels":[{"id":"x","name":"bug"},{"name":"P1"}],"assignees":[{"id":"y","login":"octo","name":"Octo Cat"}],"url":"https://github.com/o/r/issues/4"}]"#;
        let issues = rows(gh, "ENG", &People(Vec::new())).unwrap();
        assert_eq!(issues[0].status.as_deref(), Some("cancelled"));
        assert_eq!(issues[0].priority.as_deref(), Some("urgent"));
        assert_eq!(issues[0].labels.as_deref(), Some(&["bug".to_owned(), "P1".to_owned()][..]));
        assert_eq!(issues[0].description.as_deref(), Some("stack\n\nImported from GitHub #4 https://github.com/o/r/issues/4 (assignee there: octo)."));
        let rest = r#"[{"number":5,"title":"Docs","body":null,"state":"closed","state_reason":"completed","html_url":"u","labels":[]},{"number":6,"title":"PR","state":"open","pull_request":{"url":"p"}}]"#;
        let issues = rows(rest, "ENG", &People(Vec::new())).unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!((issues[0].status.as_deref(), issues[0].description.as_deref()), (Some("done"), Some("Imported from GitHub #5 u.")));
        assert!(rows("[{}]", "ENG", &People(Vec::new())).is_err());
    }
}
