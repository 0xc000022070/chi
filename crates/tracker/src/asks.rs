use axum::{
    Form, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::get,
};
use maud::html;
use rusqlite::OptionalExtension;
use serde::Deserialize;
use shell::{Failure, client_ip, hub_page};

use crate::{Changes, Tracker};

#[derive(Deserialize)]
struct Ask {
    email: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    website: String,
}

pub fn routes() -> Router<Tracker> {
    Router::new().route("/forms/{token}", get(page).post(submit))
}

async fn team(tracker: &Tracker, token: String) -> Result<(i64, String, String), Failure> {
    tracker
        .db
        .call(move |conn| {
            conn.query_row("SELECT org_id, prefix, name FROM projects WHERE intake_token = ?1 AND intake_token != ''", [token], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()
        })
        .await?
        .ok_or_else(Failure::not_found)
}

async fn page(State(tracker): State<Tracker>, Path(token): Path<String>) -> Result<Html<String>, Failure> {
    let (_, _, name) = team(&tracker, token).await?;
    Ok(hub_page(
        &format!("Request to {name}"),
        false,
        html! {
            div.gate {
            h1 { "Request to " (name) }
            form.stack method="post" {
                label { "Your email" input type="email" name="email" required maxlength="200"; }
                label { "Title" input name="title" required maxlength="200"; }
                label { "Details" textarea name="description" rows="8" maxlength="10000" {} }
                input type="text" name="website" hidden tabindex="-1" autocomplete="off" aria-hidden="true";
                button.primary { "Send request" }
            }
            }
        },
    ))
}

async fn submit(State(tracker): State<Tracker>, Path(token): Path<String>, headers: HeaderMap, Form(ask): Form<Ask>) -> Result<Html<String>, Failure> {
    let (org_id, prefix, name) = team(&tracker, token).await?;
    if !tracker.asks.allow(&client_ip(&headers)) {
        return Err(Failure::new(StatusCode::TOO_MANY_REQUESTS, "too many requests, wait a few minutes"));
    }
    let (email, title) = (ask.email.trim(), ask.title.trim());
    if !email.contains('@') || email.len() > 200 || title.is_empty() || title.chars().count() > 200 || ask.description.len() > 10_000 {
        return Err(Failure::bad_request("an email, a title up to 200 characters and details up to 10000 are required"));
    }
    let thanks = hub_page("Request sent", false, html! { div.gate { h1 { "Thanks" } p.dim { "Your request reached " (name) "." } } });
    if !ask.website.is_empty() {
        return Ok(thanks);
    }
    let changes = Changes {
        title: Some(title.to_owned()),
        description: Some(format!("{}\n\nRequested by {email} through the intake form.", ask.description.trim())),
        status: Some("triage".to_owned()),
        project: Some(prefix),
        ..Changes::default()
    };
    tracker.write(org_id, None, "intake@forms", None, changes, None).await?;
    Ok(thanks)
}
