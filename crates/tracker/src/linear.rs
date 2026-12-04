use std::{collections::HashMap, io::Read, path::Path};

use rusqlite::{Connection, OptionalExtension, Transaction};
use serde_json::{Value, json};

const ENDPOINT: &str = "https://api.linear.app/graphql";

const TEAMS: &str =
    "query($after: String) { teams(first: 50, after: $after) { nodes { id key name description cyclesEnabled cycleDuration
  cycles(first: 50) { nodes { id number name startsAt endsAt } } }
  pageInfo { hasNextPage endCursor } } }";
const ISSUES: &str =
    "query($after: String) { issues(first: 100, after: $after, includeArchived: true) { nodes {
  id number title description priority estimate dueDate createdAt updatedAt completedAt canceledAt
  team { id } state { name type } assignee { email } creator { email } parent { id }
  project { id name } projectMilestone { id } cycle { id number name startsAt endsAt } labels { nodes { name color parent { name } } } }
  pageInfo { hasNextPage endCursor } } }";
const MILESTONE: &str = "id name targetDate";
const UPDATE: &str = "id body health createdAt user { email }";
const PROJECTS: &str = concat!(
    "query($after: String) { projects(first: 20, after: $after, includeArchived: true) { nodes {
  id name description content state health priority startDate targetDate lead { email } teams { nodes { id } }
  projectMilestones(first: 50) { nodes { ",
    "id name targetDate",
    " } pageInfo { hasNextPage endCursor } }
  projectUpdates(first: 50) { nodes { ",
    "id body health createdAt user { email }",
    " } pageInfo { hasNextPage endCursor } } }
  pageInfo { hasNextPage endCursor } } }"
);
const INITIATIVES: &str = "query($after: String) { initiatives(first: 50, after: $after) { nodes {
  id name description status targetDate createdAt owner { email } projects(first: 100) { nodes { id } pageInfo { hasNextPage endCursor } } }
  pageInfo { hasNextPage endCursor } } }";
const CUSTOMERS: &str = "query($after: String) { customers(first: 50, after: $after) { nodes { id name domains revenue size tier { displayName } owner { email } }
  pageInfo { hasNextPage endCursor } } }";
const NEEDS: &str = "query($after: String) { customerNeeds(first: 100, after: $after) { nodes { id body createdAt customer { id } issue { id } creator { email } }
  pageInfo { hasNextPage endCursor } } }";
const RELATIONS: &str = "query($after: String) { issueRelations(first: 100, after: $after) { nodes { type issue { id } relatedIssue { id } }
  pageInfo { hasNextPage endCursor } } }";
const COMMENTS: &str = "query($after: String) { comments(first: 100, after: $after) { nodes { id body createdAt updatedAt user { email } issue { id } parent { id } }
  pageInfo { hasNextPage endCursor } } }";
const DOCUMENTS: &str = "query($after: String) { documents(first: 50, after: $after) { nodes { id title content createdAt updatedAt creator { email } }
  pageInfo { hasNextPage endCursor } } }";

type Fetch<'a> = &'a dyn Fn(&str, &Value) -> Result<Value, String>;

fn post(key: &str, query: &str, after: &Value) -> Result<Value, String> {
    ureq::post(ENDPOINT)
        .set("Authorization", key)
        .send_json(json!({ "query": query, "variables": { "after": after } }))
        .map_err(|e| match e {
            ureq::Error::Status(code, response) => format!(
                "linear answered {code}: {}",
                response.into_string().unwrap_or_default()
            ),
            other => other.to_string(),
        })?
        .into_json()
        .map_err(|e| e.to_string())
}

fn all(fetch: Fetch, query: &str, field: &str) -> Result<Vec<Value>, String> {
    let (mut nodes, mut after) = (Vec::new(), Value::Null);
    loop {
        let reply = fetch(query, &after)?;
        if let Some(errors) = reply.get("errors") {
            return Err(format!("linear: {errors}"));
        }
        let page = reply["data"].pointer(&format!("/{field}")).unwrap_or(&Value::Null);
        nodes.extend(page["nodes"].as_array().cloned().unwrap_or_default());
        if page["pageInfo"]["hasNextPage"] != true {
            return Ok(nodes);
        }
        after = page["pageInfo"]["endCursor"].clone();
        eprint!("\r{field}: {}", nodes.len());
    }
}

fn rest(fetch: Fetch, node: &mut Value, root: &str, connection: &str, fields: &str) -> Result<(), String> {
    if node[connection]["pageInfo"]["hasNextPage"] != true {
        return Ok(());
    }
    let id = text(&node["id"]).replace(['"', '\\'], "");
    let query = format!(
        "query($after: String) {{ {root}(id: \"{id}\") {{ {connection}(first: 100, after: $after) {{ nodes {{ {fields} }} pageInfo {{ hasNextPage endCursor }} }} }} }}"
    );
    node[connection]["nodes"] = Value::Array(all(fetch, &query, &format!("{root}/{connection}"))?);
    Ok(())
}

fn health(value: &Value) -> &'static str {
    match text(value) {
        "atRisk" => "at_risk",
        "offTrack" => "off_track",
        _ => "on_track",
    }
}

pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn epoch(text: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    if text.len() < 19 || !text.ends_with('Z') {
        return None;
    }
    let days = days_from_civil(number(0..4)?, number(5..7)?, number(8..10)?);
    Some(days * 86_400 + number(11..13)? * 3600 + number(14..16)? * 60 + number(17..19)?)
}

fn status(state: &Value) -> &'static str {
    let name = state["name"].as_str().unwrap_or("").to_lowercase();
    match state["type"].as_str().unwrap_or("") {
        "triage" => "triage",
        "unstarted" => "todo",
        "started" if name.contains("review") => "in_review",
        "started" => "in_progress",
        "completed" => "done",
        "duplicate" => "duplicate",
        "canceled" if name.contains("duplicate") => "duplicate",
        "canceled" => "cancelled",
        _ => "backlog",
    }
}

struct Users(HashMap<String, i64>);

impl Users {
    fn get(&self, person: &Value) -> Option<i64> {
        self.0
            .get(&person["email"].as_str()?.to_lowercase())
            .copied()
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

fn cycle(tx: &Transaction, project_id: i64, cycle: &Value) -> rusqlite::Result<Option<i64>> {
    let (Some(number), Some(starts), Some(ends)) = (
        cycle["number"].as_i64(),
        cycle["startsAt"].as_str().and_then(|d| d.get(..10)),
        cycle["endsAt"].as_str().and_then(|d| d.get(..10)),
    ) else {
        return Ok(None);
    };
    let linear_id = text(&cycle["id"]);
    let id: Option<i64> = tx
        .query_row(
            "SELECT id FROM cycles WHERE linear_id = ?1 OR (project_id = ?2 AND number = ?3)",
            (linear_id, project_id, number),
            |row| row.get(0),
        )
        .optional()?;
    let values = (project_id, number, text(&cycle["name"]), starts, ends, linear_id);
    match id {
        Some(id) => {
            tx.execute(
                "UPDATE cycles SET name = ?4, starts_on = ?5, ends_on = ?6, linear_id = ?7 WHERE id = ?1",
                (id, values.0, values.1, values.2, values.3, values.4, values.5),
            )?;
            Ok(Some(id))
        }
        None => {
            tx.execute(
                "INSERT INTO cycles (project_id, number, name, starts_on, ends_on, linear_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                values,
            )?;
            Ok(Some(tx.last_insert_rowid()))
        }
    }
}

fn copy_plans(
    tx: &Transaction,
    org_id: i64,
    teams: &HashMap<String, i64>,
    users: &Users,
    projects: &[Value],
) -> rusqlite::Result<(HashMap<String, i64>, usize, usize)> {
    let (mut plans, mut updates) = (HashMap::new(), 0);
    for project in projects {
        let (linear_id, name) = (text(&project["id"]), text(&project["name"]).trim());
        if name.is_empty() {
            continue;
        }
        let status = match text(&project["state"]) {
            "started" => "in_progress",
            state if crate::plans::STATUSES.contains(&state) => state,
            _ => "planned",
        };
        let team = project["teams"]["nodes"][0]["id"].as_str().and_then(|t| teams.get(t));
        tx.execute(
            "UPDATE plans SET linear_id = ?1 WHERE org_id = ?2 AND name = ?3 COLLATE NOCASE AND linear_id IS NULL",
            (linear_id, org_id, name),
        )?;
        let id = tx.query_row(
            "INSERT INTO plans (org_id, name, summary, description, status, priority, lead, team_id, start_date, target_date, created_at, updated_at, linear_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, ?12)
             ON CONFLICT (linear_id) DO UPDATE SET name = excluded.name, summary = excluded.summary, description = excluded.description,
               status = excluded.status, priority = excluded.priority, lead = excluded.lead, team_id = excluded.team_id,
               start_date = excluded.start_date, target_date = excluded.target_date, updated_at = excluded.updated_at
             RETURNING id",
            rusqlite::params![
                org_id,
                name,
                text(&project["description"]),
                text(&project["content"]),
                status,
                project["priority"].as_i64().unwrap_or(0).clamp(0, 4),
                users.get(&project["lead"]),
                team,
                text(&project["startDate"]),
                text(&project["targetDate"]),
                shell::now(),
                linear_id,
            ],
            |row| row.get(0),
        )?;
        plans.insert(linear_id.to_owned(), id);
        for milestone in project["projectMilestones"]["nodes"].as_array().into_iter().flatten() {
            let (linear_id, name) = (text(&milestone["id"]), text(&milestone["name"]).trim());
            tx.execute(
                "UPDATE plan_milestones SET linear_id = ?1 WHERE plan_id = ?2 AND name = ?3 AND linear_id IS NULL",
                (linear_id, id, name),
            )?;
            let milestone_id: i64 = tx.query_row(
                "INSERT INTO plan_milestones (plan_id, name, target_date, linear_id) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (linear_id) DO UPDATE SET name = excluded.name, target_date = excluded.target_date RETURNING id",
                (id, name, text(&milestone["targetDate"]), linear_id),
                |row| row.get(0),
            )?;
            plans.insert(linear_id.to_owned(), milestone_id);
        }
        let mut updates_by_time: Vec<&Value> = project["projectUpdates"]["nodes"].as_array().into_iter().flatten().collect();
        updates_by_time.sort_by_key(|update| text(&update["createdAt"]));
        for update in updates_by_time {
            let health = health(&update["health"]);
            updates += tx.execute(
                "INSERT INTO plan_updates (plan_id, author, health, body, created_at, linear_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (linear_id) DO UPDATE SET health = excluded.health, body = excluded.body",
                (id, users.get(&update["user"]), health, text(&update["body"]), epoch(text(&update["createdAt"])).unwrap_or_else(shell::now), text(&update["id"])),
            )?;
        }
        tx.execute(
            "UPDATE plans SET health = coalesce(?2, (SELECT health FROM plan_updates WHERE plan_id = ?1 ORDER BY created_at DESC, id DESC LIMIT 1), health) WHERE id = ?1",
            (id, project["health"].is_string().then(|| health(&project["health"]))),
        )?;
    }
    let count = projects.iter().filter(|project| plans.contains_key(text(&project["id"]))).count();
    Ok((plans, count, updates))
}

fn copy_initiatives(
    tx: &Transaction,
    org_id: i64,
    users: &Users,
    plans: &HashMap<String, i64>,
    initiatives: &[Value],
) -> rusqlite::Result<usize> {
    let mut copied = 0;
    for initiative in initiatives {
        let (linear_id, name) = (text(&initiative["id"]), text(&initiative["name"]).trim());
        if name.is_empty() {
            continue;
        }
        let status = match text(&initiative["status"]) {
            "Active" => "active",
            "Completed" | "Canceled" => "completed",
            _ => "planned",
        };
        tx.execute(
            "UPDATE initiatives SET linear_id = ?1 WHERE org_id = ?2 AND name = ?3 COLLATE NOCASE AND linear_id IS NULL",
            (linear_id, org_id, name),
        )?;
        let id: i64 = tx.query_row(
            "INSERT INTO initiatives (org_id, name, description, status, owner, target_date, created_at, linear_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (linear_id) DO UPDATE SET name = excluded.name, description = excluded.description, status = excluded.status,
               owner = excluded.owner, target_date = excluded.target_date RETURNING id",
            rusqlite::params![
                org_id,
                name,
                text(&initiative["description"]),
                status,
                users.get(&initiative["owner"]),
                text(&initiative["targetDate"]),
                epoch(text(&initiative["createdAt"])).unwrap_or_else(shell::now),
                linear_id,
            ],
            |row| row.get(0),
        )?;
        for project in initiative["projects"]["nodes"].as_array().into_iter().flatten() {
            if let Some(plan) = plans.get(text(&project["id"])) {
                tx.execute("INSERT OR IGNORE INTO initiative_plans (initiative_id, plan_id) VALUES (?1, ?2)", (id, plan))?;
            }
        }
        copied += 1;
    }
    Ok(copied)
}

fn free_number(tx: &Transaction, project_id: i64, wanted: i64) -> rusqlite::Result<i64> {
    let taken: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM issues WHERE project_id = ?1 AND number = ?2)",
        (project_id, wanted),
        |row| row.get(0),
    )?;
    if wanted > 0 && !taken {
        return Ok(wanted);
    }
    tx.query_row("UPDATE projects SET next_number = max(next_number, (SELECT coalesce(max(number), 0) + 1 FROM issues WHERE project_id = ?1)) + 1 WHERE id = ?1 RETURNING next_number - 1", [project_id], |row| row.get(0))
}

fn set_labels(tx: &Transaction, org_id: i64, id: i64, issue: &Value) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM issue_labels WHERE issue_id = ?1", [id])?;
    for label in issue["labels"]["nodes"].as_array().into_iter().flatten() {
        let name = match label["parent"]["name"].as_str() {
            Some(group) => format!("{group}/{}", text(&label["name"])),
            None => text(&label["name"]).to_owned(),
        };
        let (name, color) = (
            name.as_str(),
            label["color"]
                .as_str()
                .filter(|c| crate::store::valid_color(c))
                .unwrap_or("#8a8f98"),
        );
        if name.is_empty() || name.contains(',') {
            continue;
        }
        tx.execute(
            "INSERT INTO labels (org_id, name, color) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
            (org_id, name, color),
        )?;
        tx.execute("INSERT OR IGNORE INTO issue_labels SELECT ?1, id FROM labels WHERE org_id = ?2 AND name = ?3", (id, org_id, name))?;
    }
    Ok(())
}

fn upsert_issue(
    tx: &Transaction,
    org_id: i64,
    projects: &HashMap<String, i64>,
    plans: &HashMap<String, i64>,
    users: &Users,
    issue: &Value,
) -> rusqlite::Result<Option<i64>> {
    let Some(&project_id) = projects.get(text(&issue["team"]["id"])) else {
        return Ok(None);
    };
    let linear_id = text(&issue["id"]);
    let created = epoch(text(&issue["createdAt"])).unwrap_or_else(shell::now);
    let updated = epoch(text(&issue["updatedAt"])).unwrap_or(created);
    let completed =
        epoch(text(&issue["completedAt"])).or_else(|| epoch(text(&issue["canceledAt"])));
    let plan_milestone_id = plans.get(text(&issue["projectMilestone"]["id"])).copied();
    let plan_id = plans.get(text(&issue["project"]["id"])).copied();
    let cycle_id = cycle(tx, project_id, &issue["cycle"])?;
    let (state_key, state_name) = (status(&issue["state"]), text(&issue["state"]["name"]).trim());
    if !state_name.is_empty() && state_name != crate::ui::status_name(state_key) {
        tx.execute(
            "INSERT INTO team_states (project_id, status, name) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
            (project_id, state_key, state_name),
        )?;
    }
    let estimate = issue["estimate"].as_f64().map(|e| e.round() as i64);
    let fields = (
        text(&issue["title"]),
        text(&issue["description"]),
        status(&issue["state"]),
        issue["priority"].as_i64().unwrap_or(0).clamp(0, 4),
        estimate,
        users.get(&issue["assignee"]),
        users.get(&issue["creator"]),
        plan_milestone_id,
        text(&issue["dueDate"]),
        updated,
        completed,
    );
    let existing: Option<i64> = tx
        .query_row(
            "SELECT id FROM issues WHERE linear_id = ?1",
            [linear_id],
            |row| row.get(0),
        )
        .optional()?;
    let id = match existing {
        Some(id) => {
            tx.execute(
                "UPDATE issues SET title = ?2, description = ?3, status = ?4, priority = ?5, estimate = ?6, assignee = ?7, creator = ?8,
                   plan_milestone_id = ?9, due_date = ?10, updated_at = ?11, completed_at = ?12, plan_id = ?13, cycle_id = ?14 WHERE id = ?1",
                rusqlite::params![id, fields.0, fields.1, fields.2, fields.3, fields.4, fields.5, fields.6, fields.7, fields.8, fields.9, fields.10, plan_id, cycle_id],
            )?;
            id
        }
        None => {
            let number = free_number(tx, project_id, issue["number"].as_i64().unwrap_or(0))?;
            tx.execute(
                "INSERT INTO issues (org_id, project_id, number, title, description, status, priority, estimate, assignee, creator, plan_milestone_id,
                   due_date, created_at, updated_at, completed_at, sort, linear_id, plan_id, cycle_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, -?13, ?16, ?17, ?18)",
                rusqlite::params![
                    org_id, project_id, number, fields.0, fields.1, fields.2, fields.3, fields.4, fields.5, fields.6, fields.7, fields.8, created, fields.9, fields.10,
                    linear_id, plan_id, cycle_id
                ],
            )?;
            tx.last_insert_rowid()
        }
    };
    set_labels(tx, org_id, id, issue)?;
    for user in [fields.5, fields.6].into_iter().flatten() {
        tx.execute(
            "INSERT OR IGNORE INTO subscriptions (issue_id, user_id) VALUES (?1, ?2)",
            (id, user),
        )?;
    }
    Ok(Some(id))
}

fn org_users(data: &Path, slug: &str) -> Result<(i64, Users), String> {
    let chi = Connection::open(data.join("chi.db")).map_err(|e| e.to_string())?;
    let org_id: i64 = chi
        .query_row("SELECT id FROM orgs WHERE slug = ?1", [slug], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no org {slug}"))?;
    let users = chi.prepare("SELECT lower(u.email), u.id FROM users u JOIN memberships m ON m.user_id = u.id WHERE m.org_id = ?1")
        .and_then(|mut stmt| {
            stmt.query_map([org_id], |row| <(String, i64)>::try_from(row))?
                .collect()
        })
        .map_err(|e| e.to_string())?;
    Ok((org_id, Users(users)))
}

fn open_tracker(data: &Path, org_id: i64, teams: &[Value]) -> Result<Connection, String> {
    let conn = Connection::open(data.join("tracker.db")).map_err(|e| e.to_string())?;
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .map_err(|e| e.to_string())?;
    conn.pragma_update(None, "foreign_keys", "ON")
        .map_err(|e| e.to_string())?;
    conn.execute_batch(include_str!("schema.sql"))
        .map_err(|e| e.to_string())?;
    crate::migrate_conn(&conn).map_err(|e| e.to_string())?;
    for team in teams {
        let elsewhere: Option<i64> = conn
            .query_row(
                "SELECT org_id FROM projects WHERE linear_id = ?1 AND org_id != ?2",
                (text(&team["id"]), org_id),
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if elsewhere.is_some() {
            return Err(format!(
                "team {} was imported into another org; a Linear workspace goes into one org",
                text(&team["key"])
            ));
        }
    }
    Ok(conn)
}

fn skippable<T: Default>(what: &str, fetch: impl FnOnce() -> Result<T, String>) -> T {
    fetch().unwrap_or_else(|error| {
        eprintln!("skipping {what}: {error}");
        T::default()
    })
}

fn plans(fetch: Fetch) -> Result<(Vec<Value>, Vec<Value>), String> {
    let mut projects = all(fetch, PROJECTS, "projects")?;
    for project in &mut projects {
        rest(fetch, project, "project", "projectMilestones", MILESTONE)?;
        rest(fetch, project, "project", "projectUpdates", UPDATE)?;
    }
    let mut initiatives = skippable("initiatives", || all(fetch, INITIATIVES, "initiatives"));
    for initiative in &mut initiatives {
        rest(fetch, initiative, "initiative", "projects", "id")?;
    }
    Ok((projects, initiatives))
}

pub fn import(data: &Path, slug: &str, key: &str) -> Result<String, String> {
    let (org_id, users) = org_users(data, slug)?;
    let fetch = |query: &str, after: &Value| post(key, query, after);

    let teams = all(&fetch, TEAMS, "teams")?;
    let (projects, initiatives) = plans(&fetch)?;
    let issues = all(&fetch, ISSUES, "issues")?;
    let relations = all(&fetch, RELATIONS, "issueRelations")?;
    let comments = all(&fetch, COMMENTS, "comments")?;
    let documents = all(&fetch, DOCUMENTS, "documents")?;
    let customers = skippable("customers", || Ok((all(&fetch, CUSTOMERS, "customers")?, all(&fetch, NEEDS, "customerNeeds")?)));
    eprintln!();

    let mut conn = open_tracker(data, org_id, &teams)?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let summary = copy(
        &tx, org_id, &users, &teams, &projects, &initiatives, &issues, &relations, &comments, &documents, &customers,
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    let files = copy_uploads(&data.join("tracker").join("files"), &mut conn, org_id, key)?;
    Ok(format!("{summary}, {files} files"))
}

const UPLOADS: &str = "https://uploads.linear.app/";

const TEXTS: [(&str, &str); 6] = [
    ("SELECT id, description FROM issues WHERE org_id = ?1", "UPDATE issues SET description = ?2 WHERE id = ?1"),
    ("SELECT c.id, c.body FROM comments c JOIN issues i ON i.id = c.issue_id WHERE i.org_id = ?1", "UPDATE comments SET body = ?2 WHERE id = ?1"),
    ("SELECT id, body FROM documents WHERE org_id = ?1", "UPDATE documents SET body = ?2 WHERE id = ?1"),
    ("SELECT id, description FROM plans WHERE org_id = ?1", "UPDATE plans SET description = ?2 WHERE id = ?1"),
    ("SELECT u.id, u.body FROM plan_updates u JOIN plans p ON p.id = u.plan_id WHERE p.org_id = ?1", "UPDATE plan_updates SET body = ?2 WHERE id = ?1"),
    ("SELECT id, description FROM initiatives WHERE org_id = ?1", "UPDATE initiatives SET description = ?2 WHERE id = ?1"),
];

fn upload_urls(text: &str) -> Vec<&str> {
    text.match_indices(UPLOADS)
        .map(|(at, _)| {
            let rest = &text[at..];
            &rest[..rest
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '"' | '\'' | '<' | '>'))
                .unwrap_or(rest.len())]
        })
        .collect()
}

fn download(key: &str, url: &str) -> Result<(String, Vec<u8>), String> {
    let response = ureq::get(url)
        .set("Authorization", key)
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    let mime = response.content_type().to_owned();
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(crate::MAX_UPLOAD as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{url}: {e}"))?;
    if bytes.is_empty() || bytes.len() > crate::MAX_UPLOAD {
        return Err(format!("{url}: empty or larger than 25 MB"));
    }
    Ok((mime, bytes))
}

type Text = (usize, i64, String);

fn upload_texts(conn: &Connection, org_id: i64) -> Result<Vec<Text>, String> {
    let mut texts = Vec::new();
    for (index, (select, _)) in TEXTS.iter().enumerate() {
        let mut statement = conn.prepare(select).map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([org_id], |row| Ok((index, row.get(0)?, row.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows {
            texts.push(row.map_err(|e| e.to_string())?);
        }
    }
    texts.retain(|(_, _, text)| text.contains(UPLOADS));
    Ok(texts)
}

fn local_file(files: &Path, conn: &Connection, org_id: i64, key: &str, url: &str) -> Result<Option<(i64, bool)>, String> {
    let known = conn
        .query_row("SELECT id FROM attachments WHERE org_id = ?1 AND url = ?2 AND file != ''", (org_id, url), |row| row.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(id) = known {
        return Ok(Some((id, false)));
    }
    let (mime, bytes) = match download(key, url) {
        Ok(found) => found,
        Err(error) => {
            eprintln!("skipping upload {error}");
            return Ok(None);
        }
    };
    let file = shell::secret();
    std::fs::write(files.join(&file), &bytes).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO attachments (org_id, title, url, file, mime, size, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        (org_id, url.rsplit('/').next().unwrap_or("file"), url, &file, &mime, bytes.len() as i64, shell::now()),
    )
    .map_err(|e| e.to_string())?;
    Ok(Some((conn.last_insert_rowid(), true)))
}

fn copy_uploads(files: &Path, conn: &mut Connection, org_id: i64, key: &str) -> Result<usize, String> {
    std::fs::create_dir_all(files).map_err(|e| format!("{}: {e}", files.display()))?;
    let texts = upload_texts(conn, org_id)?;
    let mut local: HashMap<&str, String> = HashMap::new();
    let mut copied = 0;
    for url in texts.iter().flat_map(|(_, _, text)| upload_urls(text)) {
        if local.contains_key(url) {
            continue;
        }
        if let Some((id, fresh)) = local_file(files, conn, org_id, key, url)? {
            copied += usize::from(fresh);
            local.insert(url, format!("files/{id}"));
        }
    }
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for (index, id, text) in &texts {
        let rewritten = local.iter().fold(text.clone(), |text, (url, file)| text.replace(url, file));
        if &rewritten != text {
            tx.execute(TEXTS[*index].1, (id, &rewritten)).map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(copied)
}

fn copy_teams(
    tx: &Transaction,
    org_id: i64,
    teams: &[Value],
) -> rusqlite::Result<HashMap<String, i64>> {
    let mut projects = HashMap::new();
    for team in teams {
        let (linear_id, prefix) = (text(&team["id"]), text(&team["key"]).to_uppercase());
        if !crate::store::valid_prefix(&prefix) {
            eprintln!("skipping team {prefix}: not a usable prefix");
            continue;
        }
        let id: Option<i64> = tx
            .query_row(
                "SELECT id FROM projects WHERE linear_id = ?1 OR (org_id = ?2 AND prefix = ?3)",
                (linear_id, org_id, &prefix),
                |row| row.get(0),
            )
            .optional()?;
        let id = match id {
            Some(id) => {
                tx.execute(
                    "UPDATE projects SET linear_id = ?2 WHERE id = ?1",
                    (id, linear_id),
                )?;
                id
            }
            None => {
                tx.execute(
                    "INSERT INTO projects (org_id, prefix, name, description, linear_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    (org_id, &prefix, text(&team["name"]), text(&team["description"]), linear_id, shell::now()),
                )?;
                tx.last_insert_rowid()
            }
        };
        projects.insert(linear_id.to_owned(), id);
        for linear_cycle in team["cycles"]["nodes"].as_array().into_iter().flatten() {
            cycle(tx, id, linear_cycle)?;
        }
        if team["cyclesEnabled"] == true {
            tx.execute(
                "UPDATE projects SET cycle_weeks = ?2, cycle_start = coalesce((SELECT min(starts_on) FROM cycles WHERE project_id = ?1), cycle_start) WHERE id = ?1",
                (id, team["cycleDuration"].as_i64().unwrap_or(2).clamp(1, 8)),
            )?;
        }
    }
    Ok(projects)
}

fn copy_issues<'a>(
    tx: &Transaction,
    org_id: i64,
    projects: &HashMap<String, i64>,
    plans: &HashMap<String, i64>,
    users: &Users,
    issues: &'a [Value],
) -> rusqlite::Result<HashMap<&'a str, i64>> {
    let mut ids: HashMap<&str, i64> = HashMap::new();
    for issue in issues {
        if let Some(id) = upsert_issue(tx, org_id, projects, plans, users, issue)? {
            ids.insert(text(&issue["id"]), id);
        }
    }
    for issue in issues {
        if let (Some(id), Some(parent)) = (
            ids.get(text(&issue["id"])),
            issue["parent"]["id"]
                .as_str()
                .and_then(|parent| ids.get(parent)),
        ) {
            tx.execute(
                "UPDATE issues SET parent_id = ?2 WHERE id = ?1",
                (id, parent),
            )?;
        }
    }
    tx.execute("UPDATE projects SET next_number = max(next_number, (SELECT coalesce(max(number), 0) + 1 FROM issues WHERE project_id = projects.id)) WHERE org_id = ?1", [org_id])?;
    Ok(ids)
}

fn copy_relations(
    tx: &Transaction,
    ids: &HashMap<&str, i64>,
    relations: &[Value],
) -> rusqlite::Result<usize> {
    let mut related = 0;
    for relation in relations {
        let kind = match text(&relation["type"]) {
            "blocks" => "blocks",
            "duplicate" => "duplicate",
            _ => "related",
        };
        if let (Some(a), Some(b)) = (
            ids.get(text(&relation["issue"]["id"])),
            ids.get(text(&relation["relatedIssue"]["id"])),
        ) {
            tx.execute(
                "INSERT OR IGNORE INTO relations (issue_id, kind, other_id) VALUES (?1, ?2, ?3)",
                (a, kind, b),
            )?;
            related += 1;
        }
    }
    Ok(related)
}

fn copy_comments(
    tx: &Transaction,
    ids: &HashMap<&str, i64>,
    users: &Users,
    comments: &[Value],
) -> rusqlite::Result<usize> {
    let mut said = 0;
    for comment in comments {
        let Some(issue_id) = ids.get(text(&comment["issue"]["id"])) else {
            continue;
        };
        let created = epoch(text(&comment["createdAt"])).unwrap_or_else(shell::now);
        said += tx.execute(
            "INSERT INTO comments (issue_id, author, body, created_at, updated_at, linear_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (linear_id) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at",
            (issue_id, users.get(&comment["user"]), text(&comment["body"]), created, epoch(text(&comment["updatedAt"])).unwrap_or(created), text(&comment["id"])),
        )?;
    }
    for comment in comments.iter().filter(|c| !text(&c["parent"]["id"]).is_empty()) {
        tx.execute(
            "UPDATE comments SET parent_id = (SELECT id FROM comments WHERE linear_id = ?2) WHERE linear_id = ?1",
            (text(&comment["id"]), text(&comment["parent"]["id"])),
        )?;
    }
    Ok(said)
}

fn copy_customers(
    tx: &Transaction,
    org_id: i64,
    users: &Users,
    ids: &HashMap<&str, i64>,
    customers: &[Value],
    needs: &[Value],
) -> rusqlite::Result<(usize, usize)> {
    let mut local = HashMap::new();
    for customer in customers {
        let (linear_id, name) = (text(&customer["id"]), text(&customer["name"]).trim());
        if name.is_empty() {
            continue;
        }
        let fields = (
            customer["domains"][0].as_str().unwrap_or(""),
            text(&customer["tier"]["displayName"]),
            customer["revenue"].as_f64().unwrap_or(0.0) as i64,
            customer["size"].as_f64().unwrap_or(0.0) as i64,
            users.get(&customer["owner"]),
        );
        let id: Option<i64> = tx
            .query_row("SELECT id FROM customers WHERE linear_id = ?1 OR (org_id = ?2 AND name = ?3 COLLATE NOCASE) ORDER BY linear_id = ?1 DESC", (linear_id, org_id, name), |row| row.get(0))
            .optional()?;
        let id = match id {
            Some(id) => {
                tx.execute(
                    "UPDATE customers SET name = ?2, domain = ?3, tier = ?4, revenue = ?5, size = ?6, owner = ?7, linear_id = ?8 WHERE id = ?1",
                    rusqlite::params![id, name, fields.0, fields.1, fields.2, fields.3, fields.4, linear_id],
                )?;
                id
            }
            None => {
                tx.execute(
                    "INSERT INTO customers (org_id, name, domain, tier, revenue, size, owner, created_at, linear_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    rusqlite::params![org_id, name, fields.0, fields.1, fields.2, fields.3, fields.4, shell::now(), linear_id],
                )?;
                tx.last_insert_rowid()
            }
        };
        local.insert(linear_id, id);
    }
    let mut asked = 0;
    for need in needs {
        let (Some(customer_id), Some(issue_id)) = (local.get(text(&need["customer"]["id"])), ids.get(text(&need["issue"]["id"]))) else {
            continue;
        };
        asked += tx.execute(
            "INSERT INTO customer_requests (customer_id, issue_id, body, author, created_at, linear_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (linear_id) DO UPDATE SET customer_id = excluded.customer_id, issue_id = excluded.issue_id, body = excluded.body",
            (customer_id, issue_id, text(&need["body"]), users.get(&need["creator"]), epoch(text(&need["createdAt"])).unwrap_or_else(shell::now), text(&need["id"])),
        )?;
    }
    Ok((local.len(), asked))
}

fn copy_documents(
    tx: &Transaction,
    org_id: i64,
    users: &Users,
    documents: &[Value],
) -> rusqlite::Result<usize> {
    let mut written = 0;
    for document in documents {
        let created = epoch(text(&document["createdAt"])).unwrap_or_else(shell::now);
        let title = Some(text(&document["title"]))
            .filter(|title| !title.trim().is_empty())
            .unwrap_or("Untitled");
        written += tx.execute(
            "INSERT INTO documents (org_id, title, body, author, created_at, updated_at, linear_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (linear_id) DO UPDATE SET title = excluded.title, body = excluded.body, updated_at = excluded.updated_at WHERE documents.org_id = excluded.org_id",
            (org_id, title, text(&document["content"]), users.get(&document["creator"]), created, epoch(text(&document["updatedAt"])).unwrap_or(created), text(&document["id"])),
        )?;
    }
    Ok(written)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one slice per fetched Linear connection"
)]
fn copy(
    tx: &Transaction,
    org_id: i64,
    users: &Users,
    teams: &[Value],
    plans: &[Value],
    initiatives: &[Value],
    issues: &[Value],
    relations: &[Value],
    comments: &[Value],
    documents: &[Value],
    (customers, needs): &(Vec<Value>, Vec<Value>),
) -> rusqlite::Result<String> {
    let projects = copy_teams(tx, org_id, teams)?;
    let (plans, plan_count, updates) = copy_plans(tx, org_id, &projects, users, plans)?;
    let initiatives = copy_initiatives(tx, org_id, users, &plans, initiatives)?;
    let ids = copy_issues(tx, org_id, &projects, &plans, users, issues)?;
    let related = copy_relations(tx, &ids, relations)?;
    let said = copy_comments(tx, &ids, users, comments)?;
    let written = copy_documents(tx, org_id, users, documents)?;
    let (clients, asked) = copy_customers(tx, org_id, users, &ids, customers, needs)?;
    Ok(format!(
        "imported {} teams, {plan_count} projects, {updates} project updates, {initiatives} initiatives, {} issues, {related} relations, {said} comments, {written} documents, {clients} customers, {asked} customer requests",
        projects.len(),
        ids.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_urls_stop_at_markdown_and_html_delimiters() {
        let text = "![a](https://uploads.linear.app/x/y/z) and <img src=\"https://uploads.linear.app/p/q\"> https://example.com/n";
        assert_eq!(upload_urls(text), ["https://uploads.linear.app/x/y/z", "https://uploads.linear.app/p/q"]);
    }

    #[test]
    fn linear_timestamps_become_epoch_seconds() {
        assert_eq!(epoch("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(epoch("2026-11-13T14:34:00.123Z"), Some(1_794_580_440));
        assert_eq!(epoch("2000-02-29T00:00:00Z"), Some(951_782_400));
        assert_eq!(epoch("yesterday"), None);
    }

    #[test]
    fn capped_nested_connections_are_paged_to_the_end() {
        let first: Vec<Value> = (0..50).map(|n| json!({ "id": format!("u{n}") })).collect();
        let mut project = json!({ "id": "p", "projectUpdates": { "nodes": first, "pageInfo": { "hasNextPage": true } } });
        let fetch = |query: &str, after: &Value| -> Result<Value, String> {
            assert!(query.contains("project(id: \"p\")"));
            let (range, next, cursor) = match after.as_str() {
                None => (0..100, true, "a"),
                Some("a") => (100..130, false, ""),
                Some(other) => return Err(format!("unexpected cursor {other}")),
            };
            let nodes: Vec<Value> = range.map(|n| json!({ "id": format!("u{n}") })).collect();
            Ok(json!({ "data": { "project": { "projectUpdates": { "nodes": nodes, "pageInfo": { "hasNextPage": next, "endCursor": cursor } } } } }))
        };
        rest(&fetch, &mut project, "project", "projectUpdates", "id").unwrap();
        let nodes = project["projectUpdates"]["nodes"].as_array().unwrap();
        assert_eq!((nodes.len(), text(&nodes[129]["id"])), (130, "u129"));
        let mut done = json!({ "id": "q", "projectUpdates": { "nodes": [], "pageInfo": { "hasNextPage": false } } });
        rest(&|_: &str, _: &Value| Err("must not fetch".to_owned()), &mut done, "project", "projectUpdates", "id").unwrap();
    }

    #[test]
    fn linear_state_types_map_to_statuses() {
        assert_eq!(status(&json!({ "type": "duplicate", "name": "Duplicate" })), "duplicate");
        assert_eq!(status(&json!({ "type": "canceled", "name": "Duplicate" })), "duplicate");
        assert_eq!(status(&json!({ "type": "started", "name": "In Review" })), "in_review");
        assert_eq!(status(&json!({ "type": "backlog", "name": "Icebox" })), "backlog");
        assert_eq!(crate::ui::status_name("in_progress"), "In Progress");
        assert_eq!(crate::ui::status_name("on_track"), "On track");
    }

    #[test]
    fn a_rerun_updates_instead_of_duplicating() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        let users = Users(HashMap::from([("ana@x.y".to_owned(), 5)]));
        let teams = [json!({ "id": "t", "key": "eng", "name": "Engineering", "cyclesEnabled": true, "cycleDuration": 2,
            "cycles": { "nodes": [{ "id": "c0", "number": 4, "name": "", "startsAt": "2026-01-19T00:00:00.000Z", "endsAt": "2026-02-02T00:00:00.000Z" }] } })];
        let issue = |title: &str| {
            json!({ "id": "i1", "number": 7, "title": title, "team": { "id": "t" }, "state": { "type": "started", "name": "In Review" },
                    "assignee": { "email": "ANA@x.y" }, "createdAt": "2026-01-01T00:00:00.000Z", "project": { "id": "p", "name": "Launch" }, "projectMilestone": { "id": "m" },
                    "cycle": { "id": "c", "number": 3, "name": "", "startsAt": "2026-01-05T00:00:00.000Z", "endsAt": "2026-01-19T00:00:00.000Z" },
                    "labels": { "nodes": [{ "name": "bug", "color": "#ff0000", "parent": { "name": "Type" } }] } })
        };
        let plans = [json!({ "id": "p", "name": "Launch", "state": "started", "health": "offTrack", "lead": { "email": "ana@x.y" },
            "projectMilestones": { "nodes": [{ "id": "m", "name": "Beta", "targetDate": "2026-02-01" }] },
            "projectUpdates": { "nodes": [{ "id": "u", "body": "slipping", "health": "atRisk", "createdAt": "2026-01-10T00:00:00.000Z" }] } })];
        let initiatives = [json!({ "id": "n", "name": "Grow", "status": "Active", "projects": { "nodes": [{ "id": "p" }] } })];
        for title in ["first", "second"] {
            let customers = (
                vec![json!({ "id": "k", "name": format!("Acme {title}"), "domains": ["acme.com"], "revenue": 5000, "size": 12.0, "tier": { "displayName": "Pro" }, "owner": { "email": "ana@x.y" } })],
                vec![json!({ "id": "need", "body": title, "createdAt": "2026-01-02T00:00:00.000Z", "customer": { "id": "k" }, "issue": { "id": "i1" } }),
                     json!({ "id": "orphan", "body": "project need", "customer": { "id": "k" }, "issue": null })],
            );
            let tx = conn.transaction().unwrap();
            copy(&tx, 1, &users, &teams, &plans, &initiatives, &[issue(title)], &[], &[], &[], &customers).unwrap();
            tx.commit().unwrap();
        }
        let row: (String, i64, String, i64, i64) = conn
            .query_row("SELECT title, number, status, assignee, (SELECT next_number FROM projects) FROM issues", [], |r| r.try_into())
            .unwrap();
        assert_eq!(row, ("second".to_owned(), 7, "in_review".to_owned(), 5, 8));
        assert_eq!(conn.query_row("SELECT name FROM labels", [], |r| r.get::<_, String>(0)).unwrap(), "Type/bug");
        let customer: (String, String, String, i64, i64, i64, String, i64) = conn
            .query_row("SELECT c.name, c.domain, c.tier, c.revenue, c.size, c.owner, r.body, (SELECT count(*) FROM customers) + (SELECT count(*) FROM customer_requests)
                        FROM customers c JOIN customer_requests r ON r.customer_id = c.id", [], |r| r.try_into())
            .unwrap();
        assert_eq!(customer, ("Acme second".to_owned(), "acme.com".to_owned(), "Pro".to_owned(), 5000, 12, 5, "second".to_owned(), 2));
        let linked: (String, String, i64, String, i64) = conn
            .query_row("SELECT p.name, p.status, p.lead, c.starts_on, (SELECT count(*) FROM plans) + (SELECT count(*) FROM cycles) + (SELECT count(*) FROM milestones)
                        FROM issues i JOIN plans p ON p.id = i.plan_id JOIN cycles c ON c.id = i.cycle_id", [], |r| r.try_into())
            .unwrap();
        assert_eq!(linked, ("Launch".to_owned(), "in_progress".to_owned(), 5, "2026-01-05".to_owned(), 3));
        let planned: (String, String, i64, String, i64) = conn
            .query_row("SELECT m.name, p.health, (SELECT count(*) FROM plan_updates), n.status, (SELECT count(*) FROM initiative_plans WHERE plan_id = p.id)
                        FROM issues i JOIN plan_milestones m ON m.id = i.plan_milestone_id JOIN plans p ON p.id = i.plan_id, initiatives n", [], |r| r.try_into())
            .unwrap();
        assert_eq!(planned, ("Beta".to_owned(), "off_track".to_owned(), 1, "active".to_owned(), 1));
        let schedule: (i64, String, i64) = conn
            .query_row("SELECT cycle_weeks, cycle_start, (SELECT count(*) FROM cycles) FROM projects", [], |r| r.try_into())
            .unwrap();
        assert_eq!(schedule, (2, "2026-01-05".to_owned(), 2));
    }
}
