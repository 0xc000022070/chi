use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Ctx, Failure, Role, Shell, secret, sha256_hex, store, web::once};

const USER: &str = "urn:ietf:params:scim:schemas:core:2.0:User";
const GROUP: &str = "urn:ietf:params:scim:schemas:core:2.0:Group";
const LIST: &str = "urn:ietf:params:scim:api:messages:2.0:ListResponse";
const ERROR: &str = "urn:ietf:params:scim:api:messages:2.0:Error";
const VISIBLE: &str = "u.kind = 'human' AND (s.user_id IS NOT NULL OR EXISTS (SELECT 1 FROM memberships m WHERE m.org_id = ?1 AND m.user_id = u.id))";

type Reply = Result<Response, Fail>;

struct Fail(StatusCode, String);

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        reply(
            self.0,
            json!({ "schemas": [ERROR], "status": self.0.as_u16().to_string(), "detail": self.1 }),
        )
    }
}

pub fn routes() -> Router<Shell> {
    Router::new()
        .route("/scim/v2/ServiceProviderConfig", get(config))
        .route("/scim/v2/Users", get(list).post(create))
        .route(
            "/scim/v2/Users/{id}",
            get(read).put(replace).patch(patch).delete(remove),
        )
        .route("/scim/v2/Groups", get(groups).post(create_group))
        .route(
            "/scim/v2/Groups/{id}",
            get(read_group)
                .put(replace_group)
                .patch(patch_group)
                .delete(remove_group),
        )
}

fn reply(status: StatusCode, body: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/scim+json")],
        Json(body),
    )
        .into_response()
}

fn fail(status: StatusCode, detail: &str) -> Fail {
    Fail(status, detail.to_owned())
}

fn db(failure: Failure) -> Fail {
    Fail(failure.0, failure.1)
}

async fn org(shell: &Shell, headers: &HeaderMap) -> Result<i64, Fail> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| fail(StatusCode::UNAUTHORIZED, "a bearer token is required"))?;
    let hash = sha256_hex(token.as_bytes());
    shell
        .db
        .call(move |conn| {
            conn.query_row(
                "SELECT org_id FROM scim_tokens WHERE token_hash = ?1",
                [hash],
                |row| row.get(0),
            )
            .optional()
        })
        .await
        .map_err(db)?
        .ok_or_else(|| fail(StatusCode::UNAUTHORIZED, "unknown token"))
}

fn user(
    conn: &Connection,
    base: &str,
    org_id: i64,
    user_id: i64,
) -> rusqlite::Result<Option<Value>> {
    conn.query_row(
        &format!(
            "SELECT u.email, ifnull(s.external_id, ''), EXISTS (SELECT 1 FROM memberships m WHERE m.org_id = ?1 AND m.user_id = u.id)
             FROM users u LEFT JOIN scim_users s ON s.org_id = ?1 AND s.user_id = u.id WHERE u.id = ?2 AND {VISIBLE}"
        ),
        (org_id, user_id),
        |row| {
            let (email, external, active): (String, String, bool) = (row.get(0)?, row.get(1)?, row.get(2)?);
            Ok(json!({
                "schemas": [USER],
                "id": user_id.to_string(),
                "externalId": external,
                "userName": email,
                "emails": [{ "value": email, "primary": true }],
                "active": active,
                "meta": { "resourceType": "User", "location": format!("{base}/scim/v2/Users/{user_id}") },
            }))
        },
    )
    .optional()
}

async fn config() -> Response {
    reply(
        StatusCode::OK,
        json!({
            "schemas": ["urn:ietf:params:scim:schemas:core:2.0:ServiceProviderConfig"],
            "patch": { "supported": true },
            "bulk": { "supported": false, "maxOperations": 0, "maxPayloadSize": 0 },
            "filter": { "supported": true, "maxResults": 200 },
            "changePassword": { "supported": false },
            "sort": { "supported": false },
            "etag": { "supported": false },
            "authenticationSchemes": [{ "type": "oauthbearertoken", "name": "Bearer token", "description": "The token from chi's settings" }],
        }),
    )
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    filter: String,
    #[serde(default, rename = "startIndex")]
    start: Option<usize>,
    #[serde(default)]
    count: Option<usize>,
}

fn equals(filter: &str) -> Option<(String, String)> {
    let (attribute, value) = filter.split_once(" eq ")?;
    Some((
        attribute.trim().to_lowercase(),
        value.trim().trim_matches('"').to_owned(),
    ))
}

async fn list(State(shell): State<Shell>, headers: HeaderMap, Query(page): Query<Page>) -> Reply {
    let org_id = org(&shell, &headers).await?;
    let (attribute, value) = match page.filter.trim() {
        "" => (String::new(), String::new()),
        filter => equals(filter)
            .ok_or_else(|| fail(StatusCode::BAD_REQUEST, "only eq filters are supported"))?,
    };
    let (start, count, base) = (
        page.start.unwrap_or(1).max(1),
        page.count.unwrap_or(100).min(200),
        shell.url(""),
    );
    let (total, users) = shell
        .db
        .call(move |conn| {
            let ids: Vec<i64> = conn
                .prepare(&format!(
                    "SELECT u.id FROM users u LEFT JOIN scim_users s ON s.org_id = ?1 AND s.user_id = u.id WHERE {VISIBLE}
                     AND (?2 = '' OR (?2 = 'externalid' AND s.external_id = ?3) OR (?2 != 'externalid' AND u.email = ?3 COLLATE NOCASE)) ORDER BY u.id"
                ))?
                .query_map((org_id, &attribute, &value), |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let users = ids.iter().skip(start - 1).take(count).filter_map(|id| user(conn, &base, org_id, *id).transpose()).collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((ids.len(), users))
        })
        .await
        .map_err(db)?;
    Ok(reply(
        StatusCode::OK,
        json!({ "schemas": [LIST], "totalResults": total, "startIndex": start, "itemsPerPage": users.len(), "Resources": users }),
    ))
}

fn active_of(value: &Value) -> Option<bool> {
    value.as_bool().or_else(|| {
        value
            .as_str()
            .and_then(|text| text.to_lowercase().parse().ok())
    })
}

/// Never removes owners or server admins, so an identity provider can't lock the org out.
fn set_active(
    conn: &Connection,
    org_id: i64,
    user_id: i64,
    active: bool,
) -> rusqlite::Result<Result<(), &'static str>> {
    if active {
        conn.execute("INSERT OR IGNORE INTO memberships (user_id, org_id, role) VALUES (?1, ?2, 'maintainer')", (user_id, org_id))?;
        return Ok(Ok(()));
    }
    let protected: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM memberships WHERE org_id = ?1 AND user_id = ?2 AND role = 'owner') OR EXISTS (SELECT 1 FROM users WHERE id = ?2 AND admin = 1)",
        (org_id, user_id),
        |row| row.get(0),
    )?;
    if protected {
        return Ok(Err("owners are managed in chi"));
    }
    store::set_role(conn, org_id, user_id, None)?;
    Ok(Ok(()))
}

async fn create(State(shell): State<Shell>, headers: HeaderMap, Json(body): Json<Value>) -> Reply {
    let org_id = org(&shell, &headers).await?;
    let email = body["userName"]
        .as_str()
        .or_else(|| body["emails"][0]["value"].as_str())
        .map(|email| email.trim().to_lowercase())
        .filter(|email| email.contains('@') && email.len() <= 200)
        .ok_or_else(|| fail(StatusCode::BAD_REQUEST, "userName must be an email"))?;
    let (active, external, base) = (
        active_of(&body["active"]).unwrap_or(true),
        body["externalId"].as_str().unwrap_or("").to_owned(),
        shell.url(""),
    );
    let mail = email.clone();
    let created = shell
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let user_id = store::ensure_user(&tx, &mail, "human")?;
            if tx.execute("INSERT OR IGNORE INTO scim_users (org_id, user_id, external_id) VALUES (?1, ?2, ?3)", (org_id, user_id, &external))? == 0 {
                return Ok(None);
            }
            if active {
                set_active(&tx, org_id, user_id, true)?.ok();
            }
            let resource = user(&tx, &base, org_id, user_id)?;
            tx.commit()?;
            Ok(resource)
        })
        .await
        .map_err(db)?
        .ok_or_else(|| fail(StatusCode::CONFLICT, "this user is already provisioned"))?;
    shell
        .audit(Some(org_id), None, "scim provisioned", email, &headers)
        .await
        .map_err(db)?;
    Ok(reply(StatusCode::CREATED, created))
}

type Lookup = fn(&Connection, &str, i64, i64) -> rusqlite::Result<Option<Value>>;

async fn fetch(
    shell: &Shell,
    headers: &HeaderMap,
    id: i64,
    lookup: Lookup,
    missing: &str,
) -> Reply {
    let (org_id, base) = (org(shell, headers).await?, shell.url(""));
    let found = shell
        .db
        .call(move |conn| lookup(conn, &base, org_id, id))
        .await
        .map_err(db)?;
    found
        .map(|resource| reply(StatusCode::OK, resource))
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, missing))
}

async fn read(State(shell): State<Shell>, headers: HeaderMap, Path(id): Path<i64>) -> Reply {
    fetch(&shell, &headers, id, user, "no such user").await
}

async fn update(
    shell: &Shell,
    headers: &HeaderMap,
    id: i64,
    active: Option<bool>,
    external: Option<String>,
) -> Reply {
    let (org_id, base) = (org(shell, headers).await?, shell.url(""));
    let (resource, email) = shell
        .db
        .call(move |conn| apply(conn, &base, org_id, id, active, external))
        .await
        .map_err(db)?
        .map_err(|message| {
            fail(
                if message == "no such user" {
                    StatusCode::NOT_FOUND
                } else {
                    StatusCode::BAD_REQUEST
                },
                message,
            )
        })?;
    if let Some(active) = active {
        shell
            .audit(
                Some(org_id),
                None,
                if active {
                    "scim provisioned"
                } else {
                    "scim deprovisioned"
                },
                email,
                headers,
            )
            .await
            .map_err(db)?;
    }
    Ok(reply(StatusCode::OK, resource.unwrap_or(Value::Null)))
}

type Applied = Result<(Option<Value>, String), &'static str>;

fn apply(
    conn: &mut Connection,
    base: &str,
    org_id: i64,
    id: i64,
    active: Option<bool>,
    external: Option<String>,
) -> rusqlite::Result<Applied> {
    let tx = conn.transaction()?;
    if user(&tx, base, org_id, id)?.is_none() {
        return Ok(Err("no such user"));
    }
    tx.execute(
        "INSERT OR IGNORE INTO scim_users (org_id, user_id) VALUES (?1, ?2)",
        (org_id, id),
    )?;
    if let Some(external) = external {
        tx.execute(
            "UPDATE scim_users SET external_id = ?3 WHERE org_id = ?1 AND user_id = ?2",
            (org_id, id, external),
        )?;
    }
    if let Some(active) = active
        && let Err(message) = set_active(&tx, org_id, id, active)?
    {
        return Ok(Err(message));
    }
    let resource = user(&tx, base, org_id, id)?;
    tx.commit()?;
    Ok(Ok((resource, store::email_of(conn, id)?)))
}

async fn replace(
    State(shell): State<Shell>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Reply {
    let external = body["externalId"].as_str().map(str::to_owned);
    update(
        &shell,
        &headers,
        id,
        Some(active_of(&body["active"]).unwrap_or(true)),
        external,
    )
    .await
}

fn changes(body: &Value) -> (Option<bool>, Option<String>) {
    let (mut active, mut external) = (None, None);
    for operation in body["Operations"].as_array().into_iter().flatten() {
        if !matches!(
            operation["op"].as_str().map(str::to_lowercase).as_deref(),
            Some("replace" | "add")
        ) {
            continue;
        }
        let value = &operation["value"];
        match operation["path"].as_str().map(str::to_lowercase).as_deref() {
            Some("active") => active = active_of(value),
            Some("externalid") => external = value.as_str().map(str::to_owned),
            None => {
                active = active_of(&value["active"]).or(active);
                external = value["externalId"].as_str().map(str::to_owned).or(external);
            }
            // ignored: other attributes are not stored in chi
            _ => {}
        }
    }
    (active, external)
}

async fn patch(
    State(shell): State<Shell>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Reply {
    let (active, external) = changes(&body);
    update(&shell, &headers, id, active, external).await
}

async fn remove(State(shell): State<Shell>, headers: HeaderMap, Path(id): Path<i64>) -> Reply {
    update(&shell, &headers, id, Some(false), None).await?;
    let org_id = org(&shell, &headers).await?;
    shell
        .db
        .call(move |conn| {
            conn.execute(
                "DELETE FROM scim_users WHERE org_id = ?1 AND user_id = ?2",
                (org_id, id),
            )
        })
        .await
        .map_err(db)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

fn group(conn: &Connection, base: &str, org_id: i64, id: i64) -> rusqlite::Result<Option<Value>> {
    let Some((name, external)) = conn
        .query_row(
            "SELECT display_name, external_id FROM scim_groups WHERE id = ?1 AND org_id = ?2",
            (id, org_id),
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let members = conn
        .prepare("SELECT m.user_id, u.email FROM scim_group_members m JOIN users u ON u.id = m.user_id WHERE m.group_id = ?1 ORDER BY m.user_id")?
        .query_map([id], |row| {
            let (user_id, email): (i64, String) = (row.get(0)?, row.get(1)?);
            Ok(json!({ "value": user_id.to_string(), "display": email, "$ref": format!("{base}/scim/v2/Users/{user_id}") }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Some(json!({
        "schemas": [GROUP],
        "id": id.to_string(),
        "externalId": external,
        "displayName": name,
        "members": members,
        "meta": { "resourceType": "Group", "location": format!("{base}/scim/v2/Groups/{id}") },
    })))
}

async fn groups(State(shell): State<Shell>, headers: HeaderMap, Query(page): Query<Page>) -> Reply {
    let org_id = org(&shell, &headers).await?;
    let (attribute, value) = match page.filter.trim() {
        "" => (String::new(), String::new()),
        filter => equals(filter)
            .ok_or_else(|| fail(StatusCode::BAD_REQUEST, "only eq filters are supported"))?,
    };
    let (start, count, base) = (
        page.start.unwrap_or(1).max(1),
        page.count.unwrap_or(100).min(200),
        shell.url(""),
    );
    let (total, found) = shell
        .db
        .call(move |conn| {
            let ids: Vec<i64> = conn
                .prepare(
                    "SELECT id FROM scim_groups WHERE org_id = ?1 AND (?2 = '' OR (?2 = 'externalid' AND external_id = ?3) OR (?2 != 'externalid' AND display_name = ?3)) ORDER BY id",
                )?
                .query_map((org_id, &attribute, &value), |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let found = ids.iter().skip(start - 1).take(count).filter_map(|id| group(conn, &base, org_id, *id).transpose()).collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((ids.len(), found))
        })
        .await
        .map_err(db)?;
    Ok(reply(
        StatusCode::OK,
        json!({ "schemas": [LIST], "totalResults": total, "startIndex": start, "itemsPerPage": found.len(), "Resources": found }),
    ))
}

#[derive(Default, Debug, PartialEq)]
struct Edit {
    name: Option<String>,
    external: Option<String>,
    members: Option<Vec<i64>>,
    add: Vec<i64>,
    remove: Vec<i64>,
}

fn ids(value: &Value) -> Vec<i64> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|member| {
            member["value"]
                .as_str()
                .and_then(|id| id.parse().ok())
                .or_else(|| member["value"].as_i64())
        })
        .collect()
}

fn attributes(edit: &mut Edit, path: Option<&str>, value: &Value) {
    match path {
        Some("displayname") => edit.name = value.as_str().map(str::to_owned),
        Some("externalid") => edit.external = value.as_str().map(str::to_owned),
        None => {
            edit.name = value["displayName"]
                .as_str()
                .map(str::to_owned)
                .or(edit.name.take());
            edit.external = value["externalId"]
                .as_str()
                .map(str::to_owned)
                .or(edit.external.take());
        }
        // ignored: other attributes are not stored in chi
        _ => {}
    }
}

fn group_changes(body: &Value) -> Edit {
    let mut edit = Edit::default();
    for operation in body["Operations"].as_array().into_iter().flatten() {
        let (op, path, value) = (
            operation["op"].as_str().unwrap_or("").to_lowercase(),
            operation["path"].as_str().map(str::to_lowercase),
            &operation["value"],
        );
        let filtered: Option<i64> = path
            .as_deref()
            .and_then(|path| path.strip_prefix("members["))
            .and_then(|inner| equals(inner.trim_end_matches(']')))
            .and_then(|(_, id)| id.parse().ok());
        match (op.as_str(), path.as_deref()) {
            ("add", Some("members")) => edit.add.extend(ids(value)),
            ("replace", Some("members")) => edit.members = Some(ids(value)),
            ("remove", Some("members")) if ids(value).is_empty() => edit.members = Some(Vec::new()),
            ("remove", Some("members")) => edit.remove.extend(ids(value)),
            ("remove", _) => edit.remove.extend(filtered),
            ("add" | "replace", path) => attributes(&mut edit, path, value),
            // ignored: unknown operations change nothing
            _ => {}
        }
    }
    edit
}

const TAKEN: &str = "a group with this name already exists";

fn name_group(
    tx: &Connection,
    org_id: i64,
    id: Option<i64>,
    edit: &Edit,
) -> rusqlite::Result<Result<i64, &'static str>> {
    let id = match id {
        Some(id)
            if tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM scim_groups WHERE id = ?1 AND org_id = ?2)",
                (id, org_id),
                |row| row.get(0),
            )? =>
        {
            id
        }
        Some(_) => return Ok(Err("no such group")),
        None if tx.execute(
            "INSERT OR IGNORE INTO scim_groups (org_id, display_name) VALUES (?1, ?2)",
            (org_id, edit.name.as_deref().unwrap_or("")),
        )? == 0 =>
        {
            return Ok(Err(TAKEN));
        }
        None => tx.last_insert_rowid(),
    };
    if let Some(name) = &edit.name {
        if tx.query_row("SELECT EXISTS (SELECT 1 FROM scim_groups WHERE org_id = ?1 AND display_name = ?2 AND id != ?3)", (org_id, name, id), |row| row.get(0))? {
            return Ok(Err(TAKEN));
        }
        tx.execute(
            "UPDATE scim_groups SET display_name = ?2 WHERE id = ?1",
            (id, name),
        )?;
    }
    if let Some(external) = &edit.external {
        tx.execute(
            "UPDATE scim_groups SET external_id = ?2 WHERE id = ?1",
            (id, external),
        )?;
    }
    Ok(Ok(id))
}

fn write_group(
    conn: &mut Connection,
    org_id: i64,
    id: Option<i64>,
    edit: Edit,
) -> rusqlite::Result<Result<i64, &'static str>> {
    let tx = conn.transaction()?;
    let id = match name_group(&tx, org_id, id, &edit)? {
        Ok(id) => id,
        Err(message) => return Ok(Err(message)),
    };
    if edit.members.is_some() {
        tx.execute("DELETE FROM scim_group_members WHERE group_id = ?1", [id])?;
    }
    for user in edit.members.iter().flatten().chain(&edit.add) {
        tx.execute(
            &format!("INSERT OR IGNORE INTO scim_group_members (group_id, user_id) SELECT ?2, u.id FROM users u LEFT JOIN scim_users s ON s.org_id = ?1 AND s.user_id = u.id WHERE u.id = ?3 AND {VISIBLE}"),
            (org_id, id, user),
        )?;
    }
    for user in &edit.remove {
        tx.execute(
            "DELETE FROM scim_group_members WHERE group_id = ?1 AND user_id = ?2",
            (id, user),
        )?;
    }
    tx.commit()?;
    Ok(Ok(id))
}

async fn save_group(shell: &Shell, headers: &HeaderMap, id: Option<i64>, edit: Edit) -> Reply {
    let (org_id, base) = (org(shell, headers).await?, shell.url(""));
    if edit
        .name
        .as_deref()
        .is_some_and(|name| name.trim().is_empty() || name.len() > 200)
    {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "displayName must be 1 to 200 characters",
        ));
    }
    let resource = shell
        .db
        .call(move |conn| {
            Ok(write_group(conn, org_id, id, edit)?.map(|id| group(conn, &base, org_id, id)))
        })
        .await
        .map_err(db)?
        .map_err(|message| {
            fail(
                if message == TAKEN {
                    StatusCode::CONFLICT
                } else {
                    StatusCode::NOT_FOUND
                },
                message,
            )
        })?
        .map_err(|error| fail(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()))?;
    shell.publish(org_id, "scim-groups");
    Ok(reply(
        if id.is_none() {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        resource.unwrap_or(Value::Null),
    ))
}

async fn create_group(
    State(shell): State<Shell>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Reply {
    let name = body["displayName"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| fail(StatusCode::BAD_REQUEST, "displayName is required"))?;
    let edit = Edit {
        name: Some(name),
        external: body["externalId"].as_str().map(str::to_owned),
        members: Some(ids(&body["members"])),
        ..Edit::default()
    };
    save_group(&shell, &headers, None, edit).await
}

async fn read_group(State(shell): State<Shell>, headers: HeaderMap, Path(id): Path<i64>) -> Reply {
    fetch(&shell, &headers, id, group, "no such group").await
}

async fn replace_group(
    State(shell): State<Shell>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Reply {
    let edit = Edit {
        name: body["displayName"].as_str().map(str::to_owned),
        external: body["externalId"].as_str().map(str::to_owned),
        members: Some(ids(&body["members"])),
        ..Edit::default()
    };
    save_group(&shell, &headers, Some(id), edit).await
}

async fn patch_group(
    State(shell): State<Shell>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Reply {
    save_group(&shell, &headers, Some(id), group_changes(&body)).await
}

async fn remove_group(
    State(shell): State<Shell>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Reply {
    let org_id = org(&shell, &headers).await?;
    let removed = shell
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM scim_group_members WHERE group_id IN (SELECT id FROM scim_groups WHERE id = ?1 AND org_id = ?2)", (id, org_id))?;
            let removed = tx.execute("DELETE FROM scim_groups WHERE id = ?1 AND org_id = ?2", (id, org_id))?;
            tx.commit()?;
            Ok(removed)
        })
        .await
        .map_err(db)?;
    if removed == 0 {
        return Err(fail(StatusCode::NOT_FOUND, "no such group"));
    }
    shell.publish(org_id, "scim-groups");
    Ok(StatusCode::NO_CONTENT.into_response())
}

impl Shell {
    pub async fn scim_groups(&self, org_id: i64) -> Result<Vec<(String, Vec<i64>)>, Failure> {
        self.db
            .call(move |conn| {
                let names: Vec<(i64, String)> =
                    conn.prepare("SELECT id, display_name FROM scim_groups WHERE org_id = ?1")?.query_map([org_id], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
                names
                    .into_iter()
                    .map(|(id, name)| {
                        let members = conn
                            .prepare("SELECT m.user_id FROM scim_group_members m JOIN memberships o ON o.user_id = m.user_id AND o.org_id = ?2 WHERE m.group_id = ?1")?
                            .query_map((id, org_id), |row| row.get(0))?
                            .collect::<rusqlite::Result<_>>()?;
                        Ok((name, members))
                    })
                    .collect()
            })
            .await
    }
}

pub(crate) async fn enabled(shell: &Shell, org_id: i64) -> Result<bool, Failure> {
    shell
        .db
        .call(move |conn| {
            conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM scim_tokens WHERE org_id = ?1)",
                [org_id],
                |row| row.get(0),
            )
        })
        .await
}

pub(crate) async fn rotate(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    ctx.require(Role::Owner)?;
    let (token, org_id) = (secret(), ctx.org_id);
    let hash = sha256_hex(token.as_bytes());
    shell
        .db
        .call(move |conn| conn.execute("INSERT INTO scim_tokens (org_id, token_hash) VALUES (?1, ?2) ON CONFLICT (org_id) DO UPDATE SET token_hash = ?2", (org_id, hash)))
        .await?;
    shell
        .audit(
            Some(org_id),
            Some(ctx.user_id),
            "scim token rotated",
            String::new(),
            &headers,
        )
        .await?;
    Ok(once(
        &ctx,
        "SCIM token",
        &format!(
            "SCIM base URL: {}. Bearer token below; any older one stopped working.",
            shell.url("/scim/v2")
        ),
        &token,
    ))
}

pub(crate) async fn disable(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    headers: HeaderMap,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Owner)?;
    let org_id = ctx.org_id;
    shell
        .db
        .call(move |conn| conn.execute("DELETE FROM scim_tokens WHERE org_id = ?1", [org_id]))
        .await?;
    shell
        .audit(
            Some(org_id),
            Some(ctx.user_id),
            "scim disabled",
            String::new(),
            &headers,
        )
        .await?;
    Ok(Redirect::to(&ctx.href("/settings")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_reads_okta_and_entra_shapes() {
        let okta = json!({ "Operations": [{ "op": "replace", "value": { "active": false, "externalId": "00u1" } }] });
        let entra = json!({ "Operations": [{ "op": "Replace", "path": "active", "value": "False" }, { "op": "Remove", "path": "active" }] });
        assert_eq!(changes(&okta), (Some(false), Some("00u1".to_owned())));
        assert_eq!(changes(&entra), (Some(false), None));
        assert_eq!(
            equals(r#"userName eq "a@b.co""#),
            Some(("username".to_owned(), "a@b.co".to_owned()))
        );
    }

    #[test]
    fn group_patch_reads_okta_and_entra_shapes() {
        let okta = json!({ "Operations": [{ "op": "replace", "value": { "id": "4", "displayName": "ENG" } }, { "op": "add", "path": "members", "value": [{ "value": "7" }] }] });
        let entra = json!({ "Operations": [{ "op": "Remove", "path": "members[value eq \"7\"]" }, { "op": "Remove", "path": "members", "value": [{ "value": "8" }] }] });
        assert_eq!(
            group_changes(&okta),
            Edit {
                name: Some("ENG".to_owned()),
                add: vec![7],
                ..Edit::default()
            }
        );
        assert_eq!(
            group_changes(&entra),
            Edit {
                remove: vec![7, 8],
                ..Edit::default()
            }
        );
        assert_eq!(
            group_changes(&json!({ "Operations": [{ "op": "remove", "path": "members" }] }))
                .members,
            Some(Vec::new())
        );
    }

    #[test]
    fn owners_and_admins_survive_deprovisioning() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        conn.execute_batch(
            "INSERT INTO orgs VALUES (1, 'a', 'A');
             INSERT INTO users (id, email, admin, created_at) VALUES (1, 'o@x', 0, 0), (2, 'm@x', 0, 0), (3, 'r@x', 1, 0);
             INSERT INTO memberships VALUES (1, 1, 'owner'), (2, 1, 'maintainer'), (3, 1, 'viewer');",
        )
        .unwrap();
        assert!(set_active(&conn, 1, 1, false).unwrap().is_err());
        assert!(set_active(&conn, 1, 3, false).unwrap().is_err());
        assert!(set_active(&conn, 1, 2, false).unwrap().is_ok());
        let members: i64 = conn
            .query_row("SELECT count(*) FROM memberships", [], |row| row.get(0))
            .unwrap();
        assert_eq!(members, 2);
    }
}
