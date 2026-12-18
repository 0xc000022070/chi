use axum::{
    Extension, Form, Json, Router,
    extract::{Path, Query, State},
    response::{Html, Redirect},
    routing::{get, post},
};
use maud::{Markup, PreEscaped, html};
use rusqlite::types::Value;
use serde::Deserialize;
use serde_json::json;
use shell::{Ctx, Failure, Role, app_icon, day, empty, markdown, now, org_page, path, url_encode, when};

const SUBTEAMS: &str = "WITH RECURSIVE t(id) AS (SELECT ? UNION SELECT c.id FROM projects c JOIN t ON c.parent_id = t.id) SELECT id FROM t";

use crate::{
    Changes, PRIORITIES, People, STATUSES, Tracker,
    cycles::{self, Cycle},
    plans::{self, Plan, PlanFields},
    store::{self, Issue, Project},
    triage,
    ui::status_name,
};

pub fn routes() -> Router<Tracker> {
    Router::new()
        .route("/nav.json", get(nav))
        .route("/my-issues", get(my_issues))
        .route("/archive", get(archive))
        .route("/issues/bulk", post(bulk))
        .route("/team/{key}", get(team))
        .route("/team/{key}/triage", get(triage).post(sort_triage))
        .route("/team/{key}/cycles", get(team_cycles).post(configure_cycles))
        .route("/team/{key}/cycles/{number}", get(cycle))
        .route("/team/{key}/settings", get(team_settings).post(save_team_settings))
        .route("/plans", get(plan_list).post(save_plan))
        .route("/plans/new", get(new_plan))
        .route("/plans/{id}", get(plan).post(save_plan))
        .route("/plans/{id}/updates", post(post_update))
        .route("/plans/{id}/milestones", post(change_milestone))
        .route("/plans/{id}/dependencies", post(depend))
        .route("/plans/{id}/copy", post(copy_plan))
        .route("/plans/{id}/subscribe", post(subscribe_plan))
}

const STATUS_COLORS: [(&str, &str); 8] = [
    ("triage", "#f2994a"),
    ("backlog", "#95a2b3"),
    ("todo", "#95a2b3"),
    ("in_progress", "#f2c94c"),
    ("in_review", "#4cb782"),
    ("done", "#5e6ad2"),
    ("cancelled", "#95a2b3"),
    ("duplicate", "#95a2b3"),
];

pub fn status_icon(status: &str) -> Markup {
    let color = STATUS_COLORS
        .iter()
        .find(|(name, _)| *name == status)
        .map_or("#95a2b3", |(_, color)| color);
    let ring = |dash: &str| {
        html! { circle cx="7" cy="7" r="6" fill="none" stroke=(color) stroke-width="1.5" stroke-dasharray=(dash) {} }
    };
    html! {
        svg.icon width="14" height="14" viewBox="0 0 14 14" role="img" aria-label=(status_name(status)) {
            title { (status_name(status)) }
            @match status {
                "backlog" => (ring("1.4 1.74")),
                "todo" => (ring("none")),
                "triage" => { (ring("none")) circle cx="7" cy="7" r="2.5" fill=(color) {} }
                "in_progress" => { (ring("none")) path d="M7 3a4 4 0 0 1 0 8z" fill=(color) {} }
                "in_review" => { (ring("none")) path d="M7 3a4 4 0 1 1-4 4h4z" fill=(color) {} }
                "done" => { circle cx="7" cy="7" r="7" fill=(color) {} path d="M4.2 7.2l1.9 1.9 3.7-3.9" fill="none" stroke="#fff" stroke-width="1.5" {} }
                _ => { circle cx="7" cy="7" r="7" fill=(color) {} path d="M4.8 4.8l4.4 4.4m0-4.4l-4.4 4.4" stroke="#fff" stroke-width="1.5" {} }
            }
        }
    }
}

pub fn priority_icon(priority: i64) -> Markup {
    let name = PRIORITIES.get(priority as usize).copied().unwrap_or("none");
    html! {
        svg.icon width="14" height="14" viewBox="0 0 14 14" role="img" aria-label=(name) {
            title { "priority " (name) }
            @match priority {
                0 => { @for x in [2, 7, 12] { circle cx=(x) cy="7" r="1.1" fill="#95a2b3" {} } }
                1 => { rect width="14" height="14" rx="3" fill="#f2994a" {} path d="M7 3.5v4.5m0 2v.5" stroke="#fff" stroke-width="1.8" stroke-linecap="round" {} }
                _ => {
                    @for (bar, (x, h)) in [(1.5, 6), (6.0, 9), (10.5, 12)].into_iter().enumerate() {
                        rect x=(x) y=(13 - h) width="3" height=(h) rx="1" fill="currentColor" opacity=(if (bar as i64) < 5 - priority { "1" } else { ".3" }) {}
                    }
                }
            }
        }
    }
}

pub fn avatar(who: &People, id: Option<i64>) -> Markup {
    match who.get(id) {
        Some(person) => {
            let handle = person.handle();
            let initials: String = handle.chars().filter(|c| c.is_alphanumeric()).take(2).collect();
            html! { span.avatar style={ "--hue:hsl(" (person.id * 67 % 360) " 45% 42%)" } title=(handle) { (initials.to_uppercase()) } }
        }
        None => html! { span.avatar.none title="unassigned" {} },
    }
}

pub fn label_chips(issue: &Issue) -> Markup {
    html! { @for (label, color) in issue.labels.iter().zip(&issue.colors) { span.chip { i style={ "background:" (color) } {} (label) } } }
}

pub fn due_chip(issue: &Issue) -> Markup {
    let late = issue.completed_at.is_none() && issue.due_date < cycles::today();
    html! {
        @if !issue.due_date.is_empty() { span.chip.breached[late] title=(if late { "overdue" } else { "due date" }) { (app_icon("clock")) (day(&issue.due_date)) } }
        @if let Some(due) = issue.sla_due() { (sla_chip(due)) }
    }
}

pub fn line(issue: &Issue, who: &People, can: bool) -> Markup {
    html! {
        div.line data-issue=(issue.identifier()) {
            @if can { input type="checkbox" aria-label={ "select " (issue.identifier()) }; }
            (priority_icon(issue.priority))
            span.id { (issue.identifier()) }
            (status_icon(&issue.status))
            a.title href={ "issues/" (issue.identifier()) } { (issue.title) }
            span.meta {
                (due_chip(issue))
                @if issue.error_ref.is_some() { span.chip title="from a reported error" { (app_icon("errors")) "Error" } }
                (label_chips(issue))
                @if !issue.plan.is_empty() { span.chip { (app_icon("plans")) (issue.plan) @if !issue.plan_milestone.is_empty() { " · " (issue.plan_milestone) } } }
                @if let Some(cycle) = issue.cycle { span.chip { "Cycle " (cycle) } }
                @if let Some(estimate) = issue.estimate_label() { span.chip title="estimate" { (estimate) } }
            }
            (avatar(who, issue.assignee))
            span.when { (when(issue.updated_at)) }
        }
    }
}

fn sla_chip(due: i64) -> Markup {
    let left = due - now();
    let text = if left <= 0 {
        "SLA breached".to_owned()
    } else if left < 172_800 {
        format!("SLA {}h", left / 3600 + 1)
    } else {
        format!("SLA {}d", left / 86_400)
    };
    html! { span.chip.sla.breached[left <= 0] title="time left before the SLA breaches" { (text) } }
}

pub const GROUPS: [&str; 6] = ["status", "priority", "assignee", "plan", "milestone", "none"];
const ORDERS: [&str; 4] = ["priority", "updated", "created", "due"];

fn groups<'a>(issues: &'a [Issue], who: &People, group: &str) -> Vec<(Markup, String, Vec<&'a Issue>)> {
    let pick = |test: &dyn Fn(&Issue) -> bool| issues.iter().filter(|issue| test(issue)).collect::<Vec<_>>();
    match group {
        "priority" => [1, 2, 3, 4, 0]
            .into_iter()
            .map(|p| (priority_icon(p), status_name(PRIORITIES[p as usize]), pick(&|issue| issue.priority == p)))
            .collect(),
        "assignee" | "plan" | "milestone" => {
            let key = |issue: &Issue| match group {
                "plan" => issue.plan.clone(),
                "milestone" => issue.plan_milestone.clone(),
                _ if issue.assignee.is_some() => who.name(issue.assignee),
                _ => String::new(),
            };
            let mut names: Vec<String> = issues.iter().map(key).collect();
            names.sort();
            names.dedup();
            let unset = usize::from(names.first().is_some_and(String::is_empty));
            names.rotate_left(unset);
            names
                .into_iter()
                .map(|name| {
                    let items = pick(&|issue| key(issue) == name);
                    let unset = match group { "plan" => "No project", "milestone" => "No milestone", _ => "No assignee" };
                    let shown = if name.is_empty() { unset.to_owned() } else { name };
                    (html! {}, shown, items)
                })
                .collect()
        }
        "none" => vec![(html! {}, String::new(), issues.iter().collect())],
        _ => STATUSES
            .iter()
            .map(|status| {
                let items = pick(&|issue| issue.status == *status);
                let name = match items.first() {
                    Some(first) if items.iter().all(|issue| issue.state == first.state) => first.status_label(),
                    _ => status_name(status),
                };
                (status_icon(status), name, items)
            })
            .collect(),
    }
}

const LIST: &str = r#"document.addEventListener('change',e=>{const f=e.target.form;if(f?.classList.contains('auto'))f.requestSubmit()});const rows=[...document.querySelectorAll('.line')],bulk=document.getElementById('bulk');let at=-1;
function to(i){if(!rows.length)return;at=Math.max(0,Math.min(rows.length-1,i));rows.forEach((r,j)=>r.classList.toggle('at',j===at));rows[at].scrollIntoView({block:'nearest'})}
async function peek(href){let d=document.getElementById('peek');if(!d){d=document.createElement('dialog');d.id='peek';d.className='peek';d.addEventListener('click',e=>{if(e.target===d)d.close()});document.body.append(d)}const r=await fetch(href);if(!r.ok)return;const m=new DOMParser().parseFromString(await r.text(),'text/html').querySelector('main');if(!m)return;m.querySelectorAll('script').forEach(n=>n.remove());m.querySelectorAll('input,select,textarea,button').forEach(n=>n.disabled=true);d.replaceChildren(...m.childNodes);d.showModal()}
function picked(){const k=rows.filter(r=>r.querySelector('input:checked')).map(r=>r.dataset.issue);if(!bulk)return;bulk.hidden=!k.length;bulk.elements.keys.value=k.join(',');bulk.querySelector('output').textContent=k.length+' selected'}
document.addEventListener('change',e=>{if(e.target.closest('.line'))picked()});
addEventListener('keydown',e=>{if(e.metaKey||e.ctrlKey||e.altKey||e.target.closest('input:not([type=checkbox]),textarea,select')||document.querySelector('dialog[open]'))return;
if(e.key==='j'||e.key==='ArrowDown'){e.preventDefault();to(at+1)}else if(e.key==='k'||e.key==='ArrowUp'){e.preventDefault();to(at-1)}
else if(e.key==='x'&&at>=0){const c=rows[at].querySelector('input');if(c){c.checked=!c.checked;picked()}}
else if(e.key==='Enter'&&at>=0&&e.target.type!=='checkbox'){location=rows[at].querySelector('a.title').href}
else if(e.key===' '&&at>=0){e.preventDefault();peek(rows[at].querySelector('a.title').href)}
else if(e.key==='Escape'){rows.forEach(r=>{const c=r.querySelector('input');if(c)c.checked=false});picked()}
else if(bulk&&{s:1,p:1,a:1,P:1,C:1}[e.key]){if(!rows.some(r=>r.querySelector('input:checked'))&&at>=0){const c=rows[at].querySelector('input');if(c){c.checked=true;picked()}}if(bulk.hidden)return;e.preventDefault();const s=bulk.elements[{s:'status',p:'priority',a:'assignee',P:'plan',C:'cycle'}[e.key]];s.focus();try{s.showPicker()}catch{}}});
if(bulk)bulk.addEventListener('reset',()=>{rows.forEach(r=>{const c=r.querySelector('input');if(c)c.checked=false});setTimeout(picked)});if(bulk)bulk.addEventListener('change',e=>{if(e.target.matches('select')&&e.target.value)bulk.requestSubmit()});"#;

pub struct Lists<'a> {
    pub who: &'a People,
    pub plans: &'a [Plan],
    pub can: bool,
    pub back: String,
}

pub fn issue_list(issues: &[Issue], group: &str, lists: &Lists) -> Markup {
    let who = lists.who;
    html! {
        div.issues {
            @if issues.is_empty() { (empty("tracker", "No issues here", "Press c to write one, or change the filters above.")) }
            @for (icon, name, items) in groups(issues, who, group) {
                @if !items.is_empty() {
                    @if group != "none" { h3.group { (icon) " " (name) " " span.dim { (items.len()) } } }
                    @for issue in items { (line(issue, who, lists.can)) }
                }
            }
        }
        @if lists.can {
            form #bulk .bulk method="post" action="issues/bulk" hidden {
                output {}
                input type="hidden" name="keys";
                input type="hidden" name="back" value=(lists.back);
                select name="status" aria-label="status" { option value="" { "Status" } @for s in STATUSES { option value=(s) { (status_name(s)) } } }
                select name="priority" aria-label="priority" { option value="" { "Priority" } @for p in PRIORITIES { option value=(p) { (status_name(p)) } } }
                select name="assignee" aria-label="assignee" { option value="" { "Assignee" } @for person in &who.0 { option value=(person.email) { (person.handle()) } } }
                select name="plan" aria-label="project" { option value="" { "Project" } option value="none" { "no project" } @for plan in lists.plans { option value=(plan.name) { (plan.name) } } }
                select name="cycle" aria-label="cycle" { option value="" { "Cycle" } option value="current" { "current cycle" } option value="none" { "no cycle" } }
                noscript { button { "Apply" } }
                button type="reset" title="Clear the selection (Esc)" { "Clear" }
            }
        }
        script { (PreEscaped(LIST)) }
    }
}

#[derive(Deserialize, Default)]
pub struct Display {
    #[serde(default)]
    pub tab: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub order: String,
}

impl Display {
    pub fn group(&self) -> &str {
        if GROUPS.contains(&self.group.as_str()) { &self.group } else { "status" }
    }

    fn order(&self) -> &'static str {
        crate::query::order(&self.order).unwrap_or("i.priority = 0, i.priority, i.updated_at DESC")
    }

    pub fn form(&self, action: &str) -> Markup {
        html! {
            details.display {
                summary { "Display" }
                form.auto method="get" action=(action) {
                    @if !self.tab.is_empty() { input type="hidden" name="tab" value=(self.tab); }
                    label { "Grouping " select name="group" { @for g in GROUPS { option value=(g) selected[g == self.group()] { (if g == "plan" { "Project".to_owned() } else { status_name(g) }) } } } }
                    label { "Ordering " select name="order" { @for o in ORDERS { option value=(o) selected[o == self.order] { (status_name(o)) } } } }
                    noscript { button { "Apply" } }
                }
            }
        }
    }
}

const RECENT: &str = "(i.completed_at IS NULL OR i.completed_at > strftime('%s', 'now', '-14 days'))";

async fn fetch(
    tracker: &Tracker,
    ctx: &Ctx,
    condition: String,
    params: Vec<Value>,
    order: &'static str,
) -> Result<(Vec<Issue>, Vec<Plan>), Failure> {
    let (org_id, viewer) = (ctx.org_id, crate::viewer(ctx));
    let visible = store::visible(viewer);
    tracker
        .db
        .call(move |conn| {
            cycles::ensure_org(conn, org_id)?;
            Ok((store::issues(conn, org_id, &format!("({condition}) AND i.archived_at IS NULL AND {visible}"), params, order, 500)?, plans::plans(conn, org_id, viewer)?))
        })
        .await
}

fn tabs(base: &str, current: &str, tabs: &[(&str, &str)]) -> Markup {
    html! {
        div.tabs data-live="issues" {
            @for (key, name) in tabs {
                a href={ (base) "?tab=" (key) } aria-current=[(*key == current).then_some("page")] { (name) }
            }
        }
    }
}

async fn nav(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>) -> Result<Json<serde_json::Value>, Failure> {
    let (org_id, user, viewer) = (ctx.org_id, ctx.user_id, crate::viewer(&ctx));
    let (hidden, seen) = (store::hidden(viewer), store::seen(viewer));
    let health = tracker.agents.health();
    let (unread, teams) = tracker
        .db
        .call(move |conn| {
            cycles::ensure_org(conn, org_id)?;
            let unread: i64 = conn.query_row(
                &format!("SELECT count(*) FROM notifications WHERE org_id = ?1 AND user_id = ?2 AND read_at IS NULL AND snoozed_until <= unixepoch() AND {seen}"),
                (org_id, user),
                |row| row.get(0),
            )?;
            let teams = conn
                .prepare(&format!(
                    "SELECT p.prefix, p.name, p.cycle_weeks > 0, (SELECT count(*) FROM issues x WHERE x.project_id = p.id AND x.status = 'triage')
                     FROM projects p WHERE p.org_id = ?1 AND p.status NOT IN ('completed', 'cancelled') AND p.id NOT IN {hidden} ORDER BY p.name",
                ))?
                .query_map([org_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, bool>(2)?, row.get::<_, i64>(3)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((unread, teams))
        })
        .await?;
    let teams: Vec<_> = teams
        .into_iter()
        .map(|(key, name, cycles, triage)| {
            let mut links = vec![json!([format!("team/{key}"), "Issues", 0])];
            if triage > 0 {
                links.push(json!([format!("team/{key}/triage"), "Triage", triage]));
            }
            if cycles {
                links.push(json!([format!("team/{key}/cycles"), "Cycles", 0]));
            }
            links.push(json!([format!("plans?team={key}"), "Projects", 0]));
            json!({ "key": key, "name": name, "links": links })
        })
        .collect();
    let health = health.await;
    let alerts: Vec<_> = (ctx.apps.contains(&"agents") && health.level != "ok")
        .then(|| json!(["/agents/accounts", health.title, health.level]))
        .into_iter()
        .collect();
    Ok(Json(json!({ "unread": unread, "teams": teams, "alerts": alerts })))
}

async fn my_issues(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Query(display): Query<Display>,
) -> Result<Html<String>, Failure> {
    let me = Value::from(ctx.user_id);
    let (condition, params, order) = match display.tab.as_str() {
        "created" => (format!("i.creator = ? AND {RECENT}"), vec![me], display.order()),
        "subscribed" => (
            format!("EXISTS (SELECT 1 FROM subscriptions s WHERE s.issue_id = i.id AND s.user_id = ?) AND {RECENT}"),
            vec![me],
            display.order(),
        ),
        "activity" => (
            "i.id IN (SELECT issue_id FROM history WHERE actor = ? UNION SELECT issue_id FROM comments WHERE author = ?)".to_owned(),
            vec![me.clone(), me],
            "i.updated_at DESC",
        ),
        _ => (format!("i.assignee = ? AND {RECENT}"), vec![me], display.order()),
    };
    let (issues, plans) = fetch(&tracker, &ctx, condition, params, order).await?;
    let who = tracker.people(ctx.org_id).await?;
    let group = if display.tab == "activity" { "none" } else { display.group() };
    let lists = Lists { who: &who, plans: &plans, can: ctx.role >= Role::Maintainer, back: format!("my-issues?tab={}", display.tab) };
    Ok(org_page(
        &ctx,
        "My issues",
        html! {
            header.head { h1 { "My issues" } @if lists.can { a.button href="issues/new" data-key="c" { "New issue" } } }
            div.toolbar {
                (tabs("my-issues", if display.tab.is_empty() { "assigned" } else { &display.tab }, &[("assigned", "Assigned"), ("created", "Created"), ("subscribed", "Subscribed"), ("activity", "Activity")]))
                (display.form("my-issues"))
            }
            (issue_list(&issues, group, &lists))
        },
    ))
}

#[derive(Deserialize)]
struct Bulk {
    keys: String,
    #[serde(default)]
    back: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    priority: String,
    #[serde(default)]
    assignee: String,
    #[serde(default)]
    plan: String,
    #[serde(default)]
    cycle: String,
}

async fn archive(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>) -> Result<Html<String>, Failure> {
    let (org_id, viewer) = (ctx.org_id, crate::viewer(&ctx));
    let visible = store::visible(viewer);
    let (issues, plans) = tracker
        .db
        .call(move |conn| Ok((store::issues(conn, org_id, &format!("i.archived_at IS NOT NULL AND {visible}"), Vec::new(), "i.archived_at DESC", 500)?, plans::plans(conn, org_id, viewer)?)))
        .await?;
    let who = tracker.people(ctx.org_id).await?;
    let lists = Lists { who: &who, plans: &plans, can: false, back: "archive".to_owned() };
    Ok(org_page(
        &ctx,
        "Archive",
        html! {
            header.head { h1 { "Archive" } }
            @if issues.is_empty() { (empty("archive", "Nothing archived", "Archive an issue from its page and it waits here.")) } @else { (issue_list(&issues, "none", &lists)) }
        },
    ))
}

async fn bulk(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Form(bulk): Form<Bulk>) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let set = |value: &str| Some(value.to_owned()).filter(|value| !value.is_empty());
    for key in bulk.keys.split(',').map(str::trim).filter(|key| !key.is_empty()) {
        let changes = Changes {
            status: set(&bulk.status),
            priority: set(&bulk.priority),
            assignee: set(&bulk.assignee),
            plan: set(&bulk.plan),
            cycle: set(&bulk.cycle),
            ..Changes::default()
        };
        tracker.save(&ctx, Some(key), changes).await?;
    }
    Ok(Redirect::to(&ctx.href(&format!("/{}", bulk.back.trim_start_matches(['/', '\\'])))))
}

async fn team_of(tracker: &Tracker, ctx: &Ctx, key: &str) -> Result<Project, Failure> {
    let (org_id, viewer) = (ctx.org_id, crate::viewer(ctx));
    let key = key.to_owned();
    tracker
        .db
        .call(move |conn| store::projects(conn, org_id, viewer))
        .await?
        .into_iter()
        .find(|team| team.prefix.eq_ignore_ascii_case(&key))
        .ok_or_else(Failure::not_found)
}

fn team_head(ctx: &Ctx, team: &Project, cycles: bool, here: &str) -> Markup {
    let key = &team.prefix;
    let link = |href: String, name: &str, at: &str| html! { a href=(href) aria-current=[(at == here).then_some("page")] { (name) } };
    html! {
        header.head {
            h1 { (team.name) }
            div.links {
                (link(format!("team/{key}"), "Issues", "issues"))
                (link(format!("team/{key}/triage"), "Triage", "triage"))
                @if cycles { (link(format!("team/{key}/cycles"), "Cycles", "cycles")) }
                (link(format!("plans?team={key}"), "Projects", "plans"))
                @if ctx.role >= Role::Maintainer { (link(format!("team/{key}/settings"), "Settings", "settings")) }
                @if ctx.role >= Role::Maintainer { a.button href={ "issues/new?project=" (key) } data-key="c" { "New issue" } }
            }
        }
    }
}

async fn team(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Query(display): Query<Display>,
) -> Result<Html<String>, Failure> {
    let team = team_of(&tracker, &ctx, &key).await?;
    let (filter, query) = match display.tab.as_str() {
        "active" => ("i.status IN ('todo', 'in_progress', 'in_review')", "status:todo,in_progress,in_review"),
        "backlog" => ("i.status = 'backlog'", "status:backlog"),
        _ => ("i.status != 'triage'", "-status:triage"),
    };
    let (issues, plans) = fetch(&tracker, &ctx, format!("i.project_id IN ({SUBTEAMS}) AND {filter}"), vec![team.id.into()], display.order()).await?;
    let who = tracker.people(ctx.org_id).await?;
    let base = format!("team/{}", team.prefix);
    let lists = Lists { who: &who, plans: &plans, can: ctx.role >= Role::Maintainer, back: format!("{base}?tab={}", display.tab) };
    let board = format!("issues?layout=board&q={}", url_encode(&format!("team:{} {query}", team.prefix)));
    Ok(org_page(
        &ctx,
        &team.name,
        html! {
            (team_head(&ctx, &team, team_has_cycles(&tracker, team.id).await?, "issues"))
            div.toolbar {
                (tabs(&base, if display.tab.is_empty() { "all" } else { &display.tab }, &[("all", "All issues"), ("active", "Active"), ("backlog", "Backlog")]))
                a.end href=(board) { "Board" }
                (display.form(&base))
            }
            (issue_list(&issues, display.group(), &lists))
        },
    ))
}

async fn team_has_cycles(tracker: &Tracker, team_id: i64) -> Result<bool, Failure> {
    tracker
        .db
        .call(move |conn| conn.query_row("SELECT cycle_weeks > 0 FROM projects WHERE id = ?1", [team_id], |row| row.get(0)))
        .await
}

async fn triage(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(key): Path<String>) -> Result<Html<String>, Failure> {
    let team = team_of(&tracker, &ctx, &key).await?;
    let (issues, _) = fetch(&tracker, &ctx, "i.project_id = ? AND i.status = 'triage'".to_owned(), vec![team.id.into()], "i.created_at DESC").await?;
    let who = tracker.people(ctx.org_id).await?;
    let can = ctx.role >= Role::Maintainer;
    Ok(org_page(
        &ctx,
        &format!("{} triage", team.name),
        html! {
            (team_head(&ctx, &team, team_has_cycles(&tracker, team.id).await?, "triage"))
            div.issues data-live="issues" {
                @if issues.is_empty() { (empty("inbox", "Triage is empty", "New issues from people outside the team, errors and agents land here. Accept moves one to the backlog.")) }
                @for issue in &issues {
                    div.triage {
                        (line(issue, &who, false))
                        @if can {
                            form.inline method="post" action={ "team/" (team.prefix) "/triage" } {
                                input type="hidden" name="issue" value=(issue.identifier());
                                button name="action" value="accept" { "Accept" }
                                button name="action" value="decline" { "Decline" }
                            }
                        }
                    }
                }
            }
        },
    ))
}

#[derive(Deserialize)]
struct Sorted {
    issue: String,
    action: String,
}

async fn sort_triage(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(sorted): Form<Sorted>,
) -> Result<Redirect, Failure> {
    let status = match sorted.action.as_str() {
        "accept" => "backlog",
        "decline" => "cancelled",
        _ => return Err(Failure::bad_request("accept or decline")),
    };
    tracker
        .save(&ctx, Some(&sorted.issue), Changes { status: Some(status.to_owned()), ..Changes::default() })
        .await?;
    Ok(Redirect::to(&ctx.href(&format!("/team/{key}/triage"))))
}

pub fn meter(percent: i64) -> Markup {
    html! { span.meter title={ (percent) "%" } { i style={ "width:" (percent.clamp(0, 100)) "%" } {} } }
}

fn cycle_percent(cycle: &Cycle) -> i64 {
    if cycle.total == 0 { 0 } else { (cycle.done * 100 + cycle.started * 25) / cycle.total }
}

async fn team_cycles(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(key): Path<String>) -> Result<Html<String>, Failure> {
    let team = team_of(&tracker, &ctx, &key).await?;
    let team_id = team.id;
    let (list, weeks, start) = tracker
        .db
        .call(move |conn| {
            cycles::ensure(conn, team_id, &cycles::today())?;
            let (weeks, start): (i64, String) =
                conn.query_row("SELECT cycle_weeks, cycle_start FROM projects WHERE id = ?1", [team_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok((cycles::cycles(conn, team_id)?, weeks, start))
        })
        .await?;
    let today = cycles::today();
    Ok(org_page(
        &ctx,
        &format!("{} cycles", team.name),
        html! {
            (team_head(&ctx, &team, weeks > 0, "cycles"))
            @if weeks == 0 { (empty("activity", "Cycles are off for this team", "Turn them on below to plan work in fixed one to eight week sprints. Unfinished issues roll into the next cycle.")) }
            @for when in ["current", "upcoming", "past"] {
                @let items: Vec<&Cycle> = {
                    let mut items: Vec<&Cycle> = list.iter().filter(|cycle| cycle.when(&today) == when).collect();
                    if when == "upcoming" { items.sort_by_key(|cycle| cycle.number) }
                    items
                };
                @if !items.is_empty() {
                    h3.group { (status_name(when)) " " span.dim { (items.len()) } }
                    @for cycle in items {
                        a.line.tall href={ "team/" (team.prefix) "/cycles/" (cycle.number) } {
                            span.title { b { (cycle.title()) } small { (day(&cycle.starts_on)) " – " (day(&cycle.ends_on)) " · " (cycle.done) " of " (cycle.total) " done" } }
                            (meter(cycle_percent(cycle)))
                            span.num { (cycle_percent(cycle)) "%" }
                        }
                    }
                }
            }
            @if ctx.role >= Role::Maintainer {
                details.add open[weeks == 0] {
                    summary { "Cycle settings" }
                    form method="post" action={ "team/" (team.prefix) "/cycles" } {
                        label { "Duration " select name="weeks" {
                            @for w in [0, 1, 2, 3, 4, 6, 8] { option value=(w) selected[w == weeks] { @if w == 0 { "Off" } @else { (w) " week" @if w > 1 { "s" } } } }
                        } }
                        label { "First cycle starts " input type="date" name="start" value=(if start.is_empty() { today.clone() } else { start.clone() }) disabled[!start.is_empty()]; }
                        button { "Save" }
                    }
                }
            }
        },
    ))
}

#[derive(Deserialize)]
struct CycleSettings {
    weeks: i64,
    #[serde(default)]
    start: String,
}

async fn configure_cycles(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(settings): Form<CycleSettings>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let team = team_of(&tracker, &ctx, &key).await?;
    let start = if settings.start.is_empty() { cycles::today() } else { settings.start };
    if !store::valid_date(&start) {
        return Err(Failure::bad_request("dates look like 2026-12-31"));
    }
    let team_id = team.id;
    tracker
        .db
        .call(move |conn| {
            cycles::configure(conn, team_id, settings.weeks, &start)?;
            cycles::ensure(conn, team_id, &cycles::today())
        })
        .await?;
    tracker.shell.publish(ctx.org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/team/{}/cycles", team.prefix))))
}

fn burnup(days: &[(String, i64, i64)], today: &str) -> Markup {
    let (w, h) = (100.0, 100.0);
    let top = days.iter().map(|(_, scope, _)| *scope).max().unwrap_or(0).max(1);
    let shown: Vec<_> = days.iter().filter(|(day, ..)| day.as_str() <= today).collect();
    let x = |n: usize| (n as f64 + 0.5) * w / days.len().max(1) as f64;
    let points = |pick: fn(&(String, i64, i64)) -> i64| {
        shown
            .iter()
            .enumerate()
            .map(|(n, day)| format!("{:.2},{:.2}", x(n), h - pick(day) as f64 * h / top as f64))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let done = points(|day| day.2);
    let area = if shown.is_empty() { String::new() } else { format!("{:.2},{h} {done} {:.2},{h}", x(0), x(shown.len() - 1)) };
    html! {
        figure.burnup {
            figcaption { span { i.scope {} "Scope" } span { i {} "Completed" } }
            div.plot {
                span.top { (top) }
                svg viewBox="0 0 100 100" preserveAspectRatio="none" role="img" aria-label="issues in the cycle and issues completed, per day" {
                    polygon points=(area) fill="var(--accent)" opacity=".16" {}
                    polyline.scope points=(points(|day| day.1)) {}
                    polyline points=(done) {}
                }
                div.days {
                    @for (date, scope, done) in days {
                        @if date.as_str() <= today { span.today[date == today] data-tip={ (day(date)) ": " (done) " of " (scope) " completed" } {} } @else { span {} }
                    }
                }
            }
            @if let (Some(first), Some(last)) = (days.first(), days.last()) { div.axis { span { (day(&first.0)) } span { (day(&last.0)) } } }
        }
    }
}

async fn cycle(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path((key, number)): Path<(String, String)>,
    Query(display): Query<Display>,
) -> Result<Html<String>, Failure> {
    let team = team_of(&tracker, &ctx, &key).await?;
    let team_id = team.id;
    let today = cycles::today();
    let on = today.clone();
    let found = tracker
        .db
        .call(move |conn| {
            let Some(cycle) = cycles::cycles(conn, team_id)?.into_iter().find(|cycle| match number.as_str() {
                "current" => cycle.when(&on) == "current",
                n => n.parse() == Ok(cycle.number),
            }) else {
                return Ok(None);
            };
            let days = cycles::burnup(conn, &cycle)?;
            Ok(Some((cycle, days)))
        })
        .await?;
    let (cycle, days) = found.ok_or_else(Failure::not_found)?;
    let (issues, plans) = fetch(&tracker, &ctx, "i.cycle_id = ?".to_owned(), vec![cycle.id.into()], display.order()).await?;
    let who = tracker.people(ctx.org_id).await?;
    let base = format!("team/{}/cycles/{}", team.prefix, cycle.number);
    let lists = Lists { who: &who, plans: &plans, can: ctx.role >= Role::Maintainer, back: base.clone() };
    Ok(org_page(
        &ctx,
        &format!("{} {}", team.name, cycle.title()),
        html! {
            (team_head(&ctx, &team, true, "cycles"))
            header.head {
                h2 { (cycle.title()) " " span.dim { (day(&cycle.starts_on)) " – " (day(&cycle.ends_on)) " · " (cycle.when(&today)) } }
                (display.form(&base))
            }
            div.stats {
                div { span.dim { "Scope" } strong { (cycle.total) } }
                div { span.dim { "Started" } strong { (cycle.started) } }
                div { span.dim { "Completed" } strong { (cycle.done) } }
                div { span.dim { "Success" } strong { (cycle_percent(&cycle)) "%" } }
            }
            (burnup(&days, &today))
            (issue_list(&issues, display.group(), &lists))
        },
    ))
}

#[derive(Deserialize, Default)]
struct PlanFilter {
    #[serde(default)]
    team: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    tab: String,
}

pub fn health(health: &str) -> Markup {
    let (name, class) = match health {
        "on_track" => ("On track", "good"),
        "at_risk" => ("At risk", "warn"),
        "off_track" => ("Off track", "bad"),
        _ => ("No updates", "none"),
    };
    html! { span class={ "health " (class) } { i {} (name) } }
}

async fn plan_list(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Query(filter): Query<PlanFilter>,
) -> Result<Html<String>, Failure> {
    let (org_id, viewer) = (ctx.org_id, crate::viewer(&ctx));
    let all = tracker.db.call(move |conn| plans::plans(conn, org_id, viewer)).await?;
    let who = tracker.people(ctx.org_id).await?;
    let templates = filter.tab == "templates";
    let shown: Vec<&Plan> = all
        .iter()
        .filter(|plan| plan.template == templates)
        .filter(|plan| filter.team.is_empty() || plan.team.eq_ignore_ascii_case(&filter.team))
        .filter(|plan| filter.label.is_empty() || plan.labels().any(|label| label.eq_ignore_ascii_case(&filter.label)))
        .collect();
    Ok(org_page(
        &ctx,
        "Projects",
        html! {
            header.head {
                h1 { "Projects" @if !filter.team.is_empty() { " " span.dim { (filter.team) } } @if !filter.label.is_empty() { " " span.chip { (filter.label) } } }
                @if ctx.role >= Role::Maintainer { a.button href={ "plans/new?team=" (url_encode(&filter.team)) } data-key="c" { "New project" } }
            }
            (tabs("plans", if matches!(filter.tab.as_str(), "timeline" | "templates") { &filter.tab } else { "list" }, &[("list", "List"), ("timeline", "Timeline"), ("templates", "Templates")]))
            @if filter.tab == "timeline" {
                (crate::timeline::timeline(&shown, &cycles::today()))
            } @else {
                div.table data-live="issues" {
                    @if !shown.is_empty() { div.thead { span { "Name" } span { "Health" } span { "Lead" } span { "Target" } span { "Status" } span { "Progress" } } }
                    @if shown.is_empty() && templates { (empty("templates", "No templates yet", "Tick Template on a project to reuse its description and milestones.")) }
                    @else if shown.is_empty() { (empty("plans", "No projects yet", "A project groups issues across teams toward a goal with a target date.")) }
                    (plan_rows(&shown, &who))
                }
            }
        },
    ))
}

pub fn plan_rows(plans: &[&Plan], who: &People) -> Markup {
    html! {
        @for plan in plans {
            a.trow href={ "plans/" (plan.id) } {
                span { strong { (plan.name) } @for label in plan.labels() { " " span.chip { (label) } } @if !plan.summary.is_empty() { small { (plan.summary) } } }
                (health(&plan.health))
                span { (avatar(who, plan.lead)) }
                span.dim { (if plan.target_date.is_empty() { "—".to_owned() } else { day(&plan.target_date) }) }
                span { (status_name(&plan.status)) }
                span { (meter(plan.progress())) " " (plan.progress()) "%" }
            }
        }
    }
}

fn plan_fields(plan: Option<&Plan>, who: &People, teams: &[Project], team: &str) -> Markup {
    let text = |get: fn(&Plan) -> &str| plan.map(get).unwrap_or("");
    let form = plan.map(|_| "plan");
    html! {
        label { "Status " select name="status" form=[form] { @for s in plans::STATUSES { option value=(s) selected[plan.map_or(s == "planned", |p| p.status == s)] { (status_name(s)) } } } }
        label { "Priority " select name="priority" form=[form] { @for (n, p) in PRIORITIES.iter().enumerate() { option value=(p) selected[plan.is_some_and(|plan| plan.priority == n as i64)] { (status_name(p)) } } } }
        label { "Lead " select name="lead" form=[form] {
            option value="" { "Nobody" }
            @for person in who.0.iter().filter(|person| !person.agent) { option value=(person.email) selected[plan.is_some_and(|p| p.lead == Some(person.id))] { (person.handle()) } }
        } }
        label { "Team " select name="team" form=[form] {
            option value="" { "No team" }
            @for t in teams { option value=(t.prefix) selected[plan.map_or(t.prefix.eq_ignore_ascii_case(team), |p| p.team == t.prefix)] { (t.name) } }
        } }
        label { "Start date " input type="date" name="start_date" form=[form] value=(text(|p| &p.start_date)); }
        label { "Target date " input type="date" name="target_date" form=[form] value=(text(|p| &p.target_date)); }
        label { "Labels " input name="labels" form=[form] value=(text(|p| &p.labels)) placeholder="comma separated"; }
        label { input type="checkbox" name="template" value="1" form=[form] checked[plan.is_some_and(|p| p.template)]; " Template" }
    }
}

async fn new_plan(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Query(filter): Query<PlanFilter>,
) -> Result<Html<String>, Failure> {
    ctx.require(Role::Maintainer)?;
    let (org_id, viewer) = (ctx.org_id, crate::viewer(&ctx));
    let teams = tracker.db.call(move |conn| store::projects(conn, org_id, viewer)).await?;
    let who = tracker.people(ctx.org_id).await?;
    Ok(org_page(
        &ctx,
        "New project",
        html! {
            header.head { (path("plans", "plans", "Projects", "New project")) }
            form.plan.narrow method="post" action="plans" {
                input.big name="name" required autofocus placeholder="Project name" aria-label="name";
                input.quiet name="summary" placeholder="Add a short summary…" aria-label="summary";
                textarea name="description" rows="8" placeholder="Write a description, a project brief, or collect ideas… (Markdown)" aria-label="description" {}
                div.props { (plan_fields(None, &who, &teams, &filter.team)) }
                button.primary { "Create project" }
            }
        },
    ))
}

async fn save_plan(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    id: Option<Path<i64>>,
    Form(fields): Form<PlanFields>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let who = tracker.people(ctx.org_id).await?;
    let lead = who.find(&fields.lead).map(|person| person.id);
    let (org_id, id, user) = (ctx.org_id, id.map(|Path(id)| id), ctx.user_id);
    let saved = tracker
        .db
        .call(move |conn| store::atomic(conn, |tx| plans::save_by(tx, org_id, id, &fields, lead, user)))
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/plans/{saved}"))))
}

#[derive(Deserialize)]
struct On {
    #[serde(default)]
    on: String,
}

async fn subscribe_plan(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(id): Path<i64>, Form(form): Form<On>) -> Result<Redirect, Failure> {
    let (org_id, viewer, user, on) = (ctx.org_id, crate::viewer(&ctx), ctx.user_id, form.on == "1");
    tracker
        .db
        .call(move |conn| match plans::plan(conn, org_id, id, viewer)? {
            Some(_) => plans::subscribe(conn, id, user, on).map(|()| true),
            None => Ok(false),
        })
        .await?
        .then_some(())
        .ok_or_else(Failure::not_found)?;
    Ok(Redirect::to(&ctx.href(&format!("/plans/{id}"))))
}

async fn copy_plan(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(id): Path<i64>) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let org_id = ctx.org_id;
    let copy = tracker
        .db
        .call(move |conn| store::atomic(conn, |tx| Ok(plans::copy(tx, org_id, id)?)))
        .await?
        .map_err(|message| Failure::bad_request(&message))?
        .ok_or_else(Failure::not_found)?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/plans/{copy}"))))
}

async fn plan(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
    Query(display): Query<Display>,
) -> Result<Html<String>, Failure> {
    let (org_id, viewer) = (ctx.org_id, crate::viewer(&ctx));
    let user = ctx.user_id;
    let (plan, updates, teams, milestones, (dependencies, subscribed)) = tracker
        .db
        .call(move |conn| {
            Ok((
                plans::plan(conn, org_id, id, viewer)?,
                plans::updates(conn, id)?,
                store::projects(conn, org_id, viewer)?,
                plans::milestones(conn, id, viewer)?,
                (plans::dependencies(conn, id)?, plans::subscribed(conn, id, user)?),
            ))
        })
        .await?;
    let plan = plan.ok_or_else(Failure::not_found)?;
    let (issues, all) = fetch(&tracker, &ctx, "i.plan_id = ?".to_owned(), vec![id.into()], display.order()).await?;
    let who = tracker.people(ctx.org_id).await?;
    let can = ctx.role >= Role::Maintainer;
    let base = format!("plans/{id}");
    let lists = Lists { who: &who, plans: &all, can, back: base.clone() };
    Ok(org_page(
        &ctx,
        &plan.name,
        html! {
            header.head {
                (path("plans", "plans", "Projects", &plan.name))
                div.actions {
                    form.inline method="post" action={ (base) "/subscribe" } {
                        @if subscribed { button.ghost name="on" value="0" title="Stop following this project" { (app_icon("bell")) span.opt { "Subscribed" } } } @else { button.ghost name="on" value="1" title="Follow this project" { (app_icon("bell")) span.opt { "Subscribe" } } }
                    }
                    details.display {
                        summary aria-label="more" title="More" { (app_icon("more")) }
                        div.pop {
                            button type="button" data-copy="link" { "Copy link" }
                            @if can { form method="post" action={ (base) "/copy" } { button { @if plan.template { "Create project from template" } @else { "Duplicate project" } } } }
                        }
                    }
                    @if can { a.button.primary href={ "issues/new?plan=" (url_encode(&plan.name)) "&project=" (plan.team) } data-key="c" { "New issue" } }
                }
            }
            div.split.doc data-live="issues" {
                div {
                    form #plan .plan.auto method="post" action=(base) {
                        fieldset disabled[!can] {
                            input.big name="name" required value=(plan.name) aria-label="name";
                            input.quiet name="summary" value=(plan.summary) placeholder="Add a short summary…" aria-label="summary";
                            @if !plan.description.is_empty() { div.md { (markdown(&plan.description)) } }
                            @if can {
                                details.edit {
                                    summary data-key="e" { @if plan.description.is_empty() { "Add a description" } @else { "Edit description" } }
                                    textarea name="description" rows="8" aria-label="description" { (plan.description) }
                                }
                            }
                            noscript { button { "Save" } }
                        }
                    }
                }
                aside {
                    h3 { "Progress" }
                    (progress(plan.done, plan.total, plan.progress()))
                    p { (health(&plan.health)) }
                    h3 { "Properties" }
                    fieldset disabled[!can] { div.props { (plan_fields(Some(&plan), &who, &teams, "")) } }
                    h3 { "Milestones" }
                    @for m in &milestones {
                        div.milestone {
                            span { strong { (m.name) } @if !m.target_date.is_empty() { " " span.dim { (day(&m.target_date)) } } }
                            span.dim { (m.done) "/" (m.total) }
                            (meter(if m.total == 0 { 0 } else { m.done * 100 / m.total }))
                            @if can {
                                form.inline method="post" action={ (base) "/milestones" } {
                                    input type="hidden" name="delete" value=(m.id);
                                    button.link aria-label={ "delete " (m.name) } { "×" }
                                }
                            }
                        }
                    }
                    @if can {
                        details.add {
                            summary { "Add milestone" }
                            form method="post" action={ (base) "/milestones" } {
                                input name="name" required placeholder="Milestone name" aria-label="milestone name";
                                input type="date" name="target_date" aria-label="target date";
                                button { "Add" }
                            }
                        }
                    }
                    h3 { "Dependencies" }
                    @for d in &dependencies {
                        div.milestone {
                            span { span.dim { @if d.blocks { "Blocks " } @else { "Blocked by " } } a href={ "plans/" (d.id) } { (d.name) } @if !d.blocks && d.open { " " span.chip { "open" } } }
                            @if can {
                                form.inline method="post" action={ (base) "/dependencies" } {
                                    input type="hidden" name="other" value=(d.id);
                                    input type="hidden" name="blocks" value=(d.blocks);
                                    button.link name="on" value="false" aria-label={ "remove " (d.name) } { "×" }
                                }
                            }
                        }
                    }
                    @if can {
                        details.add {
                            summary { "Add dependency" }
                            form method="post" action={ (base) "/dependencies" } {
                                select name="blocks" aria-label="kind" { option value="false" { "Blocked by" } option value="true" { "Blocks" } }
                                select name="other" aria-label="project" { @for p in all.iter().filter(|p| p.id != id) { option value=(p.id) { (p.name) } } }
                                button name="on" value="true" { "Add" }
                            }
                        }
                    }
                }
                div {
                    h2 { "Updates" }
                    @if can {
                        details.add {
                            summary { "Write an update" }
                            form method="post" action={ (base) "/updates" } {
                                label { "Health " select name="health" { @for h in plans::HEALTH { option value=(h) selected[h == plan.health] { (status_name(h)) } } } }
                                textarea name="body" rows="4" required placeholder="What changed, what is next, what is in the way" aria-label="update" {}
                                div.actions { button.primary { "Post update" } }
                            }
                        }
                    }
                    @for update in updates.iter().take(1) { (said_update(update, &who)) }
                    @if updates.len() > 1 {
                        details { summary.dim { (updates.len() - 1) " earlier" } @for update in &updates[1..] { (said_update(update, &who)) } }
                    }
                    div.head { h2 { "Issues " span.dim { (plan.done) " of " (plan.total) " done" } } (display.form(&base)) }
                    (issue_list(&issues, display.group(), &lists))
                }
            }
        },
    ))
}

pub fn progress(done: i64, total: i64, percent: i64) -> Markup {
    html! { div.progress title={ (done) " of " (total) " done" } { span { strong { (percent) "%" } span.dim { (done) " of " (total) " done" } } div.bar { i style={ "width:" (percent.clamp(0, 100)) "%" } {} } } }
}

fn said_update(update: &plans::Update, who: &People) -> Markup {
    html! {
        article.said {
            header { (avatar(who, update.author)) strong { (who.name(update.author)) } span.dim { (when(update.created_at)) } span.end { (health(&update.health)) } }
            div.md { (markdown(&update.body)) }
        }
    }
}

#[derive(Deserialize)]
struct PlanUpdate {
    health: String,
    body: String,
}

async fn post_update(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
    Form(update): Form<PlanUpdate>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let (org_id, user) = (ctx.org_id, ctx.user_id);
    tracker
        .db
        .call(move |conn| store::atomic(conn, |tx| plans::post_update(tx, org_id, id, user, &update.health, &update.body)))
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/plans/{id}"))))
}

#[derive(Deserialize)]
struct MilestoneForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    target_date: String,
    delete: Option<i64>,
}

async fn change_milestone(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
    Form(form): Form<MilestoneForm>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let org_id = ctx.org_id;
    tracker
        .db
        .call(move |conn| store::atomic(conn, |tx| plans::change_milestone(tx, org_id, id, &form.name, &form.target_date, form.delete)))
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/plans/{id}"))))
}

#[derive(Deserialize)]
struct DependForm {
    other: i64,
    blocks: bool,
    on: bool,
}

async fn depend(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
    Form(form): Form<DependForm>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let org_id = ctx.org_id;
    tracker
        .db
        .call(move |conn| store::atomic(conn, |tx| plans::depend(tx, org_id, id, form.other, form.blocks, form.on)))
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/plans/{id}"))))
}

async fn team_settings(State(tracker): State<Tracker>, Extension(ctx): Extension<Ctx>, Path(key): Path<String>) -> Result<Html<String>, Failure> {
    ctx.require(Role::Maintainer)?;
    let team = team_of(&tracker, &ctx, &key).await?;
    let team_id = team.id;
    let who = tracker.people(ctx.org_id).await?;
    let (org_id, viewer) = (ctx.org_id, ctx.user_id);
    let (states, (estimates, sla), (cycles, close, archive, intake, rules), (private, members), (teams, parent)) = tracker
        .db
        .call(move |conn| {
            Ok((
                store::team_states(conn, team_id)?,
                store::team_settings(conn, team_id)?,
                team_flags(conn, team_id)?,
                store::access(conn, team_id)?,
                (
                    store::projects(conn, org_id, viewer)?,
                    conn.query_row("SELECT parent_id FROM projects WHERE id = ?1", [team_id], |row| row.get::<_, Option<i64>>(0))?,
                ),
            ))
        })
        .await?;
    let months = |name: &str, current: i64| {
        html! { select name=(name) { @for m in [0, 1, 3, 6, 12] { option value=(m) selected[m == current] { @if m == 0 { "Never" } @else { (m) " months" } } } } }
    };
    Ok(org_page(
        &ctx,
        &format!("{} settings", team.name),
        html! {
            (team_head(&ctx, &team, cycles, "settings"))
            form.settings.narrow method="post" action={ "team/" (team.prefix) "/settings" } {
                h2 { "Parent team" }
                label { "Sub-team of " select name="parent" {
                    option value="" { "None" }
                    @for other in teams.iter().filter(|other| other.id != team_id) {
                        option value=(other.id) selected[parent == Some(other.id)] { (other.name) " (" (other.prefix) ")" }
                    }
                } }
                p.dim { "A parent team's issue list and team: filter include its sub-teams' issues." }
                h2 { "Workflow" }
                p.dim { "Rename the statuses to match how this team works. The status type behind each name stays the same, so filters, cycles and progress keep working." }
                div.props.states {
                    @for (status, name) in &states {
                        label title=(status_name(status)) { (status_icon(status)) input name={ "state_" (status) } value=(name) placeholder=(status_name(status)) aria-label=(status_name(status)) maxlength="40"; }
                    }
                }
                h2 { "Estimates" }
                label { "Scale " select name="estimates" {
                    option value="" selected[estimates.is_empty()] { "Free points" }
                    @for (name, points) in store::SCALES {
                        option value=(name) selected[estimates == name] { (name) " (" (points.iter().map(|(_, label)| *label).collect::<Vec<_>>().join(", ")) ")" }
                    }
                } }
                h2 { "SLAs" }
                label { input type="checkbox" name="sla" value="1" checked[sla]; " Urgent issues must be done in " (store::sla_hours(1).unwrap_or(0)) " hours and high ones in " (store::sla_hours(2).unwrap_or(0) / 24) " days" }
                h2 { "Triage rules" }
                p.dim { "One rule per line: a filter, then what to set on new Triage issues that match it. The first matching rule applies. Actions are assignee:, priority:, label: (adds) and team: (moves)." }
                textarea name="triage_rules" rows="4" placeholder="label:bug priority:urgent => assignee:alice team:OPS" { (rules) }
                h2 { "Automations" }
                label { "Auto-close triage, backlog and todo issues not updated for " (months("auto_close", close)) }
                label { "Auto-archive done and cancelled issues closed for " (months("auto_archive", archive)) }
                h2 { "Privacy" }
                label { input type="checkbox" name="private" value="1" checked[private]; " Private team: only members and workspace owners see its issues" }
                div.props {
                    @for person in &who.0 {
                        label { input type="checkbox" name="member" value=(person.id) checked[members.contains(&person.id)]; " @" (person.handle()) }
                    }
                }
                h2 { "Import" }
                p { a href={ "import?team=" (team.prefix) } { "Import issues from Jira, Asana, Shortcut or a CSV" } }
                h2 { "Intake form" }
                label { input type="checkbox" name="intake" value="1" checked[!intake.is_empty()]; " Public form anyone with the link can use to file a request into Triage" }
                @if !intake.is_empty() {
                    p { a href=(tracker.shell.url(&format!("/forms/{intake}"))) { (tracker.shell.url(&format!("/forms/{intake}"))) } }
                    label { input type="checkbox" name="rotate" value="1"; " New link (the old one stops working)" }
                }
                p { button.primary { "Save" } }
            }
        },
    ))
}

async fn save_team_settings(
    State(tracker): State<Tracker>,
    Extension(ctx): Extension<Ctx>,
    Path(key): Path<String>,
    Form(form): Form<Vec<(String, String)>>,
) -> Result<Redirect, Failure> {
    ctx.require(Role::Maintainer)?;
    let team = team_of(&tracker, &ctx, &key).await?;
    let field = |name: &str| form.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone()).unwrap_or_default();
    let (estimates, sla) = (field("estimates"), field("sla") == "1");
    let months = |name: &str| field(name).parse::<i64>().unwrap_or(0).clamp(0, 12);
    let (close, archive) = (months("auto_close"), months("auto_archive"));
    let private = field("private") == "1";
    let parent = field("parent").parse::<i64>().ok();
    let (intake, rotate, token) = (field("intake") == "1", field("rotate") == "1", shell::secret());
    let mut members: Vec<i64> = form.iter().filter(|(key, _)| key == "member").filter_map(|(_, value)| value.parse().ok()).collect();
    if private {
        members.push(ctx.user_id);
    }
    let names: Vec<(String, String)> = form
        .iter()
        .filter_map(|(key, value)| Some((key.strip_prefix("state_")?.to_owned(), value.clone())))
        .collect();
    let (rules, who) = (field("triage_rules"), tracker.people(ctx.org_id).await?);
    let moves: Vec<String> = triage::parse(&rules, &who).map_err(|message| Failure::bad_request(&message))?.into_iter().filter_map(|(_, then)| then.project).collect();
    let (team_id, org_id) = (team.id, ctx.org_id);
    tracker
        .db
        .call(move |conn| {
            store::atomic(conn, |tx| {
                set_parent(tx, team_id, parent)?;
                set_rules(tx, org_id, team_id, &rules, &moves)?;
                tx.execute("UPDATE projects SET auto_close_months = ?2, auto_archive_months = ?3 WHERE id = ?1", (team_id, close, archive))?;
                store::set_access(tx, team_id, private, &members)?;
                tx.execute(
                    "UPDATE projects SET intake_token = CASE WHEN ?2 = 0 THEN '' WHEN intake_token = '' OR ?3 THEN ?4 ELSE intake_token END WHERE id = ?1",
                    (team_id, intake, rotate, &token),
                )?;
                store::save_team_settings(tx, team_id, &estimates, sla, &names)
            })
        })
        .await?
        .map_err(|message| Failure::bad_request(&message))?;
    tracker.shell.publish(ctx.org_id, "issues");
    Ok(Redirect::to(&ctx.href(&format!("/team/{}/settings", team.prefix))))
}

fn team_flags(conn: &rusqlite::Connection, team_id: i64) -> rusqlite::Result<(bool, i64, i64, String, String)> {
    conn.query_row("SELECT cycle_weeks > 0, auto_close_months, auto_archive_months, intake_token, triage_rules FROM projects WHERE id = ?1", [team_id], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
    })
}

fn set_rules(tx: &rusqlite::Connection, org_id: i64, team_id: i64, rules: &str, moves: &[String]) -> Result<(), store::Problem> {
    for prefix in moves {
        if !tx.query_row("SELECT EXISTS (SELECT 1 FROM projects WHERE org_id = ?1 AND prefix = ?2 COLLATE NOCASE)", (org_id, prefix), |row| row.get::<_, bool>(0))? {
            return Err(store::Problem::Invalid(format!("no team {prefix}")));
        }
    }
    tx.execute("UPDATE projects SET triage_rules = ?2 WHERE id = ?1", (team_id, rules.trim()))?;
    Ok(())
}

fn set_parent(tx: &rusqlite::Connection, team_id: i64, parent: Option<i64>) -> Result<(), store::Problem> {
    let looped: bool = tx
        .query_row(
            &format!("SELECT ifnull(?1 IN ({}), 0) OR NOT EXISTS (SELECT 1 FROM projects WHERE id = ?1 AND org_id = (SELECT org_id FROM projects WHERE id = ?2))", SUBTEAMS.replace('?', "?2")),
            (parent, team_id),
            |row| row.get(0),
        )?;
    if parent.is_some() && looped {
        return Err(store::Problem::Invalid("a team can't sit under itself or one of its sub-teams".to_owned()));
    }
    tx.execute("UPDATE projects SET parent_id = ?2 WHERE id = ?1", (team_id, parent))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_bars_fill_by_level() {
        let filled = |p| priority_icon(p).into_string().matches(r#"opacity="1""#).count();
        assert_eq!([filled(2), filled(3), filled(4)], [3, 2, 1]);
    }

    #[test]
    fn sub_teams_reject_loops_and_other_orgs() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("schema.sql")).unwrap();
        crate::migrate_conn(&conn).unwrap();
        conn.execute_batch("INSERT INTO projects (id, org_id, prefix, name, created_at) VALUES (1, 1, 'ENG', 'Eng', 0), (2, 1, 'WEB', 'Web', 0), (3, 1, 'CSS', 'Css', 0), (4, 2, 'OPS', 'Ops', 0)")
            .unwrap();
        assert!(set_parent(&conn, 2, Some(1)).is_ok());
        assert!(set_parent(&conn, 3, Some(2)).is_ok());
        assert!(set_parent(&conn, 1, Some(3)).is_err());
        assert!(set_parent(&conn, 1, Some(1)).is_err());
        assert!(set_parent(&conn, 1, Some(4)).is_err());
        let under: Vec<i64> = conn.prepare(SUBTEAMS).unwrap().query_map([1], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(under, [1, 2, 3]);
        assert!(set_parent(&conn, 3, None).is_ok());
    }
}
