use std::collections::HashMap;

use agents::Request;
use axum::{
    Extension, Form, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use maud::{Markup, PreEscaped, html};
use rusqlite::{Connection, OptionalExtension, Result};
use serde::Deserialize;
use shell::{Ctx, Failure, Item, Role, markdown, now, when};

use crate::{
    People, Tracker, describe,
    store::{self, Comment, Event, Issue},
};

const MAX_NOTE: usize = 2000;
pub const CHEVRON: &str = r#"<svg viewBox="0 0 16 16" aria-hidden="true"><path d="m4 6 4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;
const PEEK: &str = "const p=this.parentNode,o=p.classList.toggle('open'),s=this.dataset.src;this.setAttribute('aria-expanded',o);if(s){delete this.dataset.src;fetch(s).then(r=>r.ok?r.text():Promise.reject()).then(h=>p.insertAdjacentHTML('beforeend',h),()=>this.dataset.src=s)}";
const BRIEF_SYSTEM: &str = "You brief a teammate who just opened the chi issue tracker after being away. \
Lead with what they are asked to do, then what changed. At most six short Markdown bullets, refer to issues by their ids, no preamble.";

pub fn routes() -> Router<Tracker> {
    Router::new()
        .route("/issues/{key}/ping", post(ping))
        .route("/issues/{key}/unread", post(unread))
        .route("/pings/{id}/done", post(done))
        .route("/catchup/read", post(read_all))
        .route("/catchup/brief", get(brief))
        .route("/issues/{key}/peek", get(glance))
}

pub struct Ping {
    pub id: i64,
    pub issue_id: i64,
    pub sender: i64,
    pub target: i64,
    pub note: String,
    pub at: i64,
}

pub struct News {
    pub issue: Issue,
    pub said: Vec<Comment>,
    pub did: Vec<Event>,
}

pub struct Peek {
    pub unread: bool,
    pub body: Markup,
}

#[derive(Default)]
pub struct Attention {
    pub waiting: Vec<Item>,
    pub asked: Vec<Item>,
    pub unread: Vec<Item>,
    pub catchup: Option<Markup>,
}

pub fn seen(conn: &Connection, issue_id: i64, user: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO reads (user_id, issue_id, at, unread) VALUES (?1, ?2, ?3, 0)
         ON CONFLICT (user_id, issue_id) DO UPDATE SET at = excluded.at, unread = 0",
        (user, issue_id, now()),
    )
    .map(drop)
}

pub fn answered(conn: &Connection, issue_id: i64, user: Option<i64>) -> Result<()> {
    let Some(user) = user else { return Ok(()) };
    conn.execute(
        "UPDATE pings SET done_at = ?3 WHERE issue_id = ?1 AND target = ?2 AND done_at IS NULL",
        (issue_id, user, now()),
    )
    .map(drop)
}

fn ping_row(row: &rusqlite::Row) -> Result<Ping> {
    Ok(Ping { id: row.get(0)?, issue_id: row.get(1)?, sender: row.get(2)?, target: row.get(3)?, note: row.get(4)?, at: row.get(5)? })
}

pub fn open(conn: &Connection, issue_id: i64) -> Result<Vec<Ping>> {
    conn.prepare("SELECT id, issue_id, sender, target, note, created_at FROM pings WHERE issue_id = ?1 AND done_at IS NULL ORDER BY created_at")?
        .query_map([issue_id], ping_row)?
        .collect()
}

fn pings(conn: &Connection, org_id: i64, user: i64) -> Result<Vec<Ping>> {
    conn.prepare(
        "SELECT id, issue_id, sender, target, note, created_at FROM pings
         WHERE org_id = ?1 AND done_at IS NULL AND ?2 IN (sender, target) ORDER BY created_at DESC LIMIT 100",
    )?
    .query_map((org_id, user), ping_row)?
    .collect()
}

fn read_at(conn: &Connection, issue_id: i64, user: i64) -> Result<Option<(i64, bool)>> {
    conn.query_row("SELECT at, unread FROM reads WHERE user_id = ?1 AND issue_id = ?2", (user, issue_id), |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()
}

fn news(conn: &Connection, issue: Issue, user: i64, since: i64) -> Result<News> {
    let theirs = |who: Option<i64>, at: i64| at > since && who != Some(user);
    Ok(News {
        said: store::comments(conn, issue.id)?.into_iter().filter(|c| theirs(c.author, c.created_at)).collect(),
        did: store::history(conn, issue.id)?.into_iter().filter(|e| theirs(e.actor, e.at)).collect(),
        issue,
    })
}

fn unread_news(conn: &Connection, org_id: i64, user: i64, viewer: i64) -> Result<Vec<News>> {
    let rows: Vec<(i64, i64)> = conn
        .prepare(&format!(
            "SELECT r.issue_id, r.at FROM reads r JOIN issues i ON i.id = r.issue_id
             WHERE r.user_id = ?1 AND i.org_id = ?2 AND i.archived_at IS NULL AND {} AND (r.unread = 1 OR (
               EXISTS (SELECT 1 FROM subscriptions s WHERE s.issue_id = r.issue_id AND s.user_id = ?1) AND (
               EXISTS (SELECT 1 FROM comments c WHERE c.issue_id = r.issue_id AND c.created_at > r.at AND c.author IS NOT ?1)
               OR EXISTS (SELECT 1 FROM history h WHERE h.issue_id = r.issue_id AND h.at > r.at AND h.actor IS NOT ?1))))
             ORDER BY i.updated_at DESC LIMIT 50",
            store::visible(viewer)
        ))?
        .query_map((user, org_id), |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_>>()?;
    let mut all = Vec::new();
    for (id, since) in rows {
        if let Some(issue) = store::issue_by_id(conn, org_id, id)? {
            all.push(news(conn, issue, user, since)?);
        }
    }
    Ok(all)
}

fn issue_of(conn: &Connection, org_id: i64, id: i64, viewer: i64) -> Result<Option<Issue>> {
    let Some(issue) = store::issue_by_id(conn, org_id, id)? else { return Ok(None) };
    Ok(store::can_see(conn, issue.project_id, viewer)?.then_some(issue))
}

fn summary(news: &News) -> String {
    let (said, did) = (news.said.len(), news.did.len());
    let plural = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    match (said, did) {
        (0, 0) => "Marked unread".to_owned(),
        (0, _) => plural(did, "change"),
        (_, 0) => plural(said, "new comment"),
        _ => format!("{}, {}", plural(said, "new comment"), plural(did, "change")),
    }
}

fn ping_item(issue: &Issue, at: i64, detail: String) -> Item {
    Item { at, kind: "issue", title: format!("{} {}", issue.identifier(), issue.title), url: format!("issues/{}", issue.identifier()), badge: issue.status.replace('_', " "), detail }
}

fn said_with(note: &str, lead: String) -> String {
    if note.is_empty() { lead } else { format!("{lead}: {note}") }
}

fn plain(text: &str, max: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", &flat[..cut]),
        None => flat,
    }
}

fn asked(ping: &Ping, who: &People) -> Markup {
    html! { div.asked { span { strong { "@" (who.name(Some(ping.sender))) } (said_with(&ping.note, " asked for your attention".to_owned())) span.dim { " · " (when(ping.at)) } } } }
}

fn did(event: &Event, who: &People) -> Markup {
    html! { div.did { span { strong { (who.name(event.actor)) } " " (describe(&event.field, &event.old, &event.new)) " " span.dim { "· " (when(event.at)) } } } }
}

fn heading(issue: &Issue) -> Markup {
    html! { h3 { a href={ "issues/" (issue.identifier()) } { (issue.identifier()) " " (issue.title) } } }
}

fn catchup(waiting: &[(Ping, Issue)], news: &[News], who: &People) -> Markup {
    let loose = waiting.iter().filter(|(ping, _)| !news.iter().any(|item| item.issue.id == ping.issue_id));
    html! {
        dialog #catchup.catchup aria-label="While you were away" {
            header {
                h2 { "While you were away" }
                form method="dialog" { button.ghost { "Close" } }
            }
            div.brief data-src="catchup/brief" { p.dim { "Summarizing with Claude…" } }
            @for (ping, issue) in loose { section { (heading(issue)) (asked(ping, who)) } }
            @for item in news {
                section {
                    (heading(&item.issue))
                    @for (ping, _) in waiting.iter().filter(|(ping, _)| ping.issue_id == item.issue.id) { (asked(ping, who)) }
                    @for event in &item.did { (did(event, who)) }
                    @for comment in &item.said { (said(comment, who, true)) }
                    @if item.said.is_empty() && item.did.is_empty() { p.dim { "Marked unread" } }
                }
            }
            form.actions method="post" action="catchup/read" { button.primary { "Mark all read" } }
        }
    }
}

fn said(comment: &Comment, who: &People, new: bool) -> Markup {
    html! {
        div.said.mini.new[new] {
            header { strong { @if comment.author.is_none() { "chi" } @else { (who.name(comment.author)) } } span.dim { (when(comment.created_at)) } }
            p { (plain(&comment.body, 280)) }
        }
    }
}

pub fn chev(src: Option<String>) -> Markup {
    html! { button.chev type="button" aria-expanded="false" aria-label="Preview" data-src=[src] onclick=(PEEK) { (PreEscaped(CHEVRON)) } }
}

fn peek(issue: &Issue, comments: &[Comment], history: &[Event], since: i64, mine: &[Ping], who: &People, me: i64) -> Markup {
    let top: Vec<&Comment> = comments.iter().filter(|c| c.parent.is_none()).collect();
    let last = &top[top.len().saturating_sub(2)..];
    let changed: Vec<&Event> = history.iter().filter(|event| event.at > since && event.actor != Some(me)).collect();
    let changed = &changed[changed.len().saturating_sub(3)..];
    html! {
        div.peek {
            @for ping in mine {
                form.asked method="post" action={ "pings/" (ping.id) "/done" } {
                    span { strong { "@" (who.name(Some(ping.sender))) } (said_with(&ping.note, " asked for your attention".to_owned())) }
                    button.ghost { "Done" }
                }
            }
            @for event in changed { (did(event, who)) }
            @for comment in last { (said(comment, who, comment.created_at > since)) }
            @if last.is_empty() && changed.is_empty() {
                @if !issue.description.trim().is_empty() { p { (plain(&issue.description, 280)) } }
                @else if let Some(event) = history.last() { (did(event, who)) }
                @else { p.dim { "No comments yet" } }
            }
            a href={ "issues/" (issue.identifier()) } { "Open " (issue.identifier()) }
        }
    }
}

impl Tracker {
    pub async fn attention(&self, ctx: &Ctx) -> Result<Attention, Failure> {
        let (org_id, user, viewer) = (ctx.org_id, ctx.user_id, crate::viewer(ctx));
        let who = self.people(org_id).await?;
        let (open, news) = self
            .db
            .call(move |conn| {
                let mut open = Vec::new();
                for ping in pings(conn, org_id, user)? {
                    if let Some(issue) = issue_of(conn, org_id, ping.issue_id, viewer)? {
                        open.push((ping, issue));
                    }
                }
                Ok((open, unread_news(conn, org_id, user, viewer)?))
            })
            .await?;
        let (waiting, asked): (Vec<_>, Vec<_>) = open.into_iter().partition(|(ping, _)| ping.target == user);
        let catchup = (!waiting.is_empty() || !news.is_empty()).then(|| catchup(&waiting, &news, &who));
        Ok(Attention {
            waiting: waiting.iter().map(|(ping, issue)| ping_item(issue, ping.at, said_with(&ping.note, format!("@{}", who.name(Some(ping.sender)))))).collect(),
            asked: asked.iter().map(|(ping, issue)| ping_item(issue, ping.at, said_with(&ping.note, format!("Waiting on @{}", who.name(Some(ping.target)))))).collect(),
            unread: news.iter().filter(|item| !waiting.iter().any(|(ping, _)| ping.issue_id == item.issue.id)).map(|item| ping_item(&item.issue, item.issue.updated_at, summary(item))).collect(),
            catchup,
        })
    }

    pub async fn peeks(&self, ctx: &Ctx, keys: Vec<String>) -> Result<HashMap<String, Peek>, Failure> {
        let (org_id, user, viewer) = (ctx.org_id, ctx.user_id, crate::viewer(ctx));
        let who = self.people(org_id).await?;
        let found = self
            .db
            .call(move |conn| {
                let mut found = Vec::new();
                for key in keys {
                    let Some(issue) = store::issue_by_key(conn, org_id, &key)? else { continue };
                    if !store::can_see(conn, issue.project_id, viewer)? {
                        continue;
                    }
                    let read = read_at(conn, issue.id, user)?;
                    let mine: Vec<Ping> = open(conn, issue.id)?.into_iter().filter(|ping| ping.target == user).collect();
                    found.push((key, store::comments(conn, issue.id)?, store::history(conn, issue.id)?, read, mine, issue));
                }
                Ok(found)
            })
            .await?;
        Ok(found
            .into_iter()
            .map(|(key, comments, history, read, mine, issue)| {
                let since = read.map_or(i64::MAX, |(at, _)| at);
                let unread = read.is_some_and(|(at, flag)| flag || comments.iter().any(|c| c.created_at > at && c.author != Some(user)));
                (key, Peek { unread, body: peek(&issue, &comments, &history, since, &mine, &who, user) })
            })
            .collect())
    }
}

async fn glance(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(key): Path<String>) -> Result<Html<String>, Failure> {
    let peek = tracker.peeks(&ctx, vec![key]).await?.into_values().next().ok_or_else(Failure::not_found)?;
    Ok(Html(peek.body.into_string()))
}

pub fn pinned(pings: &[Ping], who: &People, me: i64, key: &str) -> Markup {
    html! {
        @for ping in pings {
            form.asked method="post" action={ "pings/" (ping.id) "/done" } {
                input type="hidden" name="back" value={ "issues/" (key) };
                span { strong { "@" (who.name(Some(ping.sender))) } " asked " strong { "@" (who.name(Some(ping.target))) } (said_with(&ping.note, " for attention".to_owned())) span.dim { " · " (when(ping.at)) } }
                @if me == ping.target || me == ping.sender { button.ghost { "Done" } }
            }
        }
    }
}

#[derive(Deserialize)]
struct PingForm {
    to: String,
    #[serde(default)]
    note: String,
}

async fn ping(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(form): Form<PingForm>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let issue = tracker.issue(&ctx, &key).await?;
    let who = tracker.people(ctx.org_id).await?;
    let target = who
        .find(&form.to)
        .filter(|person| !person.agent && person.id != ctx.user_id)
        .ok_or_else(|| Failure::bad_request("pick a teammate other than you"))?
        .id;
    let note = form.note.trim().to_owned();
    if note.chars().count() > MAX_NOTE {
        return Err(Failure::bad_request("a ping note is at most 2000 characters"));
    }
    let (org_id, sender, issue_id, project_id) = (ctx.org_id, ctx.user_id, issue.id, issue.project_id);
    let text = said_with(&note, format!("asked for your attention on {}", issue.identifier()));
    let ping = Ping { id: 0, issue_id, sender, target, note, at: now() };
    let sent = tracker
        .db
        .call(move |conn| if store::can_see(conn, project_id, target)? { send(conn, org_id, &ping, &text).map(|()| true) } else { Ok(false) })
        .await?;
    if !sent {
        return Err(Failure::bad_request("that teammate cannot see this issue"));
    }
    tracker.shell.publish(org_id, "issues");
    tracker.shell.publish(org_id, "inbox");
    Ok(Redirect::to(&ctx.href(&format!("/issues/{key}"))))
}

fn send(conn: &mut Connection, org_id: i64, ping: &Ping, text: &str) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE pings SET done_at = ?4 WHERE issue_id = ?1 AND sender = ?2 AND target = ?3 AND done_at IS NULL",
        (ping.issue_id, ping.sender, ping.target, ping.at),
    )?;
    tx.execute(
        "INSERT INTO pings (org_id, issue_id, sender, target, note, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (org_id, ping.issue_id, ping.sender, ping.target, &ping.note, ping.at),
    )?;
    store::subscribe(&tx, ping.issue_id, ping.target)?;
    store::notify(&tx, org_id, &[ping.target], ping.issue_id, Some(ping.sender), text, "pinged")?;
    tx.commit()
}

#[derive(Deserialize)]
struct Back {
    #[serde(default)]
    back: String,
}

async fn done(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
    Form(form): Form<Back>,
) -> Result<Redirect, Failure> {
    let (org_id, user) = (ctx.org_id, ctx.user_id);
    let changed = tracker
        .db
        .call(move |conn| conn.execute("UPDATE pings SET done_at = ?4 WHERE id = ?1 AND org_id = ?2 AND ?3 IN (sender, target) AND done_at IS NULL", (id, org_id, user, now())))
        .await?;
    if changed == 0 {
        return Err(Failure::not_found());
    }
    tracker.shell.publish(org_id, "issues");
    let back = if form.back.starts_with("issues/") && !form.back.contains("//") { form.back.as_str() } else { "" };
    Ok(Redirect::to(&ctx.href(&format!("/{back}"))))
}

async fn unread(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
) -> Result<Redirect, Failure> {
    let issue = tracker.issue(&ctx, &key).await?;
    let (user, issue_id) = (ctx.user_id, issue.id);
    tracker
        .db
        .call(move |conn| {
            store::subscribe(conn, issue_id, user)?;
            conn.execute("UPDATE reads SET unread = 1 WHERE user_id = ?1 AND issue_id = ?2", (user, issue_id)).map(drop)
        })
        .await?;
    Ok(Redirect::to(&ctx.href("/")))
}

async fn read_all(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>) -> Result<Redirect, Failure> {
    let (org_id, user) = (ctx.org_id, ctx.user_id);
    tracker
        .db
        .call(move |conn| {
            conn.execute(
                "UPDATE reads SET at = ?3, unread = 0 WHERE user_id = ?1 AND issue_id IN (SELECT id FROM issues WHERE org_id = ?2)",
                (user, org_id, now()),
            )
            .map(drop)
        })
        .await?;
    Ok(Redirect::to(&ctx.href("/")))
}

fn prompt(handle: &str, waiting: &[(Ping, Issue)], news: &[News], who: &People) -> String {
    let mut prompt = format!("Brief @{handle} on what happened while they were away.\n");
    for (ping, issue) in waiting {
        prompt += &format!("\n@{} asked @{handle} for attention on {} {}: {}\n", who.name(Some(ping.sender)), issue.identifier(), issue.title, ping.note);
    }
    for item in news {
        prompt += &format!("\n## {} {} (status {})\n", item.issue.identifier(), item.issue.title, item.issue.status);
        for event in &item.did {
            prompt += &format!("- {} {}\n", who.name(event.actor), describe(&event.field, &event.old, &event.new));
        }
        for comment in &item.said {
            prompt += &format!("- @{} wrote: {}\n", who.name(comment.author), plain(&comment.body, 1500));
        }
    }
    prompt
}

type Waiting = Vec<(Ping, Issue)>;

fn gather(conn: &mut Connection, org_id: i64, user: i64, viewer: i64) -> Result<(Waiting, Vec<News>, Option<(String, String)>)> {
    let mut waiting = Vec::new();
    for ping in pings(conn, org_id, user)?.into_iter().filter(|ping| ping.target == user) {
        if let Some(issue) = issue_of(conn, org_id, ping.issue_id, viewer)? {
            waiting.push((ping, issue));
        }
    }
    let news = unread_news(conn, org_id, user, viewer)?;
    let cached = conn
        .query_row("SELECT stamp, text FROM briefs WHERE org_id = ?1 AND user_id = ?2", (org_id, user), |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    Ok((waiting, news, cached))
}

async fn summarize(tracker: &Tracker, ctx: &Ctx, prompt: String, stamp: String) -> Result<Option<String>, Failure> {
    let (org_id, user) = (ctx.org_id, ctx.user_id);
    let mut request = Request::new(org_id, "claude", prompt, "tracker", &ctx.email);
    request.system = BRIEF_SYSTEM.to_owned();
    request.timeout = 120;
    let Ok(text) = tracker.agents.run(request).await else { return Ok(None) };
    let kept = text.clone();
    tracker
        .db
        .call(move |conn| {
            conn.execute(
                "INSERT INTO briefs (org_id, user_id, stamp, text) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (org_id, user_id) DO UPDATE SET stamp = excluded.stamp, text = excluded.text",
                (org_id, user, &stamp, &kept),
            )
            .map(drop)
        })
        .await?;
    Ok(Some(text))
}

async fn brief(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>) -> Result<Response, Failure> {
    let ready = tracker.agents.account_checks().await.iter().any(|check| check.name == "claude" && check.status == "pass");
    if !ready {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let (org_id, user, viewer) = (ctx.org_id, ctx.user_id, crate::viewer(&ctx));
    let who = tracker.people(org_id).await?;
    let (waiting, news, cached) = tracker.db.call(move |conn| gather(conn, org_id, user, viewer)).await?;
    if waiting.is_empty() && news.is_empty() {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let handle = who.name(Some(user));
    let prompt = prompt(&handle, &waiting, &news, &who);
    let stamp = shell::sha256_hex(prompt.as_bytes());
    let text = match cached {
        Some((old, text)) if old == stamp => text,
        _ => match summarize(&tracker, &ctx, prompt, stamp).await? {
            Some(text) => text,
            None => return Ok(StatusCode::NO_CONTENT.into_response()),
        },
    };
    Ok(Html(markdown(&text).into_string()).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn others_activity_is_unread_until_seen_and_a_reply_answers_a_ping() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        crate::migrate_conn(&conn).unwrap();
        conn.execute("INSERT INTO projects (org_id, prefix, name, created_at) VALUES (1, 'ENG', 'Eng', 0)", []).unwrap();
        conn.execute("INSERT INTO issues (org_id, project_id, number, title, created_at, updated_at) VALUES (1, 1, 1, 'x', 0, 0)", []).unwrap();
        store::subscribe(&conn, 1, 2).unwrap();
        assert!(unread_news(&conn, 1, 2, 2).unwrap().is_empty());
        conn.execute("UPDATE reads SET at = at - 10", []).unwrap();
        store::add_comment(&conn, 1, Some(1), "look").unwrap();
        store::add_comment(&conn, 1, Some(2), "mine").unwrap();
        let news = unread_news(&conn, 1, 2, 2).unwrap();
        assert_eq!((news.len(), summary(&news[0])), (1, "1 new comment".to_owned()));
        seen(&conn, 1, 2).unwrap();
        assert!(unread_news(&conn, 1, 2, 2).unwrap().is_empty());
        conn.execute("UPDATE reads SET unread = 1", []).unwrap();
        assert_eq!(summary(&unread_news(&conn, 1, 2, 2).unwrap()[0]), "Marked unread");
        conn.execute("INSERT INTO pings (org_id, issue_id, sender, target, created_at) VALUES (1, 1, 1, 2, 0)", []).unwrap();
        assert_eq!(pings(&conn, 1, 1).unwrap().len(), 1);
        answered(&conn, 1, Some(2)).unwrap();
        assert!(pings(&conn, 1, 2).unwrap().is_empty());
        assert_eq!(plain("a  b\nc", 3), "a b…");
    }
}
