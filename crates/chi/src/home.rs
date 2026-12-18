use std::{cmp::Reverse, collections::HashMap};

use axum::{
    Extension, Router,
    extract::{Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use maud::{Markup, PreEscaped, html};
use serde::Deserialize;
use shell::{Ctx, Failure, Item, app_icon, day, empty, find, now, org_page, url_encode, utc, when};

use crate::Apps;

const LIMIT: i64 = 50;
const TILES: [(&str, &str, bool, &str); 4] = [
    ("Assigned to me", "in:issues assignee:me is:open", false, "tracker"),
    ("Open errors", "in:errors is:open -is:dev", true, "errors"),
    ("Failed builds this week", "in:builds is:failed since:7d", true, "cicd"),
    ("Failed agent jobs this week", "in:agents is:failed since:7d", true, "agents"),
];
const CHIPS: [&str; 10] = [
    "is:open",
    "assignee:me",
    "since:24h",
    "since:7d",
    "in:issues",
    "in:docs",
    "in:errors",
    "in:builds",
    "in:agents",
    "in:inbox",
];
const FEEDS: [(&str, &str); 4] = [("work", "Tracker"), ("errors", "Errors"), ("builds", "CI/CD"), ("agents", "Agents")];
const PEEK: &str = "const o=this.parentNode.classList.toggle('open');this.setAttribute('aria-expanded',o)";
const AWAY: &str = "const d=document.getElementById('catchup'),b=d.querySelector('.brief[data-src]');d.showModal();if(b){const s=b.dataset.src;delete b.dataset.src;fetch(s).then(r=>r.status==200?r.text():'').then(h=>{if(h)b.innerHTML=h;else b.remove()},()=>b.remove())}";
const CHEVRON: &str = r#"<svg viewBox="0 0 16 16" aria-hidden="true"><path d="m4 6 4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>"#;
const RECENT: &str = "const K='chi-searches '+document.baseURI,q=(new URLSearchParams(location.search).get('q')||'').trim(),r=JSON.parse(localStorage.getItem(K)||'[]').filter(x=>x!==q);
if(q)localStorage.setItem(K,JSON.stringify([q,...r].slice(0,8)));
else if(r.length){const box=document.getElementById('recent'),h=document.createElement('h2');h.textContent='Recent searches';box.append(h);for(const x of r){const a=document.createElement('a');a.className='line';a.href='search?q='+encodeURIComponent(x);const t=document.createElement('span');t.className='title';t.textContent=x;a.append(t);box.append(a)}}";

pub fn routes() -> Router<Apps> {
    Router::new()
        .route("/", get(home))
        .route("/activity", get(activity))
        .route("/search", get(search))
}

fn scopes() -> impl Iterator<Item = (&'static str, &'static str)> {
    tracker::SCOPES.into_iter().chain([
        ("errors", bugs::SEARCH_HELP),
        ("builds", builds::SEARCH_HELP),
        ("agents", agents::SEARCH_HELP),
    ])
}

#[derive(Default)]
struct Outcome {
    found: Vec<(&'static str, Vec<Item>)>,
    skipped: Vec<(&'static str, String)>,
}

impl Outcome {
    fn total(&self) -> usize {
        self.found.iter().map(|(_, items)| items.len()).sum()
    }

    fn shown(&self, tab: &str, limit: i64) -> Vec<&Item> {
        let mut shown: Vec<&Item> = self
            .found
            .iter()
            .filter(|(scope, _)| tab.is_empty() || *scope == tab)
            .flat_map(|(_, items)| items)
            .collect();
        shown.sort_by_key(|item| Reverse(item.at));
        shown.truncate(limit as usize);
        shown
    }
}

fn picked(query: &str) -> Result<(Vec<&'static str>, Vec<&'static str>), Failure> {
    let (mut wanted, mut unwanted) = (Vec::new(), Vec::new());
    for term in find::tokens(query).iter().filter_map(|token| find::term(token)) {
        let values = if term.key == "in" { term.lower() } else { Vec::new() };
        for value in values {
            let scope = scopes().map(|(name, _)| name).find(|name| *name == value).ok_or_else(|| {
                let names: Vec<&str> = scopes().map(|(name, _)| name).collect();
                Failure::bad_request(&format!("no scope {value}, pick from {}", names.join(", ")))
            })?;
            if term.negated { &mut unwanted } else { &mut wanted }.push(scope);
        }
    }
    Ok((wanted, unwanted))
}

impl Apps {
    async fn find(&self, ctx: &Ctx, scope: &str, query: &str, limit: i64) -> Result<Vec<Item>, Failure> {
        match scope {
            "errors" => self.bugs.find(ctx.org_id, query, limit).await,
            "builds" => self.builds.find(ctx.org_id, query, limit).await,
            "agents" => self.agents.find(ctx.org_id, query, limit).await,
            scope => self.tracker.find(ctx, scope, query, limit).await,
        }
    }

    async fn search(&self, ctx: &Ctx, query: &str, limit: i64) -> Result<Outcome, Failure> {
        let (wanted, unwanted) = picked(query)?;
        let mut outcome = Outcome::default();
        for (scope, _) in scopes() {
            if unwanted.contains(&scope) || !(wanted.is_empty() || wanted.contains(&scope)) {
                continue;
            }
            match self.find(ctx, scope, query, limit).await {
                Ok(items) => outcome.found.push((scope, items)),
                Err(Failure(StatusCode::BAD_REQUEST, message)) => outcome.skipped.push((scope, message)),
                Err(failure) => return Err(failure),
            }
        }
        Ok(outcome)
    }

    async fn activity(&self, org_id: i64, viewer: i64, only: &str, before: i64, limit: i64) -> Result<Vec<Item>, Failure> {
        let mut items = Vec::new();
        let wants = |feed: &str| only.is_empty() || only == feed;
        if wants("work") {
            items.extend(self.tracker.activity(org_id, viewer, before, limit).await?);
        }
        if wants("errors") {
            items.extend(self.bugs.activity(org_id, before, limit).await?);
        }
        if wants("builds") {
            items.extend(self.builds.activity(org_id, before, limit).await?);
        }
        if wants("agents") {
            items.extend(self.agents.activity(org_id, before, limit).await?);
        }
        items.sort_by_key(|item| Reverse(item.at));
        items.truncate(limit as usize);
        Ok(items)
    }
}

fn search_href(query: &str, tab: &str) -> String {
    match tab {
        "" => format!("search?q={}", url_encode(query)),
        tab => format!("search?q={}&tab={tab}", url_encode(query)),
    }
}

fn icon(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "error" => ("errors", "errors"),
        "build" => ("cicd", "cicd"),
        "agent" => ("agents", "agents"),
        "doc" => ("tracker", "docs"),
        "project" => ("tracker", "plans"),
        "notification" => ("tracker", "inbox"),
        _ => ("tracker", "tracker"),
    }
}

fn row(item: &Item) -> Markup {
    line(item, false)
}

fn line(item: &Item, unread: bool) -> Markup {
    let (app, shape) = icon(item.kind);
    html! {
        a.line.tall.unread[unread] href=(item.url) {
            span.kind.(app) title=(item.kind) { (app_icon(shape)) }
            span.title { b { (item.title) } @if !item.detail.is_empty() { small { (item.detail) } } }
            @if !item.badge.is_empty() { span.badge.(item.badge) { (item.badge.replace('_', " ")) } }
            span.when { (when(item.at)) }
        }
    }
}

fn peeked(item: &Item, peeks: &HashMap<String, tracker::Peek>) -> Markup {
    let Some(peek) = item.url.strip_prefix("issues/").and_then(|key| peeks.get(key)) else { return row(item) };
    html! {
        div.peeked {
            (line(item, peek.unread))
            button.chev type="button" aria-expanded="false" aria-label="Preview" onclick=(PEEK) { (PreEscaped(CHEVRON)) }
            (peek.body)
        }
    }
}

fn section(name: &str, href: &str, hot: bool, n: String, app: &str, items: &[&Item], peeks: &HashMap<String, tracker::Peek>) -> Markup {
    html! {
        section.pin.(app) {
            div.head { h2 { a href=(href) { (app_icon(app)) (name) span.n.hot[hot] { (n) } } } }
            @for item in items { (peeked(item, peeks)) }
        }
    }
}

fn away(attention: &tracker::Attention) -> Markup {
    let plural = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    let mut counts = Vec::new();
    counts.extend((!attention.waiting.is_empty()).then(|| plural(attention.waiting.len(), "ping")));
    counts.extend((!attention.unread.is_empty()).then(|| format!("{} updated", plural(attention.unread.len(), "issue"))));
    html! {
        @if let Some(dialog) = &attention.catchup {
            button.away type="button" onclick=(AWAY) {
                (app_icon("bell"))
                span { b { "While you were away" } small { (counts.join(" · ")) } }
                (PreEscaped(CHEVRON))
            }
            (dialog)
        }
    }
}

fn attention_sections(attention: &tracker::Attention, peeks: &HashMap<String, tracker::Peek>, top: bool) -> Markup {
    html! {
        @if top {
            @if !attention.waiting.is_empty() { (section("Waiting on you", "inbox", true, attention.waiting.len().to_string(), "tracker", &refs(&attention.waiting), peeks)) }
            @if !attention.unread.is_empty() { (section("Unread", "inbox", false, attention.unread.len().to_string(), "tracker", &refs(&attention.unread), peeks)) }
        } @else if !attention.asked.is_empty() {
            (section("Waiting on others", "inbox", false, attention.asked.len().to_string(), "tracker", &refs(&attention.asked), peeks))
        }
    }
}

fn refs(items: &[Item]) -> Vec<&Item> {
    items.iter().take(5).collect()
}

fn count(n: usize, limit: i64) -> String {
    if n as i64 >= limit { format!("{n}+") } else { n.to_string() }
}

#[derive(Deserialize, Default)]
struct SearchQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    tab: String,
}

async fn search(
    State(apps): State<Apps>,
    Extension(ctx): Extension<Ctx>,
    Query(query): Query<SearchQuery>,
) -> Result<Html<String>, Failure> {
    let q = query.q.trim();
    let (outcome, problem) = match q {
        "" => (Outcome::default(), None),
        q => match apps.search(&ctx, q, LIMIT).await {
            Ok(outcome) => (outcome, None),
            Err(Failure(StatusCode::BAD_REQUEST, message)) => (Outcome::default(), Some(message)),
            Err(failure) => return Err(failure),
        },
    };
    let shown = outcome.shown(&query.tab, LIMIT);
    let tokens = find::tokens(q);
    let toggle = |chip: &str| {
        let mut next = tokens.clone();
        match next.iter().position(|token| token == chip) {
            Some(i) => drop(next.remove(i)),
            None => next.push(chip.to_owned()),
        }
        search_href(&find::join(&next), "")
    };
    Ok(org_page(
        &ctx,
        if q.is_empty() { "Search" } else { q },
        html! {
            header.head {
                h1 { "Search" }
                @if !q.is_empty() {
                    form method="post" action="pins" {
                        input type="hidden" name="name" value=(q);
                        input type="hidden" name="url" value=(search_href(q, &query.tab));
                        button.ghost { (app_icon("pin")) "Save search" }
                    }
                }
            }
            form method="get" action="search" {
                input type="search" name="q" value=(q) autofocus aria-label="search everything"
                    placeholder="Issues, docs, errors, builds";
            }
            div.chips {
                @for chip in CHIPS {
                    a href=(toggle(chip)) aria-pressed=(tokens.iter().any(|token| token == chip)) { (chip) }
                }
            }
            @if let Some(problem) = &problem { p.error { (problem) } }
            @if !q.is_empty() && problem.is_none() {
                div.tabs data-live="issues inbox builds agents" {
                    a href=(search_href(q, "")) aria-current=[query.tab.is_empty().then_some("page")] {
                        "All " span.dim { (outcome.total()) }
                    }
                    @for (scope, items) in &outcome.found {
                        a href=(search_href(q, scope)) aria-current=[(query.tab == *scope).then_some("page")] {
                            (scope) " " span.dim { (count(items.len(), LIMIT)) }
                        }
                    }
                }
                @if shown.is_empty() { (empty("search", "Nothing matches", "Try fewer words, or drop a filter.")) }
                @for item in shown { (row(item)) }
                @if !outcome.skipped.is_empty() {
                    details {
                        summary.dim { "Skipped in " (outcome.skipped.iter().map(|(scope, _)| *scope).collect::<Vec<_>>().join(", ")) }
                        dl { @for (scope, why) in &outcome.skipped { dt { (scope) } dd { (why) } } }
                    }
                }
            }
            div #recent {}
            details.add {
                summary { "Search syntax" }
                dl {
                    dt { "anywhere" }
                    dd { "in:scope and -in:scope pick where to look, " (find::TIME_HELP) ", -key: negates, key:a,b means either, other words must all appear, \"quote phrases\"" }
                    @for (scope, help) in scopes() { dt { "in:" (scope) } dd { (help) } }
                }
            }
            script { (PreEscaped(RECENT)) }
        },
    ))
}

#[derive(Deserialize, Default)]
struct FeedQuery {
    #[serde(default)]
    only: String,
    before: Option<i64>,
}

fn heading(date: &str, today: &str, yesterday: &str) -> String {
    match date {
        date if date == today => "Today".to_owned(),
        date if date == yesterday => "Yesterday".to_owned(),
        date => day(date),
    }
}

fn feed(items: &[Item]) -> Markup {
    let date = |at: i64| utc(at)[..10].to_owned();
    let (today, yesterday) = (date(now()), date(now() - 86400));
    html! {
        @for (i, item) in items.iter().enumerate() {
            @if i == 0 || date(items[i - 1].at) != date(item.at) { h2.day { (heading(&date(item.at), &today, &yesterday)) } }
            (row(item))
        }
    }
}

async fn activity(
    State(apps): State<Apps>,
    Extension(ctx): Extension<Ctx>,
    Query(query): Query<FeedQuery>,
) -> Result<Html<String>, Failure> {
    if !(query.only.is_empty() || FEEDS.iter().any(|(id, _)| *id == query.only)) {
        return Err(Failure::not_found());
    }
    let before = query.before.unwrap_or(i64::MAX);
    let items = apps.activity(ctx.org_id, tracker::viewer(&ctx), &query.only, before, LIMIT).await?;
    Ok(org_page(
        &ctx,
        "Activity",
        html! {
            header.head { h1 { "Activity" } }
            div.tabs data-live="issues builds agents" {
                a href="activity" aria-current=[query.only.is_empty().then_some("page")] { "All" }
                @for (id, name) in FEEDS {
                    a href={ "activity?only=" (id) } aria-current=[(query.only == id).then_some("page")] { (name) }
                }
            }
            @if items.is_empty() { (empty("activity", "Nothing happened yet", "Issues, errors, builds and agent jobs show up here.")) }
            (feed(&items))
            @if items.len() as i64 == LIMIT {
                @if let Some(last) = items.last() {
                    p { a href={ "activity?only=" (query.only) "&before=" (last.at) } { "Older activity" } }
                }
            }
        },
    ))
}

async fn home(
    State(apps): State<Apps>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Response, Failure> {
    if ctx.welcome {
        return Ok(Redirect::to(&ctx.href("/customize")).into_response());
    }
    if let [only] = ctx.apps[..] {
        let landing = shell::APPS.iter().find(|(id, ..)| *id == only).map_or("", |(.., href)| href);
        return Ok(Redirect::to(&ctx.href(&format!("/{landing}"))).into_response());
    }
    let mut found = Vec::new();
    for (name, q, alarming, app) in TILES.into_iter().filter(|(.., app)| ctx.apps.contains(app)) {
        found.push((name, q, alarming, app, apps.search(&ctx, q, 100).await?));
    }
    let lists: Vec<_> = found
        .iter()
        .map(|(name, q, hot, app, outcome)| (*name, search_href(q, ""), *hot, count(outcome.total(), 100), *app, outcome.shown("", 5)))
        .filter(|list| !list.5.is_empty())
        .collect();
    let attention = match ctx.apps.contains(&"tracker") {
        true => apps.tracker.attention(&ctx).await?,
        false => tracker::Attention::default(),
    };
    let keys = lists
        .iter()
        .flat_map(|list| list.5.iter().copied())
        .chain(attention.waiting.iter().chain(&attention.unread).chain(&attention.asked))
        .filter_map(|item| item.url.strip_prefix("issues/").map(str::to_owned))
        .collect();
    let peeks = apps.tracker.peeks(&ctx, keys).await?;
    let mut pins = Vec::new();
    for pin in apps.shell.pins(&ctx).await? {
        let saved = pin
            .url
            .strip_prefix("search?")
            .and_then(|rest| format!("/?{rest}").parse().ok())
            .and_then(|uri| Query::<SearchQuery>::try_from_uri(&uri).ok());
        let found = match saved {
            Some(Query(saved)) if !saved.q.trim().is_empty() => match apps.search(&ctx, saved.q.trim(), 3).await {
                Ok(outcome) => outcome.shown(&saved.tab, 3).into_iter().map(row).collect(),
                Err(Failure(StatusCode::BAD_REQUEST, _)) => Vec::new(),
                Err(failure) => return Err(failure),
            },
            _ => Vec::new(),
        };
        pins.extend((!found.is_empty()).then_some((pin, found)));
    }
    Ok(org_page(
        &ctx,
        "Overview",
        html! {
            header.head data-live="issues inbox builds agents" { h1 { "Overview" } a.button.ghost href="activity" { "All activity" } }
            (away(&attention))
            (attention_sections(&attention, &peeks, true))
            @for (name, href, hot, n, app, items) in &lists { (section(name, href, *hot, n.clone(), app, items, &peeks)) }
            (attention_sections(&attention, &peeks, false))
            @for (pin, found) in &pins {
                section.pin {
                    div.head {
                        h2 { a href=(pin.url) { (pin.name) } }
                        form method="post" action={ "pins/" (pin.id) "/delete" } { button.link aria-label={ "unpin " (pin.name) } { "Unpin" } }
                    }
                    @for item in found { (item) }
                }
            }
            @if lists.is_empty() && pins.is_empty() && attention.catchup.is_none() && attention.asked.is_empty() { (empty("activity", "Nothing needs you", "No issues assigned to you, no open errors and no failures this week.")) }
        },
    )
    .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tile_and_chip_names_a_real_scope() {
        let names: Vec<&str> = scopes().map(|(name, _)| name).collect();
        for query in TILES.iter().map(|(_, q, ..)| *q).chain(CHIPS) {
            for term in find::tokens(query).iter().filter_map(|token| find::term(token)) {
                if term.key == "in" {
                    assert!(names.contains(&term.values[0].as_str()), "{query}");
                }
            }
        }
        assert_eq!(count(50, 50), "50+");
        assert_eq!(heading("2026-11-02", "2026-11-03", "2026-11-02"), "Yesterday");
        assert_eq!(search_href("a b", "docs"), "search?q=a%20b&tab=docs");
    }
}
