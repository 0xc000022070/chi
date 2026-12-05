use rusqlite::{Connection, OptionalExtension, types::Value};

use crate::{
    Changes, PRIORITIES, People, query,
    store::{self, ISSUE_FROM, Problem, Saved},
};

pub fn parse(text: &str, who: &People) -> Result<Vec<(String, Changes)>, String> {
    let mut rules = Vec::new();
    for (n, line) in text.lines().enumerate().map(|(n, line)| (n + 1, line.trim())).filter(|(_, line)| !line.is_empty()) {
        let (filter, actions) = line.split_once("=>").ok_or(format!("rule {n}: write <filter> => <actions>"))?;
        let filter = filter.trim();
        if filter.is_empty() {
            return Err(format!("rule {n}: the filter is empty"));
        }
        query::compile(filter, 0, who).map_err(|error| format!("rule {n}: {error}"))?;
        let then = actions_of(actions, who).map_err(|error| format!("rule {n}: {error}"))?;
        rules.push((filter.to_owned(), then));
    }
    Ok(rules)
}

fn actions_of(actions: &str, who: &People) -> Result<Changes, String> {
    let mut then = Changes::default();
    for token in actions.split_whitespace() {
        let (key, value) = token.split_once(':').filter(|(_, value)| !value.is_empty()).ok_or(format!("{token} is not key:value"))?;
        match key {
            "assignee" => then.assignee = Some(who.find(value.trim_start_matches('@')).ok_or(format!("no one called {value}"))?.email.clone()),
            "priority" if PRIORITIES.contains(&value) => then.priority = Some(value.to_owned()),
            "priority" => return Err(format!("priority is one of {}", PRIORITIES.join(", "))),
            "label" => then.labels.get_or_insert_default().push(value.to_owned()),
            "team" => then.project = Some(value.to_owned()),
            _ => return Err(format!("{key} is not assignee, priority, label or team")),
        }
    }
    if then.assignee.is_none() && then.priority.is_none() && then.labels.is_none() && then.project.is_none() {
        return Err("a rule needs at least one action".to_owned());
    }
    Ok(then)
}

pub fn route(tx: &Connection, org_id: i64, who: &People, mut saved: Saved) -> Result<Saved, Problem> {
    if !saved.created || saved.issue.status != "triage" {
        return Ok(saved);
    }
    let id = saved.issue.id;
    let text: String = tx.query_row("SELECT triage_rules FROM projects WHERE id = ?1", [saved.issue.project_id], |row| row.get(0))?;
    for (filter, mut then) in parse(&text, who).unwrap_or_default() {
        let Ok(compiled) = query::compile(&filter, 0, who) else { continue };
        let params = [Value::from(org_id), Value::from(id)].into_iter().chain(compiled.params);
        let matched: Option<i64> = tx
            .query_row(&format!("SELECT 1 {ISSUE_FROM} WHERE i.org_id = ? AND i.id = ? AND {}", compiled.condition), rusqlite::params_from_iter(params), |row| row.get(0))
            .optional()?;
        if matched.is_none() {
            continue;
        }
        if let Some(labels) = &mut then.labels {
            labels.extend(saved.issue.labels.iter().cloned());
        }
        tx.execute_batch("SAVEPOINT rule")?;
        match store::save(tx, org_id, None, who, Some(id), then, None) {
            Ok(next) => {
                tx.execute_batch("RELEASE rule")?;
                saved.assigned = next.assigned.or(saved.assigned);
                saved.issue = next.issue;
            }
            Err(_) => tx.execute_batch("ROLLBACK TO rule; RELEASE rule")?,
        }
        break;
    }
    Ok(saved)
}

#[derive(Default)]
pub struct Hint {
    pub similar: Vec<store::Issue>,
    pub assignee: Option<i64>,
    pub labels: Vec<String>,
}

pub fn hint(conn: &Connection, org_id: i64, issue: &store::Issue, viewer: i64) -> rusqlite::Result<Hint> {
    let words: Vec<String> = issue.title.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3).map(|w| format!("\"{}\"", w.to_lowercase())).collect();
    if words.is_empty() {
        return Ok(Hint::default());
    }
    let ids: Vec<i64> = conn
        .prepare("SELECT rowid FROM issues_fts WHERE issues_fts MATCH ?1 AND rowid != ?2 ORDER BY rank LIMIT 200")?
        .query_map((words.join(" OR "), issue.id), |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if ids.is_empty() {
        return Ok(Hint::default());
    }
    let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let mut similar = store::issues(conn, org_id, &format!("i.id IN ({list}) AND i.archived_at IS NULL AND {}", store::visible(viewer)), Vec::new(), "i.id", 200)?;
    similar.sort_by_key(|found| ids.iter().position(|id| *id == found.id));
    similar.truncate(5);
    let assignee = issue.assignee.is_none().then(|| most(similar.iter().filter_map(|s| s.assignee), 1)).flatten();
    let mut labels: Vec<String> = Vec::new();
    for label in similar.iter().flat_map(|s| s.labels.iter()) {
        let seen = similar.iter().filter(|s| s.labels.contains(label)).count();
        if seen >= 2 && !issue.labels.contains(label) && !labels.contains(label) {
            labels.push(label.clone());
        }
    }
    Ok(Hint { similar, assignee, labels })
}

fn most(values: impl Iterator<Item = i64>, at_least: usize) -> Option<i64> {
    let all: Vec<i64> = values.collect();
    let best = all.iter().copied().max_by_key(|value| (all.iter().filter(|other| *other == value).count(), -value))?;
    (all.iter().filter(|value| **value == best).count() >= at_least).then_some(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Person, store::atomic};

    fn create(conn: &mut Connection, who: &People, json: serde_json::Value) -> store::Issue {
        let changes: Changes = serde_json::from_value(json).unwrap();
        atomic(conn, |tx| {
            let saved = store::save(tx, 1, Some(5), who, None, changes, None)?;
            route(tx, 1, who, saved)
        })
        .unwrap()
        .ok()
        .unwrap()
        .issue
    }

    #[test]
    fn hints_find_similar_issues_and_their_common_assignee_and_labels() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        crate::migrate_conn(&conn).unwrap();
        conn.execute_batch("INSERT INTO projects (id, org_id, prefix, name, created_at) VALUES (1, 1, 'ENG', 'Eng', 0)").unwrap();
        let who = People(vec![Person { id: 5, email: "ana@x.y".to_owned(), agent: false }, Person { id: 6, email: "bo@x.y".to_owned(), agent: false }]);
        create(&mut conn, &who, serde_json::json!({ "title": "Login page crashes on Safari", "project": "ENG", "assignee": "ana@x.y", "labels": ["bug", "web"] }));
        create(&mut conn, &who, serde_json::json!({ "title": "Login button crashes", "project": "ENG", "assignee": "ana@x.y", "labels": ["bug"] }));
        create(&mut conn, &who, serde_json::json!({ "title": "Billing export", "project": "ENG", "assignee": "bo@x.y", "labels": ["bug"] }));
        let fresh = create(&mut conn, &who, serde_json::json!({ "title": "login crashes!", "status": "triage", "project": "ENG" }));
        let got = hint(&conn, 1, &fresh, 5).unwrap();
        assert_eq!(got.similar.iter().map(|s| s.number).collect::<Vec<_>>(), [2, 1]);
        assert_eq!((got.assignee, got.labels.as_slice()), (Some(5), &["bug".to_owned()][..]));
        let blank = create(&mut conn, &who, serde_json::json!({ "title": "?!", "status": "triage", "project": "ENG" }));
        assert!(hint(&conn, 1, &blank, 5).unwrap().similar.is_empty());
    }

    #[test]
    fn first_matching_rule_routes_new_triage_issues() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        crate::migrate_conn(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO projects (id, org_id, prefix, name, created_at, triage_rules) VALUES
             (1, 1, 'ENG', 'Eng', 0, 'label:ghost => team:NOPE
label:bug => assignee:ana priority:urgent label:p0 team:OPS
label:bug => priority:low'),
             (2, 1, 'OPS', 'Ops', 0, '')",
        )
        .unwrap();
        let who = People(vec![Person { id: 5, email: "ana@x.y".to_owned(), agent: false }]);
        let routed = create(&mut conn, &who, serde_json::json!({ "title": "crash", "status": "triage", "project": "ENG", "labels": ["bug"] }));
        assert_eq!((routed.project.as_str(), routed.priority, routed.assignee), ("Ops", 1, Some(5)));
        assert_eq!(routed.labels.len(), 2);
        let ghost = create(&mut conn, &who, serde_json::json!({ "title": "boo", "status": "triage", "project": "ENG", "labels": ["ghost"] }));
        assert_eq!(ghost.project, "Eng");
        let plain = create(&mut conn, &who, serde_json::json!({ "title": "idea", "status": "triage", "project": "ENG" }));
        assert_eq!((plain.project.as_str(), plain.assignee), ("Eng", None));
        let backlog = create(&mut conn, &who, serde_json::json!({ "title": "bug", "status": "backlog", "project": "ENG", "labels": ["bug"] }));
        assert_eq!(backlog.project, "Eng");
        assert!(parse("label:bug", &who).is_err());
        assert!(parse("label:bug => owner:ana", &who).is_err());
        assert!(parse("label:bug => assignee:nobody", &who).is_err());
        assert!(parse("label:bug => priority:huge", &who).is_err());
        assert_eq!(parse("\nlabel:bug => label:a label:b\n", &who).unwrap()[0].1.labels, Some(vec!["a".to_owned(), "b".to_owned()]));
    }
}
