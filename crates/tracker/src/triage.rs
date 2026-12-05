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
