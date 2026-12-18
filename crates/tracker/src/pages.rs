use axum::{
    Extension, Form, Json, Router,
    extract::{Path, Query, State},
    response::{Html, Redirect},
    routing::{get, post},
};
use maud::{Markup, html};
use serde::Deserialize;
use serde_json::{Value, json};
use shell::{Ctx, Failure, Role, app_icon, day, empty, markdown, org_page, path, url_encode, when};

use crate::{
    Tracker,
    store::{self, Project, ProjectFields},
    ui::status_name,
    work::{avatar, line, meter, progress},
};

pub fn routes() -> Router<Tracker> {
    Router::new()
        .route("/projects", get(projects).post(create_project))
        .route("/projects/{key}", get(project).post(update_project))
        .route("/projects/{key}/milestones", post(save_milestone))
        .route("/docs", get(docs).post(create_doc))
        .route("/docs/new", get(new_doc))
        .route("/docs/{id}", get(doc).post(update_doc))
        .route("/inbox", get(inbox))
        .route("/inbox/read", post(read))
        .route("/inbox/settings", post(notice_settings))
        .route("/labels", get(labels).post(save_label))
        .route("/templates", get(templates).post(save_template))
        .route("/views", get(views).post(save_view))
        .route("/views/{id}/delete", post(delete_view))
        .route("/search.json", get(search))
}

fn percent(done: i64, total: i64) -> i64 {
    if total == 0 { 0 } else { done * 100 / total }
}

fn project_form(project: Option<&Project>, who: &crate::People, repos: &[shell::Repo]) -> Markup {
    let text = |get: fn(&Project) -> &str| project.map(get).unwrap_or("");
    html! {
        label { "Name " input name="name" required value=(text(|p| &p.name)); }
        label { "Issue prefix " input name="prefix" required placeholder="CHI" pattern="[A-Za-z][A-Za-z0-9]{0,9}" value=(text(|p| &p.prefix)); }
        label { "Description " textarea name="description" rows="4" { (text(|p| &p.description)) } }
        label { "Status " select name="status" { @for status in store::PROJECT_STATUSES { option value=(status) selected[project.is_some_and(|p| p.status == status)] { (status_name(status)) } } } }
        label { "Lead " select name="lead" {
            option value="" { "Nobody" }
            @for person in who.0.iter().filter(|person| !person.agent) { option value=(person.handle()) selected[project.is_some_and(|p| p.lead == Some(person.id))] { (person.handle()) } }
        } }
        label { "Target date " input name="target_date" type="date" value=(text(|p| &p.target_date)); }
        label { "Repository " select name="repo" {
            option value="" { "None" }
            @for repo in repos { option value=(repo.id) selected[project.is_some_and(|p| p.repo_id == Some(repo.id))] { (repo.name) } }
        } }
    }
}

async fn projects(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Html<String>, Failure> {
    let (org_id, viewer) = (ctx.org_id, crate::viewer(&ctx));
    let projects = tracker
        .db
        .call(move |conn| store::projects(conn, org_id, viewer))
        .await?;
    let who = tracker.people(org_id).await?;
    let repos = tracker.shell.repos(org_id).await?;
    Ok(org_page(
        &ctx,
        "Teams",
        html! {
            header.head {
                h1 { "Teams" }
                @if ctx.role >= Role::Maintainer {
                    details.display.wide open[projects.is_empty()] {
                        summary { "New team" }
                        form method="post" action="projects" { (project_form(None, &who, &repos)) button.primary { "Create team" } }
                    }
                }
            }
            div data-live="issues" {
                @if projects.is_empty() { (empty("projects", "No teams yet", "A team owns its issues and their prefix, like CHI-12.")) }
                @for p in &projects {
                    div.line.tall {
                        span.chip { (p.prefix) }
                        a.title href={ "projects/" (p.prefix) } { b { (p.name) } small { (status_name(&p.status)) @if !p.target_date.is_empty() { " · target " (day(&p.target_date)) } } }
                        (meter(percent(p.done, p.total)))
                        span.num { (p.done) "/" (p.total) }
                        (avatar(&who, p.lead))
                    }
                }
            }
        },
    ))
}

#[derive(Deserialize, Default)]
pub(crate) struct ProjectInput {
    pub prefix: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub lead: Option<String>,
    pub target_date: Option<String>,
    pub repo: Option<String>,
}

impl Tracker {
    pub(crate) async fn project_fields(
        &self,
        ctx: &Ctx,
        input: ProjectInput,
    ) -> Result<ProjectFields, Failure> {
        let ProjectInput {
            prefix,
            name,
            description,
            status,
            lead,
            target_date,
            repo,
        } = input;
        let who = self.people(ctx.org_id).await?;
        let lead = match lead.as_deref().map(str::trim) {
            None => None,
            Some("" | "none") => Some(None),
            Some(handle) => Some(Some(
                who.find(handle)
                    .ok_or_else(|| Failure::bad_request(&format!("nobody called {handle} here")))?
                    .id,
            )),
        };
        let repos = self.shell.repos(ctx.org_id).await?;
        let repo_id = match repo.as_deref().map(str::trim) {
            None => None,
            Some("" | "none") => Some(None),
            Some(repo) => Some(Some(
                repos
                    .iter()
                    .find(|r| {
                        r.id.to_string() == repo
                            || r.name.eq_ignore_ascii_case(repo)
                            || r.url == repo
                    })
                    .ok_or_else(|| Failure::bad_request(&format!("no repository {repo}")))?
                    .id,
            )),
        };
        Ok(ProjectFields {
            prefix,
            name,
            description,
            lead,
            status: status.filter(|status| !status.is_empty()),
            target_date,
            repo_id,
        })
    }

    pub(crate) async fn save_project(
        &self,
        ctx: &Ctx,
        key: Option<String>,
        fields: ProjectFields,
    ) -> Result<String, Failure> {
        let org_id = ctx.org_id;
        self.change(ctx, "issues", move |conn| {
            store::save_project(conn, org_id, key.as_deref(), fields)
        })
        .await
    }
}

async fn create_project(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Form(form): Form<ProjectInput>,
) -> Result<Redirect, Failure> {
    let fields = tracker.project_fields(&ctx, form).await?;
    let prefix = tracker.save_project(&ctx, None, fields).await?;
    Ok(Redirect::to(&ctx.href(&format!("/projects/{prefix}"))))
}

async fn update_project(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(form): Form<ProjectInput>,
) -> Result<Redirect, Failure> {
    let fields = tracker.project_fields(&ctx, form).await?;
    let prefix = tracker.save_project(&ctx, Some(key), fields).await?;
    Ok(Redirect::to(&ctx.href(&format!("/projects/{prefix}"))))
}

async fn project(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
) -> Result<Html<String>, Failure> {
    let (org_id, viewer) = (ctx.org_id, crate::viewer(&ctx));
    let lookup = key.clone();
    let (project, milestones, docs) = tracker
        .db
        .call(move |conn| {
            let Some(project) = store::projects(conn, org_id, viewer)?.into_iter().find(|p| {
                p.prefix.eq_ignore_ascii_case(&lookup) || p.name.eq_ignore_ascii_case(&lookup)
            }) else {
                return Ok((None, Vec::new(), Vec::new()));
            };
            let milestones = store::milestones(conn, project.id)?;
            let docs = store::documents(conn, org_id, &project.prefix, "", 50)?;
            Ok((Some(project), milestones, docs))
        })
        .await?;
    let project = project.ok_or_else(Failure::not_found)?;
    let who = tracker.people(org_id).await?;
    let repos = tracker.shell.repos(org_id).await?;
    let open = tracker
        .list(
            &ctx,
            &format!("project:{} is:open", project.prefix),
            "priority",
            200,
        )
        .await?;
    let can = ctx.role >= Role::Maintainer;
    Ok(org_page(
        &ctx,
        &project.name,
        html! {
            header.head {
                (path("projects", "projects", "Teams", &project.name))
                div.actions {
                    a.button.ghost href={ "team/" (project.prefix) } { "Issues" }
                    @if can {
                        details.display.wide { summary { "Edit" } form method="post" action={ "projects/" (project.prefix) } { (project_form(Some(&project), &who, &repos)) button.primary { "Save" } } }
                        a.button.primary href={ "issues/new?project=" (project.prefix) } data-key="c" { "New issue" }
                    }
                }
            }
            div.split.doc data-live="issues" {
                div {
                    h1 { (project.name) }
                    @if !project.description.is_empty() { div.md { (markdown(&project.description)) } }
                }
                aside {
                    h3 { "Progress" }
                    (progress(project.done, project.total, percent(project.done, project.total)))
                    dl {
                        dt { "key" } dd { (project.prefix) }
                        dt { "status" } dd { (status_name(&project.status)) }
                        dt { "lead" } dd { @if project.lead.is_some() { (avatar(&who, project.lead)) (who.name(project.lead)) } @else { span.dim { "Nobody" } } }
                        @if !project.target_date.is_empty() { dt { "target" } dd { (day(&project.target_date)) } }
                        @if let Some(repo) = repos.iter().find(|repo| Some(repo.id) == project.repo_id) { dt { "repository" } dd { a href=(repo.url) { (repo.name) } } }
                    }
                }
                div {
                    div.head { h2 { "Milestones" } }
                    @for m in &milestones { (milestone(m, &project.prefix, can)) }
                    @if can { details.add { summary { "Add milestone" } (milestone_form(None, &project.prefix)) } }

                    h2 { "Documents" }
                    @for d in &docs { (doc_line(d, &who)) }
                    @if can { a.more href={ "docs/new?project=" (project.prefix) } { "New document" } }

                    h2 { "Open issues " span.dim { (open.len()) } }
                    @for issue in &open { (line(issue, &who, false)) }
                }
            }
        },
    ))
}

fn milestone(m: &store::Milestone, prefix: &str, can: bool) -> Markup {
    html! {
        div.line.tall {
            a.title href={ "issues?q=" (url_encode(&format!("project:{prefix} milestone:\"{}\"", m.name))) } {
                b { (m.name) }
                small { @if !m.target_date.is_empty() { "Target " (day(&m.target_date)) } @if !m.description.is_empty() { " · " (m.description) } }
            }
            (meter(percent(m.done, m.total)))
            span.num { (m.done) "/" (m.total) }
            @if can { details.display { summary aria-label="edit milestone" { (app_icon("more")) } (milestone_form(Some(m), prefix)) } }
        }
    }
}

fn milestone_form(m: Option<&store::Milestone>, prefix: &str) -> Markup {
    html! {
        form method="post" action={ "projects/" (prefix) "/milestones" } {
            @if let Some(m) = m { input type="hidden" name="id" value=(m.id); }
            label { "Name " input name="name" value=[m.map(|m| &m.name)] required; }
            label { "Target date " input name="target_date" type="date" value=[m.map(|m| &m.target_date)]; }
            label { "Description " textarea name="description" rows="3" { @if let Some(m) = m { (m.description) } } }
            button.primary { "Save milestone" }
        }
    }
}

#[derive(Deserialize)]
struct MilestoneForm {
    #[serde(default)]
    id: Option<i64>,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    target_date: String,
}

impl Tracker {
    pub(crate) async fn save_milestone(
        &self,
        ctx: &Ctx,
        project: String,
        id: Option<i64>,
        name: String,
        description: String,
        target_date: String,
    ) -> Result<i64, Failure> {
        let org_id = ctx.org_id;
        self.change(ctx, "issues", move |conn| {
            let (project_id, _) = store::project_by_key(conn, org_id, &project)?
                .ok_or_else(|| store::Problem::Invalid(format!("no project {project}")))?;
            store::save_milestone(conn, project_id, id, &name, &description, &target_date)
        })
        .await
    }
}

async fn save_milestone(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(form): Form<MilestoneForm>,
) -> Result<Redirect, Failure> {
    tracker
        .save_milestone(
            &ctx,
            key.clone(),
            form.id,
            form.name,
            form.description,
            form.target_date,
        )
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/projects/{key}"))))
}

#[derive(Deserialize, Default)]
struct DocQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    project: String,
}

async fn docs(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Query(query): Query<DocQuery>,
) -> Result<Html<String>, Failure> {
    let org_id = ctx.org_id;
    let (project, text) = (query.project.clone(), query.q.clone());
    let docs = tracker
        .db
        .call(move |conn| store::documents(conn, org_id, &project, &text, 200))
        .await?;
    let who = tracker.people(org_id).await?;
    Ok(org_page(
        &ctx,
        "Docs",
        html! {
            header.head {
                h1 { "Docs" }
                @if ctx.role >= Role::Maintainer { a.button href="docs/new" data-key="c" { "New document" } }
            }
            form.toolbar method="get" action="docs" { input type="search" name="q" value=(query.q) placeholder="Search documents" aria-label="Search documents"; input type="hidden" name="project" value=(query.project); }
            div data-live="docs" {
                @if docs.is_empty() { (empty("docs", if query.q.is_empty() { "No documents yet" } else { "No matches" }, "Specs, decisions and runbooks live here, in Markdown.")) }
                @for d in &docs { (doc_line(d, &who)) }
            }
        },
    ))
}

fn doc_line(d: &store::Document, who: &crate::People) -> Markup {
    html! {
        div.line.tall {
            (app_icon("docs"))
            a.title href={ "docs/" (d.id) } { b { (d.title) } small { @if !d.project.is_empty() { (d.project) " · " } (who.name(d.author)) } }
            span.when { (when(d.updated_at)) }
        }
    }
}

fn doc_form(action: &str, title: &str, body: &str, project: &str, projects: &[Project]) -> Markup {
    html! {
        form.plan method="post" action=(action) {
            input.big name="title" required value=(title) placeholder="Document title" aria-label="title";
            label { "Team " select name="project" { option value="" { "None" } @for p in projects { option value=(p.prefix) selected[p.prefix.eq_ignore_ascii_case(project)] { (p.prefix) " · " (p.name) } } } }
            textarea name="body" rows="24" placeholder="Write in Markdown" aria-label="body" { (body) }
            div.actions { button.primary { "Save document" } }
        }
    }
}

async fn new_doc(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Query(query): Query<DocQuery>,
) -> Result<Html<String>, Failure> {
    ctx.require(Role::Maintainer)?;
    let (org_id, viewer) = (ctx.org_id, crate::viewer(&ctx));
    let projects = tracker
        .db
        .call(move |conn| store::projects(conn, org_id, viewer))
        .await?;
    Ok(org_page(
        &ctx,
        "New document",
        html! { header.head { (path("docs", "docs", "Docs", "New document")) } div.narrow { (doc_form("docs", "", "", &query.project, &projects)) } },
    ))
}

#[derive(Deserialize)]
struct DocForm {
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    project: String,
}

impl Tracker {
    pub(crate) async fn save_document(
        &self,
        ctx: &Ctx,
        id: Option<i64>,
        title: String,
        body: String,
        project: Option<String>,
    ) -> Result<i64, Failure> {
        let (org_id, author) = (ctx.org_id, ctx.user_id);
        let id = self
            .change(ctx, "docs", move |conn| {
                store::save_document(conn, org_id, author, id, &title, &body, project.as_deref())
            })
            .await?;
        Ok(id)
    }
}

async fn create_doc(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Form(form): Form<DocForm>,
) -> Result<Redirect, Failure> {
    let id = tracker
        .save_document(&ctx, None, form.title, form.body, Some(form.project))
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/docs/{id}"))))
}

async fn update_doc(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
    Form(form): Form<DocForm>,
) -> Result<Redirect, Failure> {
    tracker
        .save_document(&ctx, Some(id), form.title, form.body, Some(form.project))
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/docs/{id}"))))
}

async fn doc(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
) -> Result<Html<String>, Failure> {
    let (org_id, viewer) = (ctx.org_id, crate::viewer(&ctx));
    let (doc, projects) = tracker
        .db
        .call(move |conn| {
            Ok((
                store::document(conn, org_id, id)?,
                store::projects(conn, org_id, viewer)?,
            ))
        })
        .await?;
    let doc = doc.ok_or_else(Failure::not_found)?;
    let who = tracker.people(org_id).await?;
    Ok(org_page(
        &ctx,
        &doc.title,
        html! {
            header.head { (path("docs", "docs", "Docs", &doc.title)) }
            article.narrow data-live="docs" {
                h1 { (doc.title) }
                p.dim { @if !doc.project.is_empty() { a href={ "projects/" (doc.project) } { (doc.project) } " · " } (who.name(doc.author)) " · edited " (when(doc.updated_at)) }
                div.md { (markdown(&doc.body)) }
                @if ctx.role >= Role::Maintainer {
                    details.edit.whole { summary data-key="e" { "Edit" } (doc_form(&format!("docs/{id}"), &doc.title, &doc.body, &doc.project, &projects)) }
                }
            }
        },
    ))
}

#[derive(Deserialize)]
struct InboxQuery {
    #[serde(default)]
    all: Option<String>,
}

async fn inbox(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Query(query): Query<InboxQuery>,
) -> Result<Html<String>, Failure> {
    let (org_id, user, unread, viewer) = (ctx.org_id, ctx.user_id, query.all.is_none(), crate::viewer(&ctx));
    let (items, muted) = tracker
        .db
        .call(move |conn| Ok((store::notifications(conn, org_id, user, viewer, unread, 200)?, store::muted(conn, org_id, user)?)))
        .await?;
    let who = tracker.people(org_id).await?;
    Ok(org_page(
        &ctx,
        "Inbox",
        html! {
            header.head {
                h1 { "Inbox" }
                div.actions {
                    @if items.iter().any(|item| !item.read) { form method="post" action="inbox/read" { button.ghost { (app_icon("check")) "Mark all read" } } }
                    details.display {
                        summary aria-label="notification settings" title="Notification settings" { (app_icon("settings")) }
                        form method="post" action="inbox/settings" {
                            @for (kind, name) in store::NOTICES {
                                label { input type="checkbox" name=(kind) value="1" checked[!muted.iter().any(|m| m == kind)]; " " (name) }
                            }
                            button.primary { "Save" }
                        }
                    }
                }
            }
            div.tabs data-live="issues inbox" {
                a href="inbox" aria-current=[unread.then_some("page")] { "Unread" }
                a href="inbox?all=1" aria-current=[(!unread).then_some("page")] { "All" }
            }
            @if items.is_empty() { (empty("inbox", "You're all caught up", "Mentions, assignments and replies show up here.")) }
            @for item in &items { (notice(item, &who)) }
        },
    ))
}

fn notice(item: &store::Notification, who: &crate::People) -> Markup {
    let src = item.plan.is_none().then(|| format!("issues/{}/peek", item.issue));
    html! { div.peeked { (notice_line(item, who)) @if src.is_some() { (crate::chev(src)) } } }
}

fn notice_line(item: &store::Notification, who: &crate::People) -> Markup {
    html! {
        div.line.tall.notice.unread[!item.read] {
            (avatar(who, item.actor))
            a.title href=(match &item.plan { Some((id, _)) => format!("plans/{id}"), None => format!("issues/{}", item.issue) })
                onclick={ "navigator.sendBeacon('inbox/read',new URLSearchParams({id:" (item.id) "}))" } {
                b { @if let Some((_, name)) = &item.plan { (name) } @else { (item.title) } }
                small { (if item.actor.is_none() { "chi".to_owned() } else { who.name(item.actor) }) " " (item.text) @if item.plan.is_none() { " · " (item.issue) } }
            }
            @if item.snoozed { span.chip { (app_icon("clock")) "Snoozed" } }
            span.when { (when(item.created_at)) }
            details.display {
                summary aria-label="notification options" { (app_icon("more")) }
                form.pop method="post" action="inbox/read" {
                    input type="hidden" name="id" value=(item.id);
                    @if item.read { button name="unread" value="1" { "Mark unread" } } @else {
                        button { "Mark read" }
                        hr;
                        span.dim { "Snooze" }
                        @for (seconds, label) in [(3600, "For 1 hour"), (86400, "Until tomorrow"), (604_800, "For 1 week")] { button name="snooze" value=(seconds) { (label) } }
                    }
                }
            }
        }
    }
}

async fn notice_settings(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Form(on): Form<std::collections::HashMap<String, String>>,
) -> Result<Redirect, Failure> {
    let (org_id, user) = (ctx.org_id, ctx.user_id);
    let on: Vec<String> = on.into_keys().collect();
    tracker.db.call(move |conn| store::atomic(conn, |tx| Ok(store::mute(tx, org_id, user, &on)?))).await?.map_err(|m| Failure::bad_request(&m))?;
    Ok(Redirect::to(&ctx.href("/inbox")))
}

#[derive(Deserialize)]
struct ReadForm {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    unread: Option<String>,
    #[serde(default)]
    snooze: Option<i64>,
}

async fn read(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Form(form): Form<ReadForm>,
) -> Result<Redirect, Failure> {
    tracker.mark(&ctx, form.id, form.unread.is_none() && form.snooze.is_none(), form.snooze.unwrap_or(0)).await?;
    Ok(Redirect::to(&ctx.href("/inbox")))
}

async fn labels(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Html<String>, Failure> {
    let org_id = ctx.org_id;
    let labels = tracker
        .db
        .call(move |conn| store::labels(conn, org_id))
        .await?;
    let can = ctx.role >= Role::Maintainer;
    Ok(org_page(
        &ctx,
        "Labels",
        html! {
            header.head {
                h1 { "Labels" }
                @if can { details.display { summary { "New label" } (label_form(None)) } }
            }
            @if labels.is_empty() { (empty("labels", "No labels yet", "Labels sort issues across teams, like bug or customer.")) }
            @for (i, label) in labels.iter().enumerate() {
                @if let Some((group, _)) = label.name.split_once('/') {
                    @if labels[..i].last().and_then(|prev| prev.name.split_once('/')).is_none_or(|(prev, _)| !prev.eq_ignore_ascii_case(group)) { h2 { (group) } }
                }
                div.line {
                    i.dot style={ "background:" (label.color) } {}
                    a.title href={ "issues?q=" (url_encode(&format!("label:\"{}\" is:open", label.name))) } { (label.name) }
                    span.when { (label.open) " open" }
                    @if can { details.display { summary aria-label={ "edit " (label.name) } { (app_icon("more")) } (label_form(Some((&label.name, &label.color)))) } }
                }
            }
        },
    ))
}

fn label_form(label: Option<(&str, &str)>) -> Markup {
    let (name, color) = label.unwrap_or(("", "#8a8f98"));
    html! {
        form method="post" action="labels" {
            @if label.is_some() { input type="hidden" name="name" value=(name); }
            label { "Name " input name=(if label.is_some() { "new_name" } else { "name" }) value=(name) required; }
            label { "Colour " input name="color" type="color" value=(color); }
            button.primary { (if label.is_some() { "Save" } else { "Add label" }) }
        }
    }
}

#[derive(Deserialize)]
struct LabelForm {
    name: String,
    #[serde(default)]
    new_name: Option<String>,
    #[serde(default)]
    color: Option<String>,
}

async fn save_label(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Form(form): Form<LabelForm>,
) -> Result<Redirect, Failure> {
    let org_id = ctx.org_id;
    tracker
        .change(&ctx, "issues", move |conn| {
            store::save_label(
                conn,
                org_id,
                &form.name,
                form.new_name.as_deref(),
                form.color.as_deref(),
            )
        })
        .await?;
    Ok(Redirect::to(&ctx.href("/labels")))
}

async fn templates(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Html<String>, Failure> {
    let org_id = ctx.org_id;
    let templates = tracker
        .db
        .call(move |conn| store::templates(conn, org_id))
        .await?;
    let can = ctx.role >= Role::Maintainer;
    let form = |name: &str, title: &str, description: &str, fields: &Value| {
        html! {
            form method="post" action="templates" {
                label { "Name " input name="name" required value=(name); }
                label { "Issue title " input name="title" value=(title); }
                label { "Description " textarea name="description" rows="8" { (description) } }
                label { "Fields, as JSON (project, status, priority, assignee, labels, estimate) " textarea.code name="fields" rows="3" { (if fields.is_null() { "{}".to_owned() } else { fields.to_string() }) } }
                div.actions { button.primary { "Save template" } @if !name.is_empty() { button.danger name="delete" value="1" { "Delete" } } }
            }
        }
    };
    Ok(org_page(
        &ctx,
        "Templates",
        html! {
            header.head {
                h1 { "Issue templates" }
                @if can { details.display.wide { summary { "New template" } (form("", "", "", &Value::Null)) } }
            }
            @if templates.is_empty() { (empty("docs", "No templates yet", "A template fills in a new issue: title, description and fields.")) }
            @for t in &templates {
                div.line.tall {
                    a.title href={ "issues/new?template=" (url_encode(&t.name)) } { b { (t.name) } small { (t.title) } }
                    @if can { details.display.wide { summary aria-label={ "edit " (t.name) } { (app_icon("more")) } (form(&t.name, &t.title, &t.description, &t.fields)) } }
                }
            }
        },
    ))
}

#[derive(Deserialize)]
struct TemplateForm {
    name: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    fields: String,
    #[serde(default)]
    delete: Option<String>,
}

impl Tracker {
    pub(crate) async fn save_template(
        &self,
        ctx: &Ctx,
        name: String,
        title: String,
        description: String,
        fields: Value,
        delete: bool,
    ) -> Result<(), Failure> {
        let org_id = ctx.org_id;
        let name = name.trim().to_owned();
        if name.is_empty() || !fields.is_object() {
            return Err(Failure::bad_request(
                "a template needs a name, and its fields are a JSON object",
            ));
        }
        self.change(ctx, "issues", move |conn| {
            if delete {
                conn.execute("DELETE FROM templates WHERE org_id = ?1 AND name = ?2", (org_id, &name))?;
            } else {
                conn.execute(
                    "INSERT INTO templates (org_id, name, title, description, fields) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (org_id, name) DO UPDATE SET title = excluded.title, description = excluded.description, fields = excluded.fields",
                    (org_id, &name, title, description, fields.to_string()),
                )?;
            }
            Ok(())
        })
        .await
    }
}

async fn save_template(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Form(form): Form<TemplateForm>,
) -> Result<Redirect, Failure> {
    let fields: Value = serde_json::from_str(if form.fields.trim().is_empty() {
        "{}"
    } else {
        &form.fields
    })
    .map_err(|e| Failure::bad_request(&format!("fields: {e}")))?;
    tracker
        .save_template(
            &ctx,
            form.name,
            form.title,
            form.description,
            fields,
            form.delete.is_some(),
        )
        .await?;
    Ok(Redirect::to(&ctx.href("/templates")))
}

async fn views(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Html<String>, Failure> {
    let (org_id, user) = (ctx.org_id, ctx.user_id);
    let views = tracker
        .db
        .call(move |conn| store::views(conn, org_id, user))
        .await?;
    let who = tracker.people(org_id).await?;
    Ok(org_page(
        &ctx,
        "Views",
        html! {
            header.head { h1 { "Views" } a.button href="issues" { "New view" } }
            @if views.is_empty() { (empty("views", "No views yet", "Filter the issues, then save the filter as a view.")) }
            @for view in &views {
                div.line.tall {
                    (app_icon("views"))
                    a.title href={ "issues?q=" (url_encode(&view.query)) "&layout=" (view.layout) } { b { (view.name) } small { (view.query) } }
                    span.chip { (status_name(&view.layout)) }
                    @if !view.shared { span.chip { "Private" } }
                    (avatar(&who, Some(view.owner)))
                    @if view.owner == ctx.user_id || ctx.role == Role::Owner {
                        details.display { summary aria-label={ "options for " (view.name) } { (app_icon("more")) } form.pop method="post" action={ "views/" (view.id) "/delete" } { button.danger { "Delete view" } } }
                    }
                }
            }
            details.add { summary { "Filter syntax" } p.dim { code { (crate::query::HELP) } } }
        },
    ))
}

#[derive(Deserialize)]
struct ViewForm {
    name: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    layout: String,
    #[serde(default)]
    shared: Option<String>,
}

impl Tracker {
    pub(crate) async fn save_view(
        &self,
        ctx: &Ctx,
        name: String,
        query: String,
        layout: String,
        shared: bool,
    ) -> Result<i64, Failure> {
        let who = self.people(ctx.org_id).await?;
        crate::query::compile(&query, ctx.user_id, &who).map_err(|e| Failure::bad_request(&e))?;
        let name = name.trim().to_owned();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(Failure::bad_request(
                "a view needs a name of up to 80 characters",
            ));
        }
        let layout = if layout == "board" { "board" } else { "list" };
        let (org_id, user) = (ctx.org_id, ctx.user_id);
        self.change(ctx, "issues", move |conn| {
            conn.execute("INSERT INTO views (org_id, owner, name, query, layout, shared) VALUES (?1, ?2, ?3, ?4, ?5, ?6)", (org_id, user, name, query, layout, shared))?;
            Ok(conn.last_insert_rowid())
        })
        .await
    }
}

async fn save_view(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Form(form): Form<ViewForm>,
) -> Result<Redirect, Failure> {
    let layout = form.layout.clone();
    let query = form.query.clone();
    tracker
        .save_view(
            &ctx,
            form.name,
            form.query,
            form.layout,
            form.shared.is_some(),
        )
        .await?;
    Ok(Redirect::to(&ctx.href(&format!(
        "/issues?q={}&layout={layout}",
        url_encode(&query)
    ))))
}

async fn delete_view(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
) -> Result<Redirect, Failure> {
    let (org_id, user, owner) = (ctx.org_id, ctx.user_id, ctx.role == Role::Owner);
    let deleted = tracker
        .db
        .call(move |conn| {
            conn.execute(
                "DELETE FROM views WHERE id = ?1 AND org_id = ?2 AND (owner = ?3 OR ?4)",
                (id, org_id, user, owner),
            )
        })
        .await?;
    if deleted == 0 {
        return Err(Failure::not_found());
    }
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href("/views")))
}

const PAGES: [(&str, &str); 15] = [
    ("Inbox", "inbox"),
    ("My issues", "my-issues"),
    ("Issues", "issues"),
    ("Board", "issues?layout=board"),
    ("Projects", "plans"),
    ("Initiatives", "initiatives"),
    ("Insights", "insights"),
    ("Docs", "docs"),
    ("Views", "views"),
    ("Teams", "projects"),
    ("Labels", "labels"),
    ("Templates", "templates"),
    ("Errors", "bugs"),
    ("CI/CD", "builds"),
    ("Agents", "agents"),
];

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
}

async fn search(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Value>, Failure> {
    Ok(Json(Value::Array(tracker.search(&ctx, &query.q, 8).await?)))
}

impl Tracker {
    pub(crate) async fn search(
        &self,
        ctx: &Ctx,
        text: &str,
        limit: i64,
    ) -> Result<Vec<Value>, Failure> {
        let text = text.trim().to_owned();
        let lower = text.to_lowercase();
        let mut found: Vec<Value> = PAGES
            .iter()
            .filter(|(name, _)| name.to_lowercase().contains(&lower))
            .map(|(name, url)| json!({ "title": name, "url": url, "hint": "Page" }))
            .collect();
        let issues = match self.list(ctx, &text, "updated", limit).await {
            Ok(issues) => issues,
            Err(_) => self
                .list(
                    ctx,
                    &format!("\"{}\"", text.replace('"', "")),
                    "updated",
                    limit,
                )
                .await
                .unwrap_or_default(),
        };
        found.extend(issues.iter().map(|i| json!({ "title": format!("{} {}", i.identifier(), i.title), "url": format!("issues/{}", i.identifier()), "hint": crate::ui::status_name(&i.status) })));
        let (org_id, viewer) = (ctx.org_id, crate::viewer(ctx));
        let words = text.clone();
        let (projects, docs) = self
            .db
            .call(move |conn| {
                let projects = store::projects(conn, org_id, viewer)?;
                let docs = if words.is_empty() {
                    Vec::new()
                } else {
                    store::documents(conn, org_id, "", &words, limit)?
                };
                Ok((projects, docs))
            })
            .await?;
        found.extend(
            projects
                .iter()
                .filter(|p| p.name.to_lowercase().contains(&lower) || p.prefix.to_lowercase().contains(&lower))
                .take(limit as usize)
                .map(|p| json!({ "title": p.name, "url": format!("projects/{}", p.prefix), "hint": "Team" })),
        );
        found.extend(docs.iter().map(
            |d| json!({ "title": d.title, "url": format!("docs/{}", d.id), "hint": "Document" }),
        ));
        Ok(found)
    }
}
