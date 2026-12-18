use axum::{
    Extension, Form, Router,
    extract::{DefaultBodyLimit, Multipart, Path, Query, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use maud::{Markup, PreEscaped, html};
use serde::Deserialize;
use shell::{Ctx, Failure, Role, app_icon, autolink, day, markdown, org_page, path, url_encode, utc, when};

use crate::{
    Changes, INLINE, Issue, MAX_UPLOAD, PRIORITIES, People, STATUSES, Tracker, describe, query, work,
    store::{self, Attachment, Comment, Event, Link, Milestone, Project, Relation},
};

const TABS: [(&str, &str); 4] = [
    ("open", "is:open"),
    ("mine", "assignee:me is:open"),
    ("created", "creator:me"),
    ("all", ""),
];

const BOARD: &str = r#"let drag;document.querySelectorAll('.card').forEach(c=>{c.draggable=true;c.addEventListener('dragstart',e=>{drag=c;e.dataTransfer.setData('text/plain',c.dataset.key)})});
document.querySelectorAll('.board section').forEach(s=>{s.addEventListener('dragover',e=>{e.preventDefault();s.classList.add('over')});s.addEventListener('dragleave',()=>s.classList.remove('over'));
s.addEventListener('drop',async e=>{e.preventDefault();s.classList.remove('over');if(!drag)return;const cs=[...s.querySelectorAll('.card')].filter(c=>c!==drag),i=cs.findIndex(c=>{const r=c.getBoundingClientRect();return e.clientY<r.top+r.height/2}),next=i<0?null:cs[i],prev=i<0?cs[cs.length-1]:cs[i-1];
const a=prev?+prev.dataset.sort:null,b=next?+next.dataset.sort:null,sort=a!=null&&b!=null?(a+b)/2:a!=null?a+1:b!=null?b-1:0;drag.dataset.sort=sort;next?s.insertBefore(drag,next):s.append(drag);
const r=await fetch('issues/'+drag.dataset.key+'/move',{method:'POST',body:new URLSearchParams({status:s.dataset.status,sort})});if(!r.ok)location.reload()})})"#;


pub fn routes() -> Router<Tracker> {
    Router::new()
        .route("/issues", get(list).post(create))
        .route("/issues.csv", get(export))
        .route("/issues/new", get(new_issue))
        .route("/issues/from-error/{id}", post(from_error))
        .route("/issues/{key}", get(issue).post(update))
        .route("/issues/{key}/move", post(move_issue))
        .route("/issues/{key}/comments", post(comment))
        .route("/issues/{key}/comments/{id}", post(edit_comment))
        .route("/issues/{key}/comments/{id}/react", post(react))
        .route("/issues/{key}/relations", post(relate))
        .route("/issues/{key}/links", post(attach_link))
        .route(
            "/issues/{key}/files",
            post(upload).layer(DefaultBodyLimit::max(MAX_UPLOAD + 1024 * 1024)),
        )
        .route("/issues/{key}/subscribe", post(toggle))
        .route("/issues/{key}/archive", post(toggle))
        .route("/issues/{key}/repeat", post(repeat))
        .route("/issues/{key}/remind", post(remind))
        .route("/files/{id}", get(file))
}

pub fn status_name(status: &str) -> String {
    match status {
        "in_progress" => "In Progress".into(),
        "in_review" => "In Review".into(),
        "cancelled" => "Canceled".into(),
        "none" => "No priority".into(),
        _ => {
            let words = status.replace('_', " ");
            let mut chars = words.chars();
            chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
        }
    }
}

#[derive(Deserialize, Default)]
struct Listing {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    layout: String,
    #[serde(default)]
    group: String,
}

fn csv(fields: &[&str]) -> String {
    let mut line = fields
        .iter()
        .map(|field| {
            let field = if field.starts_with(['=', '+', '-', '@']) { format!("'{field}") } else { (*field).to_owned() };
            format!("\"{}\"", field.replace('"', "\"\""))
        })
        .collect::<Vec<_>>()
        .join(",");
    line.push_str("\r\n");
    line
}

async fn export(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Query(listing): Query<Listing>,
) -> Result<Response, Failure> {
    let issues = tracker.list(&ctx, listing.q.as_deref().unwrap_or(""), "updated", 10_000).await?;
    let who = tracker.people(ctx.org_id).await?;
    let mut out = csv(&["ID", "Title", "Status", "Priority", "Assignee", "Project", "Cycle", "Estimate", "Labels", "Due Date", "Created", "Updated", "Completed", "Description"]);
    for issue in &issues {
        let handle = issue.assignee.and_then(|id| who.0.iter().find(|person| person.id == id)).map(|person| person.handle()).unwrap_or("");
        out.push_str(&csv(&[
            &format!("{}-{}", issue.prefix, issue.number),
            &issue.title,
            &issue.status,
            PRIORITIES.get(issue.priority as usize).copied().unwrap_or(""),
            handle,
            &issue.plan,
            &issue.cycle.map(|n| n.to_string()).unwrap_or_default(),
            &issue.estimate.map(|n| n.to_string()).unwrap_or_default(),
            &issue.labels.join(", "),
            &issue.due_date,
            &utc(issue.created_at),
            &utc(issue.updated_at),
            &issue.completed_at.map(utc).unwrap_or_default(),
            &issue.description,
        ]));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"issues.csv\""),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        out,
    )
        .into_response())
}

async fn list(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Query(listing): Query<Listing>,
) -> Result<Html<String>, Failure> {
    let q = listing.q.unwrap_or_else(|| "is:open".to_owned());
    let board = listing.layout == "board";
    let who = tracker.people(ctx.org_id).await?;
    let (issues, problem) = match tracker
        .list(
            &ctx,
            &q,
            if board { "manual" } else { "priority" },
            if board { 500 } else { 300 },
        )
        .await
    {
        Ok(issues) => (issues, None),
        Err(Failure(_, message)) => (Vec::new(), Some(message)),
    };
    let (org_id, user, viewer) = (ctx.org_id, ctx.user_id, crate::viewer(&ctx));
    let (views, plans) = tracker
        .db
        .call(move |conn| Ok((store::views(conn, org_id, user)?, crate::plans::plans(conn, org_id, viewer)?)))
        .await?;
    let group = if work::GROUPS.contains(&listing.group.as_str()) { listing.group.as_str() } else { "status" };
    let lists = work::Lists { who: &who, plans: &plans, can: ctx.role >= Role::Maintainer, back: format!("issues?q={}&group={group}", url_encode(&q)) };
    let layout = if board { "board" } else { "list" };
    let here =
        |query: &str, layout: &str| format!("issues?q={}&layout={layout}", url_encode(query));
    Ok(org_page(
        &ctx,
        "Issues",
        html! {
            header.head {
                h1 { "Issues" }
                div.actions {
                    details.display {
                        summary { "Save view" }
                        form method="post" action="views" {
                            input type="hidden" name="query" value=(q);
                            input type="hidden" name="layout" value=(layout);
                            label { "Name " input name="name" required placeholder="Urgent bugs"; }
                            label { input type="checkbox" name="shared" value="1" checked; " Visible to the whole org" }
                            button.primary { "Save view" }
                        }
                    }
                    details.display {
                        summary aria-label="more" title="More" { (app_icon("more")) }
                        div.pop {
                            a.button href="views" { "Manage views" }
                            a.button href=(format!("issues.csv?q={}", url_encode(&q))) download { "Export as CSV" }
                        }
                    }
                    @if lists.can { a.button.primary href="issues/new" data-key="c" { "New issue" } }
                }
            }
            div.toolbar {
                div.tabs data-live="issues" {
                    @for (name, query) in TABS { a href=(here(query, layout)) aria-current=[(query == q).then_some("page")] { (name) } }
                    @for view in &views { a href=(here(&view.query, &view.layout)) aria-current=[(view.query == q).then_some("page")] { (view.name) } }
                }
                div.links.switch { a href=(here(&q, "list")) aria-current=[(!board).then_some("page")] { "List" } a href=(here(&q, "board")) aria-current=[board.then_some("page")] { "Board" } }
            }
            form.auto.toolbar method="get" action="issues" {
                input type="search" name="q" value=(q) placeholder="status:todo assignee:me label:bug crash" aria-label="Filter issues";
                input type="hidden" name="layout" value=(layout);
                span.dim.count { (issues.len()) @if issues.len() == 1 { " issue" } @else { " issues" } }
                @if !board { select name="group" aria-label="group by" { @for g in work::GROUPS { option value=(g) selected[g == group] { "By " (if g == "plan" { "project" } else { g }) } } } }
            }
            @if let Some(problem) = problem { p.error { (problem) } }
            @if board {
                div.board {
                    @for status in STATUSES.iter().filter(|status| !["duplicate", "triage"].contains(*status)) {
                        section data-status=(status) {
                            h3 { (work::status_icon(status)) (status_name(status)) " " span.dim { (issues.iter().filter(|issue| issue.status == *status).count()) } }
                            @for issue in issues.iter().filter(|issue| issue.status == *status) {
                                a.card href={ "issues/" (issue.identifier()) } data-key=(issue.identifier()) data-sort=(issue.sort) {
                                    span { (work::status_icon(&issue.status)) (issue.identifier()) (work::avatar(&who, issue.assignee)) }
                                    strong { (issue.title) }
                                    span { (work::priority_icon(issue.priority)) (work::label_chips(issue)) (work::due_chip(issue)) @if let Some(estimate) = issue.estimate_label() { span.chip title="estimate" { (estimate) } } }
                                }
                            }
                        }
                    }
                }
                @if ctx.role >= Role::Maintainer { script { (PreEscaped(BOARD)) } }
            } @else {
                (work::issue_list(&issues, group, &lists))
            }
        },
    ))
}

#[derive(Deserialize)]
struct Prefill {
    #[serde(default)]
    template: String,
    #[serde(default)]
    parent: String,
    #[serde(default)]
    project: String,
    #[serde(default)]
    plan: String,
    #[serde(default)]
    more: String,
}

pub(crate) fn people_select(name: &str, who: &People, current: Option<i64>, key: Option<&str>) -> Markup {
    html! {
        select name=(name) data-key=[key] {
            option value="" { "Nobody" }
            @for person in &who.0 {
                option value=(person.email) selected[current == Some(person.id)] { (person.handle()) @if person.agent { " (agent)" } }
            }
        }
    }
}

fn select(name: &str, options: &[&str], current: &str, key: Option<&str>) -> Markup {
    html! { select name=(name) data-key=[key] { @for option in options { option value=(option) selected[*option == current] { (status_name(option)) } } } }
}

async fn new_issue(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Query(prefill): Query<Prefill>,
) -> Result<Html<String>, Failure> {
    ctx.require(Role::Maintainer)?;
    let (org_id, viewer) = (ctx.org_id, crate::viewer(&ctx));
    let (projects, templates, plans) = tracker
        .db
        .call(move |conn| {
            Ok((
                store::projects(conn, org_id, viewer)?,
                store::templates(conn, org_id)?,
                crate::plans::plans(conn, org_id, viewer)?,
            ))
        })
        .await?;
    let who = tracker.people(ctx.org_id).await?;
    let template = templates
        .iter()
        .find(|template| template.name == prefill.template);
    let field = |key: &str| {
        template
            .and_then(|template| template.fields[key].as_str())
            .unwrap_or("")
            .to_owned()
    };
    let project = if prefill.project.is_empty() {
        field("project")
    } else {
        prefill.project.clone()
    };
    let labels = template.map(|template| match &template.fields["labels"] {
        serde_json::Value::Array(list) => list
            .iter()
            .filter_map(|label| label.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        other => other.as_str().unwrap_or("").to_owned(),
    });
    let status = Some(field("status"))
        .filter(|status| STATUSES.contains(&status.as_str()))
        .unwrap_or_else(|| "backlog".to_owned());
    let current_priority = query::priority(&field("priority")).unwrap_or(0) as usize;
    let assignee = who.find(&field("assignee")).map(|person| person.id);
    let team_id = projects
        .iter()
        .find(|p| p.prefix.eq_ignore_ascii_case(&project) || p.name.eq_ignore_ascii_case(&project))
        .or(projects.first())
        .map(|p| p.id);
    let states = match team_id {
        Some(id) => tracker.db.call(move |conn| store::team_states(conn, id)).await?,
        None => STATUSES.iter().map(|s| (*s, status_name(s))).collect(),
    };
    Ok(org_page(
        &ctx,
        "New issue",
        html! {
            header.head { (path("tracker", "issues", "Issues", "New issue")) }
            div.narrow {
            @if projects.is_empty() { p.error { "Create a team first: " a href="projects" { "teams" } } }
            @if !templates.is_empty() {
                div.chips { @for t in &templates { a href={ "issues/new?template=" (url_encode(&t.name)) "&parent=" (prefill.parent) "&project=" (url_encode(&prefill.project)) } aria-pressed=(t.name == prefill.template) { (t.name) } } }
            }
            form #create.plan method="post" action=(if prefill.more.is_empty() { "issues" } else { "issues?more=1" }) {
                h1.dim { "New issue" }
                input.big name="title" required autofocus placeholder="Issue title" aria-label="title" value=(template.map(|t| t.title.as_str()).unwrap_or(""));
                textarea name="description" rows="6" placeholder="Add description… Markdown, @mention people, CHI-12 links issues" aria-label="description" { (template.map(|t| t.description.as_str()).unwrap_or("")) }
                div.props {
                label { "Team " select name="project" { @for p in &projects { option value=(p.prefix) selected[p.prefix.eq_ignore_ascii_case(&project) || p.name.eq_ignore_ascii_case(&project)] { (p.prefix) " · " (p.name) } } } }
                label { "Status " select name="status" { @for (s, name) in &states { option value=(s) selected[*s == status] { (name) } } } }
                label { "Priority " (select("priority", &PRIORITIES, PRIORITIES[current_priority.min(4)], None)) }
                label { "Assignee " (people_select("assignee", &who, assignee, None)) }
                label { "Labels " input name="labels" value=(labels.unwrap_or_default()) placeholder="bug, ui"; }
                label { "Estimate " input name="estimate" type="number" min="0" max="1000" value=(field("estimate")); }
                label { "Due " input name="due_date" type="date"; }
                label { "Parent issue " input name="parent" value=(prefill.parent) placeholder="CHI-12"; }
                label { "Project " select name="plan" { option value="" { "None" } @for plan in &plans { option value=(plan.name) selected[plan.name == prefill.plan] { (plan.name) } } } }
                label { "Cycle " select name="cycle" { option value="" { "None" } option value="current" { "Current cycle" } } }
                }
                p.actions {
                    label { input #more type="checkbox" checked[!prefill.more.is_empty()]; " Create more" }
                    button.primary { "Create issue" }
                }
            }
            }
            script { (PreEscaped(MORE)) }
        },
    ))
}

const MORE: &str = "const more=document.getElementById('more'),create=document.getElementById('create');more.onchange=()=>create.action=more.checked?'issues?more=1':'issues'";

#[derive(Deserialize)]
struct More {
    #[serde(default)]
    more: String,
}

async fn create(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Query(more): Query<More>,
    Form(changes): Form<Changes>,
) -> Result<Redirect, Failure> {
    let issue = tracker.save(&ctx, None, changes).await?;
    Ok(Redirect::to(&ctx.href(&if more.more.is_empty() {
        format!("/issues/{}", issue.identifier())
    } else {
        format!("/issues/new?more=1&project={}&plan={}", issue.prefix, url_encode(&issue.plan))
    })))
}

async fn from_error(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
) -> Result<Redirect, Failure> {
    let issue = tracker.from_error(&ctx, id).await?;
    Ok(Redirect::to(
        &ctx.href(&format!("/issues/{}", issue.identifier())),
    ))
}

#[derive(Default)]
struct Detail {
    comments: Vec<Comment>,
    reactions: Vec<store::Reaction>,
    history: Vec<Event>,
    relations: Vec<Relation>,
    attachments: Vec<Attachment>,
    links: Vec<Link>,
    children: Vec<Issue>,
    subscribed: bool,
    archived: bool,
    repeat: (String, String),
    milestones: Vec<Milestone>,
    projects: Vec<Project>,
    plans: Vec<crate::plans::Plan>,
    cycles: Vec<crate::cycles::Cycle>,
    states: Vec<(&'static str, String)>,
    plan_milestones: Vec<crate::plans::Milestone>,
    requests: Vec<crate::customers::Request>,
    customers: Vec<crate::customers::Customer>,
    pings: Vec<crate::attention::Ping>,
}

fn choices(conn: &rusqlite::Connection, org_id: i64, viewer: i64, project_id: i64, plan_id: Option<i64>) -> rusqlite::Result<Detail> {
    Ok(Detail {
        milestones: store::milestones(conn, project_id)?,
        projects: store::projects(conn, org_id, viewer)?,
        plans: crate::plans::plans(conn, org_id, viewer)?,
        cycles: crate::cycles::cycles(conn, project_id)?,
        states: store::team_states(conn, project_id)?,
        plan_milestones: match plan_id { Some(plan) => crate::plans::milestones(conn, plan, viewer)?, None => Vec::new() },
        customers: crate::customers::customers(conn, org_id)?,
        ..Detail::default()
    })
}

fn personal(conn: &rusqlite::Connection, id: i64, user: i64, detail: Detail) -> rusqlite::Result<Detail> {
    crate::attention::seen(conn, id, user)?;
    Ok(Detail {
        reactions: store::reactions(conn, id, user)?,
        archived: conn.query_row("SELECT archived_at IS NOT NULL FROM issues WHERE id = ?1", [id], |row| row.get(0))?,
        repeat: conn.query_row("SELECT repeat, repeat_next FROM issues WHERE id = ?1", [id], |row| Ok((row.get(0)?, row.get(1)?)))?,
        subscribed: conn.query_row("SELECT EXISTS (SELECT 1 FROM subscriptions WHERE issue_id = ?1 AND user_id = ?2)", (id, user), |row| row.get(0))?,
        pings: crate::attention::open(conn, id)?,
        ..detail
    })
}

fn activity(issue: &Issue, detail: &Detail, who: &People, ctx: &Ctx, key: &str) -> Markup {
    enum Item<'a> {
        Said(&'a Comment),
        Did(&'a Event),
    }
    let mut items: Vec<(i64, Item)> = detail
        .comments
        .iter()
        .filter(|c| c.parent.is_none())
        .map(|c| (c.created_at, Item::Said(c)))
        .collect();
    items.extend(detail.history.iter().map(|e| (e.at, Item::Did(e))));
    items.sort_by_key(|(at, _)| *at);
    let name = |id: Option<i64>| if id.is_none() { "chi".to_owned() } else { who.name(id) };
    html! {
        div.did { (work::avatar(who, issue.creator)) span { strong { (name(issue.creator)) } " created the issue " span.dim { "· " (when(issue.created_at)) } } }
        @for (_, item) in &items {
            @match item {
                Item::Did(event) => div.did { (work::avatar(who, event.actor)) span { strong { (name(event.actor)) } " " (describe(&event.field, &event.old, &event.new)) " " span.dim { "· " (when(event.at)) } } },
                Item::Said(comment) => (said(comment, detail, ctx, who, key)),
            }
        }
    }
}

fn said(comment: &Comment, detail: &Detail, ctx: &Ctx, who: &People, key: &str) -> Markup {
    let base = format!("issues/{key}/comments");
    html! {
        article.said id={ "c" (comment.id) } {
            header {
                (work::avatar(who, comment.author))
                strong { @if comment.author.is_none() { "chi" } @else { (who.name(comment.author)) } }
                span.dim { (when(comment.created_at)) @if comment.updated_at > comment.created_at { " · edited" } }
                @if comment.author == Some(ctx.user_id) || ctx.role == Role::Owner {
                    details.display.end {
                        summary aria-label="comment options" { (app_icon("more")) }
                        div.pop {
                            button type="button" onclick="this.closest('article').querySelector(':scope>.edit').open=true;this.closest('details').open=false" { "Edit" }
                            form method="post" action={ (base) "/" (comment.id) } { button.danger name="delete" value="1" { "Delete" } }
                        }
                    }
                }
            }
            div.md { (markdown(&comment.body)) }
            details.edit {
                summary { "Edit" }
                form method="post" action={ (base) "/" (comment.id) } {
                    textarea name="body" rows="5" aria-label="comment" { (comment.body) }
                    div.actions { button type="button" onclick=(CANCEL) { "Cancel" } button.primary { "Save" } }
                }
            }
            (reactions(detail, ctx, key, comment.id))
            @if comment.parent.is_none() {
                @for reply in detail.comments.iter().filter(|r| r.parent == Some(comment.id)) { (said(reply, detail, ctx, who, key)) }
                @if ctx.role >= Role::Maintainer {
                    details.respond {
                        summary { "Reply" }
                        form method="post" action=(base) {
                            input type="hidden" name="parent" value=(comment.id);
                            textarea name="body" rows="3" required aria-label="reply" {}
                            div.actions { button.primary { "Reply" } }
                        }
                    }
                }
            }
        }
    }
}

const CANCEL: &str = "this.closest('details').open=false";

fn tags(issue: &Issue, detail: &Detail) -> Markup {
    html! {
        div.tags {
            @if detail.archived { span.badge { "Archived" } }
            @if !issue.parent.is_empty() { a.chip href={ "issues/" (issue.parent) } { "Sub-issue of " (issue.parent) } }
            @if let Some(error) = issue.error_ref { a.chip href={ "bugs/" (error) } { (app_icon("errors")) "Error " (error) } }
            (work::label_chips(issue))
            (work::due_chip(issue))
        }
    }
}

fn menu(issue: &Issue, detail: &Detail, can: bool, who: &People, me: i64) -> Markup {
    let (base, key) = (format!("issues/{}", issue.identifier()), issue.identifier());
    html! {
        div.actions {
            form method="post" action={ (base) "/subscribe" } {
                @if detail.subscribed { button.ghost name="on" value="0" data-key="S" title="Stop getting updates (Shift S)" { (app_icon("bell")) span.opt { "Subscribed" } } } @else { button.ghost name="on" value="1" data-key="S" title="Get updates (Shift S)" { (app_icon("bell")) span.opt { "Subscribe" } } }
            }
            details.display {
                summary aria-label="more" title="More" { (app_icon("more")) }
                div.pop {
                    button type="button" data-key="mod+." data-copy=(key) { "Copy ID" kbd { "Ctrl ." } }
                    button type="button" data-key="mod+>" data-copy=(issue.branch()) { "Copy git branch" kbd { "Ctrl ⇧ ." } }
                    button type="button" data-key="mod+<" data-copy="link" { "Copy link" kbd { "Ctrl ⇧ ," } }
                    hr;
                    span.dim { "Remind me" }
                    form method="post" action={ (base) "/remind" } {
                        button name="after" value="3600" data-key="H" { "In 1 hour" kbd { "⇧ H" } }
                        button name="after" value="86400" { "Tomorrow" }
                        button name="after" value="604800" { "Next week" }
                    }
                    form method="post" action={ (base) "/unread" } { button { "Mark unread" } }
                    @if can {
                        hr;
                        span.dim { "Ask for attention" }
                        form.ping method="post" action={ (base) "/ping" } {
                            select name="to" required aria-label="teammate" {
                                option value="" { "Teammate" }
                                @for person in who.0.iter().filter(|person| !person.agent && person.id != me) { option value=(person.handle()) { "@" (person.handle()) } }
                            }
                            input name="note" maxlength="2000" placeholder="What do you need?" aria-label="note";
                            button.primary { "Ping" }
                        }
                        hr;
                        form.auto method="post" action={ (base) "/repeat" } {
                            label { "Repeat " select name="repeat" {
                                option value="" { "Never" }
                                @for (name, _) in crate::recur::REPEATS { option value=(name) selected[name == detail.repeat.0] { (status_name(name)) } }
                            } }
                            @if !detail.repeat.1.is_empty() { span.dim { "Next " (day(&detail.repeat.1)) } }
                            noscript { button { "Set" } }
                        }
                        hr;
                        form method="post" action={ (base) "/archive" } {
                            @if detail.archived { button name="on" value="0" { "Restore" } } @else { button.danger name="on" value="1" { "Archive" } }
                        }
                    }
                }
            }
        }
    }
}

fn reactions(detail: &Detail, ctx: &Ctx, key: &str, comment: i64) -> Markup {
    html! {
        form.reactions method="post" action={ "issues/" (key) "/comments/" (comment) "/react" } {
            fieldset disabled[ctx.role < Role::Maintainer] {
                @for reaction in detail.reactions.iter().filter(|r| r.comment_id == comment) {
                    button.chip name="emoji" value=(reaction.emoji) aria-pressed=(reaction.mine) { (reaction.emoji) " " (reaction.count) }
                }
                @if ctx.role >= Role::Maintainer {
                    details {
                        summary.chip title="add a reaction" aria-label="add a reaction" { "☺" }
                        @for emoji in store::EMOJI { button.chip name="emoji" value=(emoji) { (emoji) } }
                    }
                }
            }
        }
    }
}

fn properties(issue: &Issue, detail: &Detail, who: &People, can: bool, me: &str) -> Markup {
    let today = crate::cycles::today();
    html! {
        form.auto method="post" action={ "issues/" (issue.identifier()) } {
            fieldset disabled[!can] {
                dl {
                    div.prop { dt { "status" } dd { (work::status_icon(&issue.status))
                        select name="status" data-key="s" {
                            @for (status, name) in &detail.states { option value=(status) selected[*status == issue.status] { (name) } }
                        }
                    } }
                    @if let Some(due) = issue.sla_due() {
                        div.prop { dt { "SLA" } dd.sla.breached[due <= shell::now()] { @if due <= shell::now() { "Breached " } (day(&utc(due))) } }
                    }
                    div.prop { dt { "priority" } dd { (work::priority_icon(issue.priority)) (select("priority", &PRIORITIES, issue.priority_name(), Some("p"))) } }
                    div.prop { dt { "assignee" } dd { (work::avatar(who, issue.assignee))
                        (people_select("assignee", who, issue.assignee, Some("a")))
                        button type="button" hidden data-key="i" value=(me) onclick="const s=this.form.elements.assignee;s.value=this.value;s.dispatchEvent(new Event('change',{bubbles:true}))" {}
                    } }
                    div.prop { dt { "team" } dd { select name="project" data-key="mod+M" { @for p in &detail.projects { option value=(p.prefix) selected[p.id == issue.project_id] { (p.prefix) " · " (p.name) } } } } }
                    @if !detail.milestones.is_empty() {
                        div.prop { dt { "milestone" } dd {
                            select name="milestone" {
                                option value="" { "None" }
                                @for m in &detail.milestones { option value=(m.name) selected[Some(m.id) == issue.milestone_id] { (m.name) } }
                            }
                        } }
                    }
                    div.prop { dt { "project" } dd {
                        select name="plan" data-key="P" {
                            option value="none" { "None" }
                            @for plan in &detail.plans { option value=(plan.name) selected[Some(plan.id) == issue.plan_id] { (plan.name) } }
                        }
                    } }
                    @if !detail.plan_milestones.is_empty() {
                        div.prop { dt { "milestone" } dd {
                            select name="plan_milestone" data-key="M" {
                                option value="none" { "None" }
                                @for m in &detail.plan_milestones { option value=(m.name) selected[m.name == issue.plan_milestone] { (m.name) } }
                            }
                        } }
                    }
                    @if !detail.cycles.is_empty() {
                        div.prop { dt { "cycle" } dd {
                            select name="cycle" data-key="C" {
                                option value="none" { "None" }
                                @for cycle in detail.cycles.iter().filter(|cycle| cycle.when(&today) != "past" || Some(cycle.id) == issue.cycle_id) {
                                    option value=(cycle.number) selected[Some(cycle.id) == issue.cycle_id] { (cycle.title()) " · " (day(&cycle.starts_on)) }
                                }
                            }
                        } }
                    }
                    div.prop { dt { "labels" } dd { input name="labels" data-key="l" value=(issue.labels.join(", ")) placeholder="bug, ui"; } }
                    div.prop { dt { "estimate" } dd {
                        @if issue.scale.is_empty() {
                            input name="estimate" data-key="E" type="number" min="0" max="1000" value=[issue.estimate];
                        } @else {
                            select name="estimate" data-key="E" {
                                option value="" { "None" }
                                @for (points, label) in store::scale(&issue.scale) { option value=(points) selected[issue.estimate == Some(*points)] { (label) } }
                            }
                        }
                    } }
                    div.prop { dt { "due" } dd { input name="due_date" data-key="D" type="date" value=(issue.due_date); } }
                    div.prop { dt { "parent" } dd { input name="parent" data-key="mod+P" value=(issue.parent) placeholder="CHI-12"; } }
                }
            }
            noscript { button { "Save" } }
        }
    }
}

fn requests(detail: &Detail, who: &People, base: &str, can: bool) -> Markup {
    html! {
        @if !detail.requests.is_empty() { h2 { "Customer requests " span.dim { (detail.requests.len()) } } }
        @for r in &detail.requests {
            article.said {
                header {
                    (app_icon("customers")) a href={ "customers/" (r.customer_id) } { strong { (r.customer) } }
                    span.dim { (when(r.created_at)) @if r.author.is_some() { " · added by " (who.name(r.author)) } }
                    @if can { form.end method="post" action={ (base) "/requests" } { button.link name="remove" value=(r.id) { "Remove" } } }
                }
                @if !r.body.is_empty() { div.md { (markdown(&r.body)) } }
            }
        }
    }
}

fn quick(issue: &Issue, detail: &Detail, base: &str) -> Markup {
    html! {
        div.quick {
            a.button.ghost href={ "issues/new?parent=" (issue.identifier()) "&project=" (issue.prefix) } { (app_icon("plus")) "Sub-issue" }
            details.display.left {
                summary.ghost { (app_icon("link")) "Relate" }
                form method="post" action={ (base) "/relations" } {
                    label { "This issue " select name="kind" { option value="blocks" { "Blocks" } option value="related" { "Is related to" } option value="duplicate" { "Is a duplicate of" } } }
                    label { "Other issue " input name="other" placeholder="CHI-12" required; }
                    div.actions { button name="remove" value="1" { "Remove relation" } button.primary { "Relate" } }
                }
            }
            details.display.left {
                summary.ghost { (app_icon("docs")) "Attach" }
                div {
                    form method="post" action={ (base) "/files" } enctype="multipart/form-data" {
                        label { "File, up to 25 MB " input type="file" name="file" required onchange="this.form.requestSubmit()"; }
                        noscript { button { "Upload" } }
                    }
                    form method="post" action={ (base) "/links" } {
                        label { "Link " input name="url" type="url" required placeholder="https://"; }
                        label { "Title " input name="title"; }
                        button.primary { "Add link" }
                    }
                }
            }
            details.display.left {
                summary.ghost { (app_icon("customers")) "Customer request" }
                form method="post" action={ (base) "/requests" } {
                    label { "Customer " input name="customer" list="customers" required placeholder="Acme"; }
                    datalist id="customers" { @for c in &detail.customers { option value=(c.name) {} } }
                    label { "What they asked for " textarea name="body" rows="3" {} }
                    button.primary { "Add request" }
                }
            }
        }
    }
}

fn attached(detail: &Detail, who: &People) -> Markup {
    html! {
        @if !detail.attachments.is_empty() || !detail.links.is_empty() { h2 { "Attachments " span.dim { (detail.attachments.len() + detail.links.len()) } } }
        div.files {
            @for file in &detail.attachments {
                a href=(if file.url.is_empty() { format!("files/{}", file.id) } else { file.url.clone() }) rel="noreferrer" {
                    @if file.url.is_empty() && INLINE.contains(&file.mime.as_str()) { img src={ "files/" (file.id) } alt="" loading="lazy"; } @else { (app_icon(if file.url.is_empty() { "docs" } else { "link" })) }
                    span { b { (file.title) } small { @if file.url.is_empty() { (file.size / 1024) " KB · " } (who.name(file.uploader)) " · " (when(file.created_at)) } }
                }
            }
            @for link in &detail.links {
                a href=(link.url) rel="noreferrer" { (app_icon("cicd")) span { b { (link.title) } small { (link.kind) " · " (when(link.at)) } } span class={ "badge " (link.state) } { (link.state) } }
            }
        }
    }
}

fn related(issue: &Issue, detail: &Detail, who: &People) -> Markup {
    let done = detail.children.iter().filter(|child| child.completed_at.is_some()).count() as i64;
    let total = detail.children.len() as i64;
    html! {
        @if total > 0 {
            div.head { h2 { "Sub-issues " span.dim { (done) "/" (total) } } (work::meter(done * 100 / total)) }
            @for child in &detail.children { (work::line(child, who, false)) }
        }
        @if !detail.relations.is_empty() { h2 { "Relations" } }
        @for relation in &detail.relations {
            a.line href={ "issues/" (relation.other) } title={ (issue.identifier()) " " (relation.label) " " (relation.other) } {
                span.chip { (relation.label) } (work::status_icon(&relation.status)) span.id { (relation.other) } span.title { (relation.title) }
            }
        }
    }
}

async fn issue(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
) -> Result<Response, Failure> {
    let issue = tracker.issue(&ctx, &key).await?;
    if issue.identifier() != key {
        return Ok(
            Redirect::to(&ctx.href(&format!("/issues/{}", issue.identifier()))).into_response(),
        );
    }
    let who = tracker.people(ctx.org_id).await?;
    let (org_id, id, project_id, user, plan_id) = (ctx.org_id, issue.id, issue.project_id, ctx.user_id, issue.plan_id);
    let viewer = crate::viewer(&ctx);
    let detail = tracker
        .db
        .call(move |conn| {
            Ok(Detail {
                comments: store::comments(conn, id)?,
                history: store::history(conn, id)?,
                relations: store::relations(conn, id, viewer)?,
                attachments: store::attachments(conn, id)?,
                links: store::links(conn, id)?,
                children: store::issues(conn, org_id, &format!("i.parent_id = ? AND i.archived_at IS NULL AND {}", store::visible(viewer)), vec![id.into()], "i.sort, i.id", 200)?,
                requests: crate::customers::requests(conn, org_id, "r.issue_id", id)?,
                ..personal(conn, id, user, choices(conn, org_id, viewer, project_id, plan_id)?)?
            })
        })
        .await?;
    let hint = hint(&tracker, &issue, org_id, viewer).await?;
    let can = ctx.role >= Role::Maintainer;
    let base = format!("issues/{key}");
    Ok(org_page(
        &ctx,
        &format!("{key} {}", issue.title),
        html! {
            header.head { (path("tracker", &format!("team/{}", issue.prefix), &issue.project, &key)) (menu(&issue, &detail, can, &who, ctx.user_id)) }
            div.split.doc data-live="issues" {
                div {
                    h1 { (issue.title) }
                    (tags(&issue, &detail))
                    (crate::attention::pinned(&detail.pings, &who, ctx.user_id, &key))
                    (suggestions(&hint, &issue, &who, &base, can))
                    @if !issue.description.is_empty() { div.md { (markdown(&issue.description)) } }
                    @if can {
                        button type="button" hidden data-key="r" onclick="const d=this.nextElementSibling;d.open=true;d.querySelector('[name=title]').select()" {}
                        details.edit.whole {
                            summary data-key="e" { @if issue.description.is_empty() { "Add a description" } @else { "Edit" } }
                            form.plan method="post" action=(base) {
                                input.big name="title" value=(issue.title) required aria-label="title";
                                textarea name="description" rows="10" placeholder="Add a description. Markdown, @mention people, CHI-12 links issues" aria-label="description" { (issue.description) }
                                div.actions { button type="button" onclick=(CANCEL) { "Cancel" } button.primary { "Save" } }
                            }
                        }
                    }
                }
                aside {
                    (properties(&issue, &detail, &who, can, &ctx.email))
                    p.dim.facts { "Updated " (when(issue.updated_at)) @if let Some(at) = issue.completed_at { br; "Closed " (when(at)) } }
                }
                div {
                    @if can { (quick(&issue, &detail, &base)) }
                    (related(&issue, &detail, &who))
                    (requests(&detail, &who, &base, can))
                    (attached(&detail, &who))
                    h2 { "Activity" }
                    (activity(&issue, &detail, &who, &ctx, &key))
                    @if can {
                        form.composer method="post" action={ (base) "/comments" } {
                            textarea name="body" rows="3" required placeholder="Leave a comment. Mention @claude or @codex to ask an agent" aria-label="comment" {}
                            div.actions { span.dim { "Markdown works" } button.primary { "Comment" } }
                        }
                    }
                }
            }
        },
    )
    .into_response())
}

async fn hint(tracker: &Tracker, issue: &Issue, org_id: i64, viewer: i64) -> Result<crate::triage::Hint, Failure> {
    if issue.status != "triage" {
        return Ok(crate::triage::Hint::default());
    }
    let found = issue.clone();
    Ok(tracker.db.call(move |conn| crate::triage::hint(conn, org_id, &found, viewer)).await?)
}

fn suggestions(hint: &crate::triage::Hint, issue: &Issue, who: &People, base: &str, can: bool) -> Markup {
    let labels: Vec<&str> = issue.labels.iter().chain(&hint.labels).map(String::as_str).collect();
    html! {
        @if !hint.similar.is_empty() {
            article.said {
                header { strong { "Triage suggestions" } span.dim { "Similar issues, possible duplicates" } }
                @for similar in &hint.similar {
                    div.similar {
                        (work::status_icon(&similar.status)) (autolink(&similar.identifier())) span { (similar.title) }
                        @if can {
                            form.end method="post" action={ (base) "/relations" } {
                                input type="hidden" name="kind" value="duplicate";
                                input type="hidden" name="other" value=(similar.identifier());
                                button.link { "Mark duplicate" }
                            }
                        }
                    }
                }
                @if can && (who.get(hint.assignee).is_some() || !hint.labels.is_empty()) {
                    form.similar method="post" action=(base) {
                        span {
                            @if let Some(person) = who.get(hint.assignee) { input type="hidden" name="assignee" value=(person.email); "Assign to " strong { (who.name(hint.assignee)) } " " }
                            @if !hint.labels.is_empty() { input type="hidden" name="labels" value=(labels.join(", ")); "Add labels " strong { (hint.labels.join(", ")) } }
                        }
                        button.end { "Apply" }
                    }
                }
            }
        }
    }
}

async fn update(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(mut changes): Form<Changes>,
) -> Result<Redirect, Failure> {
    let issue = tracker.issue(&ctx, &key).await?;
    if changes
        .project
        .as_deref()
        .is_some_and(|project| !project.eq_ignore_ascii_case(&issue.prefix))
    {
        changes.milestone = None;
    }
    let issue = tracker.save(&ctx, Some(&key), changes).await?;
    Ok(Redirect::to(
        &ctx.href(&format!("/issues/{}", issue.identifier())),
    ))
}

#[derive(Deserialize)]
struct Move {
    status: String,
    sort: f64,
}

async fn move_issue(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(to): Form<Move>,
) -> Result<StatusCode, Failure> {
    let changes = Changes {
        status: Some(to.status),
        sort: Some(to.sort),
        ..Changes::default()
    };
    tracker.save(&ctx, Some(&key), changes).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Said {
    #[serde(default)]
    body: String,
    #[serde(default)]
    parent: Option<i64>,
    #[serde(default)]
    delete: Option<String>,
}

async fn comment(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(said): Form<Said>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let issue = tracker.issue(&ctx, &key).await?;
    let id = tracker
        .comment(
            ctx.org_id,
            &issue,
            Some(ctx.user_id),
            &ctx.email,
            &said.body,
        )
        .await?;
    if let Some(parent) = said.parent {
        let issue_id = issue.id;
        tracker.db.call(move |conn| store::reply_to(conn, id, parent, issue_id)).await?;
    }
    Ok(Redirect::to(
        &ctx.href(&format!("/issues/{}#c{id}", issue.identifier())),
    ))
}

#[derive(Deserialize)]
struct React {
    emoji: String,
}

async fn react(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path((_, id)): Path<(String, i64)>,
    Form(react): Form<React>,
) -> Result<Redirect, Failure> {
    let key = tracker.react(&ctx, id, react.emoji).await?;
    Ok(Redirect::to(&ctx.href(&format!("/issues/{key}#c{id}"))))
}

async fn edit_comment(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path((_, id)): Path<(String, i64)>,
    Form(said): Form<Said>,
) -> Result<Redirect, Failure> {
    let key = tracker
        .edit_comment(
            &ctx,
            id,
            if said.delete.is_some() {
                None
            } else {
                Some(said.body)
            },
        )
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/issues/{key}"))))
}

#[derive(Deserialize)]
struct Relate {
    kind: String,
    other: String,
    #[serde(default)]
    remove: Option<String>,
}

async fn relate(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(form): Form<Relate>,
) -> Result<Redirect, Failure> {
    let issue = tracker.issue(&ctx, &key).await?;
    tracker
        .relate(&ctx, &issue, &form.kind, &form.other, form.remove.is_some())
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/issues/{key}"))))
}

#[derive(Deserialize)]
struct LinkForm {
    url: String,
    #[serde(default)]
    title: String,
}

async fn attach_link(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(form): Form<LinkForm>,
) -> Result<Redirect, Failure> {
    let issue = tracker.issue(&ctx, &key).await?;
    tracker
        .attach_link(&ctx, &issue, &form.title, &form.url)
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/issues/{key}"))))
}

async fn upload(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    mut form: Multipart,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let issue = tracker.issue(&ctx, &key).await?;
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|e| Failure::bad_request(&e.body_text()))?
    {
        if field.name() != Some("file") {
            continue;
        }
        let name = field.file_name().unwrap_or("file").to_owned();
        let mime = field
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_owned();
        let bytes = field
            .bytes()
            .await
            .map_err(|e| Failure::bad_request(&e.body_text()))?;
        tracker
            .upload(&ctx, &issue, &name, &mime, bytes.to_vec())
            .await?;
    }
    Ok(Redirect::to(&ctx.href(&format!("/issues/{key}"))))
}

#[derive(Deserialize)]
struct On {
    on: String,
}

async fn toggle(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    path: axum::extract::MatchedPath,
    Path(key): Path<String>,
    Form(form): Form<On>,
) -> Result<Redirect, Failure> {
    let issue = tracker.issue(&ctx, &key).await?;
    let on = form.on == "1";
    if path.as_str().ends_with("/archive") {
        tracker.archive(&ctx, &issue, on).await?;
    } else {
        tracker.set_subscribed(&ctx, &issue, on).await?;
    }
    Ok(Redirect::to(&ctx.href(&format!("/issues/{key}"))))
}

#[derive(Deserialize)]
struct Repeat {
    #[serde(default)]
    repeat: String,
}

async fn repeat(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(form): Form<Repeat>,
) -> Result<Redirect, Failure> {
    let issue = tracker.issue(&ctx, &key).await?;
    tracker.set_repeat(&ctx, &issue, form.repeat).await?;
    Ok(Redirect::to(&ctx.href(&format!("/issues/{key}"))))
}

#[derive(Deserialize)]
struct Remind {
    after: i64,
}

async fn remind(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(form): Form<Remind>,
) -> Result<Redirect, Failure> {
    let issue = tracker.issue(&ctx, &key).await?;
    let (org_id, user, issue_id, after) = (ctx.org_id, ctx.user_id, issue.id, form.after.clamp(60, 90 * 86400));
    tracker.db.call(move |conn| store::remind(conn, org_id, user, issue_id, after)).await?;
    Ok(Redirect::to(&ctx.href(&format!("/issues/{key}"))))
}

async fn file(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
) -> Result<Response, Failure> {
    let org_id = ctx.org_id;
    let found = tracker
        .db
        .call(move |conn| {
            let row = conn.query_row("SELECT title, file, mime FROM attachments WHERE id = ?1 AND org_id = ?2 AND file != ''", (id, org_id), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
            });
            rusqlite::OptionalExtension::optional(row)
        })
        .await?;
    let (title, file, mime) = found.ok_or_else(Failure::not_found)?;
    let bytes = tokio::fs::read(tracker.files.join(&file))
        .await
        .map_err(|_| Failure::not_found())?;
    let inline = INLINE.contains(&mime.as_str());
    let name: String = title
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .collect();
    let disposition = format!(
        "{}; filename=\"{name}\"; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        url_encode(&title)
    );
    let headers = [
        (
            header::CONTENT_TYPE,
            if inline {
                mime
            } else {
                "application/octet-stream".to_owned()
            },
        ),
        (header::CONTENT_DISPOSITION, disposition),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        (
            header::CONTENT_SECURITY_POLICY,
            "sandbox; default-src 'none'; img-src 'self'".to_owned(),
        ),
        (header::CACHE_CONTROL, "private, max-age=86400".to_owned()),
    ];
    Ok((headers, bytes).into_response())
}

#[cfg(test)]
mod tests {
    #[test]
    fn csv_quotes_and_defuses_formulas() {
        assert_eq!(super::csv(&["a \"b\"", "=1+1", ""]), "\"a \"\"b\"\"\",\"'=1+1\",\"\"\r\n");
    }
}
