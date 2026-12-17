use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use axum::{
    Extension, Form, Router,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use maud::{Markup, html};
use serde::Deserialize;
use tower::Layer;

use crate::{
    Ctx, Failure, Pending, Role, Shell, client_ip, now, oauth, scim, secret, sha256_hex, sso,
    store::{self, Joined, Joiner, SessionUser},
    ui::{
        APPS, REPO_KINDS, app_icon, app_of, empty, enabled, glyph, hub_page, org_page, path,
        repo_glyph,
    },
    url_encode,
};

const RESERVED: [&str; 12] = [
    "agents",
    "api",
    "login",
    "logout",
    "orgs",
    "invite",
    "sso",
    "callback",
    "mcp",
    "authorize",
    "token",
    "register",
];

const COOKIE: &str = "chi_session";
pub(crate) const SESSION_TTL: i64 = 30 * 86_400;
pub(crate) const EXTERNAL_SESSION_TTL: i64 = 86_400;
const FRESH_SIGN_IN: i64 = 600;
const INVITE_TTL: i64 = 7 * 86_400;
pub(crate) const MIN_PASSWORD: usize = 10;

#[derive(Clone)]
pub struct Visit {
    pub user: Option<SessionUser>,
    token_hash: Option<String>,
}

impl Visit {
    fn native(&self) -> Option<&SessionUser> {
        self.user.as_ref().filter(|user| user.provider.is_none())
    }
}

pub(crate) fn local_path(next: &str) -> &str {
    if next.starts_with('/') && !next.starts_with("//") && !next.contains('\\') {
        next
    } else {
        "/"
    }
}

fn session_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

pub fn session_hash(headers: &HeaderMap) -> Option<String> {
    session_token(headers).map(|token| sha256_hex(token.as_bytes()))
}

pub(crate) fn hash_password(password: &str) -> Result<String, Failure> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).expect("os entropy");
    let salt = SaltString::encode_b64(&salt)
        .map_err(|e| Failure(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|e| Failure(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

pub(crate) fn password_matches(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|parsed| {
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    })
}

impl Shell {
    pub async fn audit(
        &self,
        org_id: Option<i64>,
        user_id: Option<i64>,
        action: &'static str,
        detail: String,
        headers: &HeaderMap,
    ) -> Result<(), Failure> {
        let ip = client_ip(headers);
        self.db
            .call(move |conn| store::audit(conn, org_id, user_id, action, &detail, &ip))
            .await?;
        Ok(())
    }

    pub async fn password_ok(&self, ctx: &Ctx, password: String) -> Result<bool, Failure> {
        let (user_id, email) = (ctx.user_id, ctx.email.clone());
        let known = self
            .db
            .call(move |conn| store::password_hash(conn, &email))
            .await?;
        Ok(tokio::task::spawn_blocking(move || {
            known.is_some_and(|(id, hash)| id == user_id && password_matches(&password, &hash))
        })
        .await?)
    }

    pub async fn fresh_sign_in(&self, headers: &HeaderMap) -> Result<bool, Failure> {
        let Some(hash) = session_hash(headers) else {
            return Ok(false);
        };
        let created = self
            .db
            .call(move |conn| store::session_created(conn, &hash))
            .await?;
        Ok(created.is_some_and(|at| now() - at < FRESH_SIGN_IN))
    }

    pub fn router(&self, rooms: Router, api: Router) -> Router {
        let org_side = Router::new()
            .route("/pins", post(pin))
            .route("/pins/{id}/delete", post(unpin))
            .route("/customize", get(customize).post(set_apps))
            .route("/settings", get(settings))
            .route("/settings/members", post(save_member))
            .route("/settings/audit", get(audit_log))
            .route("/settings/invites", post(create_invite))
            .route("/settings/repos", post(create_repo))
            .route("/settings/repos/{id}", post(update_repo))
            .route("/settings/repos/{id}/token", post(rotate_repo_token))
            .route("/settings/providers", post(create_provider))
            .route("/settings/providers/{id}/delete", post(delete_provider))
            .route("/settings/scim", post(scim::rotate))
            .route("/settings/scim/delete", post(scim::disable))
            .route("/events", get(events))
            .with_state(self.clone())
            .merge(rooms);
        let pages = Router::new()
            .route("/", get(home))
            .route("/orgs", post(create_org))
            .route("/login", get(login_page).post(login))
            .route("/logout", post(logout))
            .route("/invite/{token}", get(invite_page).post(accept_invite))
            .route("/sso/{provider_id}", get(sso_start))
            .route("/callback", get(sso_callback))
            .merge(oauth::routes())
            .merge(scim::routes())
            .route(
                "/sans.woff2",
                get(|| async { font(include_bytes!("../fonts/sans.woff2")) }),
            )
            .route(
                "/mono.woff2",
                get(|| async { font(include_bytes!("../fonts/mono.woff2")) }),
            )
            .with_state(self.clone())
            .fallback_service(middleware::from_fn_with_state(self.clone(), guard).layer(org_side))
            .layer(middleware::from_fn(hub_errors))
            .layer(middleware::from_fn_with_state(self.clone(), visit));
        api.merge(pages)
    }

    async fn start_session(
        &self,
        user_id: i64,
        provider_id: Option<i64>,
        to: &str,
    ) -> Result<Response, Failure> {
        let token = secret();
        let hash = sha256_hex(token.as_bytes());
        let ttl = if provider_id.is_some() {
            EXTERNAL_SESSION_TTL
        } else {
            SESSION_TTL
        };
        self.db
            .call(move |conn| store::create_session(conn, &hash, user_id, provider_id, now() + ttl))
            .await?;
        let secure = if self.url.starts_with("https") {
            "; Secure"
        } else {
            ""
        };
        let cookie =
            format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={ttl}{secure}");
        Ok(([(header::SET_COOKIE, cookie)], Redirect::to(to)).into_response())
    }
}

fn font(bytes: &'static [u8]) -> Response {
    let headers = [
        (header::CONTENT_TYPE, "font/woff2"),
        (header::CACHE_CONTROL, "public, max-age=604800"),
    ];
    (headers, bytes).into_response()
}

const NO_PROXY_REWRITES: HeaderValue = HeaderValue::from_static("private, no-transform");

pub async fn visit(State(shell): State<Shell>, mut req: Request, next: Next) -> Response {
    let token_hash = session_token(req.headers()).map(|token| sha256_hex(token.as_bytes()));
    let user = match token_hash.clone() {
        Some(hash) => match shell
            .db
            .call(move |conn| store::session(conn, &hash, now()))
            .await
        {
            Ok(user) => user,
            Err(failure) => return failure.into_response(),
        },
        None => None,
    };
    req.extensions_mut().insert(Visit { user, token_hash });
    let mut response = next.run(req).await;
    response
        .headers_mut()
        .entry(header::CACHE_CONTROL)
        .or_insert(NO_PROXY_REWRITES);
    response
}

fn split_org(path: &str) -> (&str, &str) {
    let path = path.trim_start_matches('/');
    path.split_once('/').unwrap_or((path, ""))
}

/// Serves `/{org}/…`: resolves the org from the first segment and hands the rest to the org routes.
async fn guard(State(shell): State<Shell>, mut req: Request, next: Next) -> Response {
    let Some(Visit { user, .. }) = req.extensions().get::<Visit>().cloned() else {
        return Failure::not_found().into_response();
    };
    let (slug, rest) = split_org(req.uri().path());
    let inner = match req.uri().query() {
        Some(query) => format!("/{rest}?{query}"),
        None => format!("/{rest}"),
    };
    let Ok(inner) = inner.parse() else {
        return Failure::not_found().into_response();
    };
    let (slug, page, who) = (slug.to_owned(), rest.to_owned(), user.clone());
    let found = shell
        .db
        .call(move |conn| {
            let Some(org) = store::org_by_slug(conn, &slug)? else {
                return Ok(None);
            };
            let (role, apps, pins) = match &who {
                Some(user) => (
                    store::role_in(conn, user, org.id)?,
                    store::apps(conn, user.user_id, org.id)?,
                    store::pins(conn, user.user_id, org.id)?,
                ),
                None => (None, None, Vec::new()),
            };
            Ok(Some((org, role, apps, pins)))
        })
        .await;
    let (org, role, apps, pins) = match found {
        Ok(Some(found)) => found,
        Ok(None) => return Failure::not_found().into_response(),
        Err(failure) => return failure.into_response(),
    };
    let Some(user) = user else {
        let path = req.uri().path_and_query().map_or("/", |pq| pq.as_str());
        return Redirect::to(&format!("/login?next={}", url_encode(path))).into_response();
    };
    let Some(role) = role else {
        return Failure::forbidden().into_response();
    };
    let welcome = apps.is_none();
    let apps = apps.unwrap_or_else(|| enabled(""));
    *req.uri_mut() = inner;
    let navigation = is_navigation(&req);
    let ctx = Ctx {
        org_id: org.id,
        org_name: org.name,
        slug: org.slug,
        user_id: user.user_id,
        email: user.email,
        role,
        app: app_of(&page, &apps),
        apps,
        welcome,
        pins,
    };
    req.extensions_mut().insert(ctx.clone());
    let response = next.run(req).await;
    if !navigation {
        return response;
    }
    let home = (format!("/{}", ctx.slug), "Back to overview");
    error_page(response, home, |title, body| org_page(&ctx, title, body))
}

async fn hub_errors(req: Request, next: Next) -> Response {
    let navigation = is_navigation(&req);
    let signed_in = req
        .extensions()
        .get::<Visit>()
        .is_some_and(|visit| visit.user.is_some());
    let response = next.run(req).await;
    if !navigation {
        return response;
    }
    let home = ("/".to_owned(), "Your orgs");
    error_page(response, home, |title, body| {
        hub_page(title, signed_in, html! { div.gate { (body) } })
    })
}

fn is_navigation(req: &Request) -> bool {
    req.method() == axum::http::Method::GET
        && req
            .headers()
            .get(header::ACCEPT)
            .and_then(|accept| accept.to_str().ok())
            .is_some_and(|accept| accept.contains("text/html"))
}

/// Swaps a bare error response for a full page so app and browser users get a way back.
fn error_page(
    response: Response,
    (href, label): (String, &str),
    page: impl FnOnce(&str, Markup) -> axum::response::Html<String>,
) -> Response {
    let status = response.status();
    let is_html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .is_some_and(|kind| kind.starts_with("text/html"));
    let Some((title, text)) = error_copy(status).filter(|_| !is_html) else {
        return response;
    };
    let body = html! { (empty("search", title, text)) p.back { a href=(href) { (label) } } };
    (status, page(title, body)).into_response()
}

fn error_copy(status: StatusCode) -> Option<(&'static str, &'static str)> {
    match status {
        StatusCode::NOT_FOUND => Some((
            "Page not found",
            "The link may be old, or what it pointed to was deleted.",
        )),
        StatusCode::GONE => Some(("Invite expired", "Ask an owner for a new invite link.")),
        StatusCode::FORBIDDEN => {
            Some(("No access", "Your role in this org cannot open this page."))
        }
        _ if status.is_server_error() => Some(("Something went wrong", "Try again in a moment.")),
        _ => None,
    }
}

async fn events(State(shell): State<Shell>, Extension(ctx): Extension<Ctx>) -> Response {
    let stream = futures_util::stream::unfold(
        (shell.subscribe(), ctx.org_id),
        |(mut rx, org_id)| async move {
            loop {
                match rx.recv().await {
                    Ok((org, topic)) if org == org_id => {
                        let event = axum::response::sse::Event::default().data(topic);
                        return Some((Ok::<_, std::convert::Infallible>(event), (rx, org_id)));
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                }
            }
        },
    );
    axum::response::sse::Sse::new(stream)
        .keep_alive(axum::response::sse::KeepAlive::default())
        .into_response()
}

#[derive(Deserialize)]
struct PinForm {
    #[serde(default)]
    name: String,
    url: String,
}

fn pin_target(url: &str) -> Option<&str> {
    let url = url.trim();
    let head = url.split(['/', '?', '#']).next().unwrap_or("");
    (!url.is_empty()
        && url.len() <= 500
        && !url.starts_with('/')
        && !url.contains('\\')
        && !head.contains(':'))
    .then_some(url)
}

async fn pin(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    Form(form): Form<PinForm>,
) -> Result<Redirect, Failure> {
    let url = pin_target(&form.url)
        .ok_or_else(|| Failure::bad_request("a pin is a page of this org"))?
        .to_owned();
    let name: String = form.name.trim().chars().take(80).collect();
    let name = if name.is_empty() { url.clone() } else { name };
    let (org_id, user_id, to) = (ctx.org_id, ctx.user_id, ctx.href(&format!("/{url}")));
    shell
        .db
        .call(move |conn| {
            conn.execute(
                "INSERT INTO pins (org_id, user_id, name, url, created_at) SELECT ?1, ?2, ?3, ?4, ?5
                 WHERE NOT EXISTS (SELECT 1 FROM pins WHERE org_id = ?1 AND user_id = ?2 AND url = ?4)",
                (org_id, user_id, name, url, now()),
            )
        })
        .await?;
    Ok(Redirect::to(&to))
}

async fn unpin(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
) -> Result<Redirect, Failure> {
    let (org_id, user_id) = (ctx.org_id, ctx.user_id);
    shell
        .db
        .call(move |conn| {
            conn.execute(
                "DELETE FROM pins WHERE id = ?1 AND org_id = ?2 AND user_id = ?3",
                (id, org_id, user_id),
            )
        })
        .await?;
    Ok(Redirect::to(&ctx.href("/")))
}

async fn customize(Extension(ctx): Extension<Ctx>) -> axum::response::Html<String> {
    org_page(
        &ctx,
        "Customize",
        html! {
            @if ctx.welcome { h1 { "What do you mostly do here?" } } @else { header.head { h1 { "Customize" } } }
            p.dim.focus { "This picks which apps you see. It hides noise, it does not change what you are allowed to open." }
            form.focus.welcome[ctx.welcome] method="post" action="customize" {
                div.choices {
                    button.choice name="focus" value="developer" {
                        strong { "Developer" }
                        span { "All four apps: Tracker, Errors, CI/CD and Agents. You start on the overview." }
                        span { @for (id, ..) in APPS { span.(id) { (app_icon(id)) } } }
                    }
                    button.choice name="focus" value="pm" {
                        strong { "Product manager" }
                        span { "Tracker only. Errors, CI/CD and Agents stay hidden until you turn them on." }
                        span { span.tracker { (app_icon("tracker")) } }
                    }
                }
                @for (id, name, _) in APPS {
                    label.(id) { input type="checkbox" name="app" value=(id) checked[ctx.apps.contains(&id)]; (app_icon(id)) (name) }
                }
                button.primary { "Save" }
            }
        },
    )
}

async fn set_apps(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    Form(form): Form<Vec<(String, String)>>,
) -> Result<Redirect, Failure> {
    let picked = |key: &str, value: &str| form.iter().any(|(k, v)| k == key && v == value);
    let apps: Vec<&str> = if picked("focus", "pm") {
        vec!["tracker"]
    } else {
        APPS.iter()
            .map(|(id, ..)| *id)
            .filter(|id| picked("focus", "developer") || picked("app", id))
            .collect()
    };
    if apps.is_empty() {
        return Err(Failure::bad_request("keep at least one app"));
    }
    let (org_id, user_id, saved) = (ctx.org_id, ctx.user_id, apps.join(","));
    shell
        .db
        .call(move |conn| {
            conn.execute(
                "INSERT INTO spaces (user_id, org_id, space) VALUES (?1, ?2, ?3)
                 ON CONFLICT (user_id, org_id) DO UPDATE SET space = excluded.space",
                (user_id, org_id, saved),
            )
        })
        .await?;
    Ok(Redirect::to(&ctx.href("/")))
}

async fn home(
    State(shell): State<Shell>,
    Extension(visit): Extension<Visit>,
) -> Result<Response, Failure> {
    let Some(user) = visit.user else {
        return Ok(Redirect::to("/login").into_response());
    };
    let who = user.clone();
    let orgs = shell
        .db
        .call(move |conn| store::orgs_of(conn, &who))
        .await?;
    let admin = user.admin && user.provider.is_none();
    Ok(hub_page(
        "Your orgs",
        true,
        html! {
            div.gate {
                h1 { "Your orgs" }
                p.dim { "Signed in as " (user.email) }
                @if orgs.is_empty() { (empty("teams", "No orgs yet", "Ask an owner for an invite link.")) } @else {
                    div.box {
                        @for (org, role) in &orgs {
                            a.item href={ "/" (org.slug) "/" } {
                                i.mark { (org.name.chars().take(1).collect::<String>().to_uppercase()) }
                                span.title { strong { (org.name) } small { (format!("{role:?}")) } }
                            }
                        }
                    }
                }
                @if admin {
                    details.add {
                        summary { "New org" }
                        form.stack method="post" action="/orgs" {
                            label { "Name" input name="name" required; }
                            label { "Address" input name="slug" required pattern="[a-z0-9-]+" placeholder="acme"; }
                            button.primary { "Create org" }
                        }
                    }
                    a.dim href="/agents/accounts" { "Agent accounts" }
                }
            }
        },
    )
    .into_response())
}

#[derive(Deserialize)]
struct NewOrg {
    name: String,
    slug: String,
}

async fn create_org(
    State(shell): State<Shell>,
    Extension(visit): Extension<Visit>,
    Form(form): Form<NewOrg>,
) -> Result<Response, Failure> {
    let Some(owner) = visit
        .native()
        .filter(|user| user.admin)
        .map(|user| user.user_id)
    else {
        return Err(Failure::forbidden());
    };
    let (name, slug) = (form.name.trim().to_owned(), form.slug.trim().to_owned());
    let slug_ok = !slug.is_empty()
        && !RESERVED.contains(&slug.as_str())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if name.is_empty() || !slug_ok {
        return Err(Failure::bad_request("invalid name or slug"));
    }
    if !shell
        .db
        .call(move |conn| store::create_org(conn, &slug, &name, owner))
        .await?
    {
        return Err(Failure::bad_request("slug already in use"));
    }
    Ok(Redirect::to("/").into_response())
}

#[derive(Deserialize, Default)]
struct Target {
    #[serde(default)]
    next: String,
}

async fn login_form(
    shell: &Shell,
    target: &Target,
    signed_in: bool,
    notice: &str,
) -> Result<Response, Failure> {
    let slug = split_org(&target.next).0.to_owned();
    let providers = shell
        .db
        .call(move |conn| {
            let org = store::org_by_slug(conn, &slug)?;
            Ok(store::providers(conn)?
                .into_iter()
                .filter(|provider| org.as_ref().is_none_or(|org| org.id == provider.org_id))
                .collect::<Vec<_>>())
        })
        .await?;
    let query = format!("next={}", url_encode(&target.next));
    Ok(hub_page(
        "Sign in",
        signed_in,
        html! {
            div.gate {
                h1 { "Sign in to chi" }
                @if !notice.is_empty() { p.error { (notice) } }
                @for provider in &providers {
                    a.button href=(format!("/sso/{}?{query}", provider.id)) { "Continue with " (provider.name) }
                }
                @if !providers.is_empty() { p.or { "or" } }
                form.stack method="post" action="/login" {
                    input type="hidden" name="next" value=(target.next);
                    label { "Email" input type="email" name="email" autocomplete="username" required autofocus; }
                    label { "Password" input type="password" name="password" autocomplete="current-password" required; }
                    button.primary { "Sign in" }
                }
            }
        },
    )
    .into_response())
}

async fn login_page(
    State(shell): State<Shell>,
    Extension(visit): Extension<Visit>,
    Query(target): Query<Target>,
) -> Result<Response, Failure> {
    if visit.user.is_some() {
        return Ok(Redirect::to(local_path(&target.next)).into_response());
    }
    login_form(&shell, &target, false, "").await
}

#[derive(Deserialize)]
struct Credentials {
    email: String,
    password: String,
    #[serde(flatten)]
    target: Target,
}

async fn login(
    State(shell): State<Shell>,
    headers: HeaderMap,
    Form(form): Form<Credentials>,
) -> Result<Response, Failure> {
    if !shell.logins.allow(&client_ip(&headers)) {
        return Err(Failure::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too many attempts, wait a few minutes",
        ));
    }
    let email = form.email.trim().to_lowercase();
    let known = shell
        .db
        .call(move |conn| store::password_hash(conn, &email))
        .await?;
    let password = form.password;
    let known_id = known.as_ref().map(|(user_id, _)| *user_id);
    let user_id = tokio::task::spawn_blocking(move || {
        known.and_then(|(user_id, hash)| password_matches(&password, &hash).then_some(user_id))
    })
    .await?;
    let Some(user_id) = user_id else {
        if known_id.is_some() {
            shell
                .audit(
                    None,
                    known_id,
                    "sign-in failed",
                    "password".to_owned(),
                    &headers,
                )
                .await?;
        }
        return login_form(&shell, &form.target, false, "Wrong email or password.").await;
    };
    shell
        .audit(
            None,
            Some(user_id),
            "signed in",
            "password".to_owned(),
            &headers,
        )
        .await?;
    shell
        .start_session(user_id, None, local_path(&form.target.next))
        .await
}

async fn logout(
    State(shell): State<Shell>,
    Extension(visit): Extension<Visit>,
    headers: HeaderMap,
    Query(target): Query<Target>,
) -> Result<Response, Failure> {
    if let Some(user) = &visit.user {
        shell
            .audit(
                None,
                Some(user.user_id),
                "signed out",
                String::new(),
                &headers,
            )
            .await?;
    }
    if let Some(hash) = visit.token_hash {
        shell
            .db
            .call(move |conn| store::delete_session(conn, &hash))
            .await?;
    }
    let cookie = format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0");
    let to = format!("/login?next={}", url_encode(&target.next));
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to(&to)).into_response())
}

async fn invite_page(
    State(shell): State<Shell>,
    Extension(visit): Extension<Visit>,
    Path(token): Path<String>,
) -> Result<Response, Failure> {
    let hash = sha256_hex(token.as_bytes());
    if !shell
        .db
        .call(move |conn| store::invite_exists(conn, &hash, now()))
        .await?
    {
        return Err(Failure::new(
            StatusCode::GONE,
            "this invite is used or expired",
        ));
    }
    Ok(hub_page(
        "Invite",
        visit.user.is_some(),
        html! {
            div.gate {
                h1 { "You are invited" }
                form.stack method="post" {
                    @if let Some(user) = visit.native() {
                        p.dim { "You are signed in as " b { (user.email) } "." }
                    } @else {
                        p.dim { "Create your account to accept the invite." }
                        label { "Email" input type="email" name="email" autocomplete="username" required; }
                        label {
                            "Password, " (MIN_PASSWORD) "+ characters"
                            input type="password" name="password" autocomplete="new-password" minlength=(MIN_PASSWORD) required;
                        }
                    }
                    button.primary { "Accept invite" }
                }
            }
        },
    )
    .into_response())
}

#[derive(Deserialize)]
struct Signup {
    #[serde(default)]
    email: String,
    #[serde(default)]
    password: String,
}

async fn accept_invite(
    State(shell): State<Shell>,
    Extension(visit): Extension<Visit>,
    Path(token): Path<String>,
    headers: HeaderMap,
    Form(form): Form<Signup>,
) -> Result<Response, Failure> {
    let joiner = match visit.native() {
        Some(user) => Joiner::Existing(user.user_id),
        None => {
            let email = form.email.trim().to_lowercase();
            if !email.contains('@') || form.password.len() < MIN_PASSWORD {
                return Err(Failure::bad_request(
                    "a valid email and a longer password are required",
                ));
            }
            let password = form.password;
            let password_hash =
                tokio::task::spawn_blocking(move || hash_password(&password)).await??;
            Joiner::New {
                email,
                password_hash,
            }
        }
    };
    let hash = sha256_hex(token.as_bytes());
    match shell
        .db
        .call(move |conn| store::accept_invite(conn, &hash, now(), joiner))
        .await?
    {
        Joined::User(user_id) => {
            shell
                .audit(
                    None,
                    Some(user_id),
                    "invite accepted",
                    String::new(),
                    &headers,
                )
                .await?;
            shell.start_session(user_id, None, "/").await
        }
        Joined::BadInvite => Err(Failure::new(
            StatusCode::GONE,
            "this invite is used or expired",
        )),
        Joined::EmailTaken => Err(Failure::bad_request(
            "that email already has an account: sign in first, then open the invite again",
        )),
    }
}

async fn sso_start(
    State(shell): State<Shell>,
    Path(provider_id): Path<i64>,
    Query(target): Query<Target>,
) -> Result<Response, Failure> {
    let provider = shell
        .db
        .call(move |conn| {
            Ok(store::providers(conn)?
                .into_iter()
                .find(|p| p.id == provider_id))
        })
        .await?
        .ok_or_else(Failure::not_found)?;
    let issuer = provider.issuer.clone();
    let endpoints = tokio::task::spawn_blocking(move || sso::discover(&issuer))
        .await?
        .map_err(|e| Failure(StatusCode::BAD_GATEWAY, e))?;
    let verifier = secret();
    let challenge = sso::challenge(&verifier);
    let state = shell.hold(Pending {
        provider_id,
        verifier,
        next: target.next,
    });
    Ok(Redirect::to(&format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope=identity&code_challenge={challenge}&code_challenge_method=S256&state={state}",
        endpoints.authorization,
        url_encode(&provider.client_id),
        url_encode(&shell.url("/callback")),
    ))
    .into_response())
}

#[derive(Deserialize)]
struct Callback {
    #[serde(default)]
    code: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    error: String,
}

async fn sso_callback(
    State(shell): State<Shell>,
    headers: HeaderMap,
    Query(query): Query<Callback>,
) -> Result<Response, Failure> {
    let Some(Pending {
        provider_id,
        verifier,
        next,
    }) = shell.take(&query.state)
    else {
        return Err(Failure::bad_request("sign-in expired, start again"));
    };
    if query.code.is_empty() {
        let target = Target { next };
        return login_form(
            &shell,
            &target,
            false,
            &format!("Sign-in was not completed: {}", query.error),
        )
        .await;
    }
    let provider = shell
        .db
        .call(move |conn| {
            Ok(store::providers(conn)?
                .into_iter()
                .find(|p| p.id == provider_id))
        })
        .await?
        .ok_or_else(Failure::not_found)?;
    let redirect_uri = shell.url("/callback");
    let via = provider.name.clone();
    let (issuer, client_id, code) = (
        provider.issuer.clone(),
        provider.client_id.clone(),
        query.code,
    );
    let (subject, email) = tokio::task::spawn_blocking(move || {
        let endpoints = sso::discover(&issuer)?;
        sso::identify(&endpoints, &client_id, &code, &verifier, &redirect_uri)
    })
    .await?
    .map_err(|e| Failure(StatusCode::BAD_GATEWAY, e))?;
    let org_id = provider.org_id;
    let (user_id, slug) = shell
        .db
        .call(move |conn| {
            let user_id = store::sign_in_external(conn, provider_id, org_id, &subject, &email)?;
            Ok((
                user_id,
                store::org(conn, org_id)?
                    .map(|org| org.slug)
                    .unwrap_or_default(),
            ))
        })
        .await?;
    let to = if next.is_empty() {
        format!("/{slug}")
    } else {
        local_path(&next).to_owned()
    };
    shell
        .audit(None, Some(user_id), "signed in", via, &headers)
        .await?;
    shell.start_session(user_id, Some(provider_id), &to).await
}

fn role_options(current: &str) -> Markup {
    html! {
        @for role in [Role::Viewer, Role::Maintainer, Role::Owner] {
            option value=(role.as_str()) selected[role.as_str() == current] { (format!("{role:?}")) }
        }
    }
}

fn kind_options(current: &str) -> Markup {
    html! {
        option value="" { "Other" }
        @for (kind, _) in REPO_KINDS {
            option value=(kind) selected[kind == current] { (kind) }
        }
    }
}

fn repos_section(repos: &[store::Repo], maintainer: bool) -> Markup {
    html! {
        section {
            header {
                div { h2 { "Repos" } p.dim { "Codebases that upload builds. Each one has its own upload token." } }
                @if maintainer {
                    details.display {
                        summary { "Add repo" }
                        form method="post" action="settings/repos" {
                            label { "Name" input name="name" required; }
                            label { "Type" select name="kind" { (kind_options("")) } }
                            label { "URL" input name="url" placeholder="https://github.com/org/repo"; }
                            button.primary { "Add repo" }
                        }
                    }
                }
            }
            div.box {
                @if repos.is_empty() { p.item.dim { "No repos yet." } }
                @for repo in repos {
                    div.item {
                        (glyph(repo_glyph(&repo.kind)))
                        span.title { strong { (repo.name) } small { (if repo.url.is_empty() { &repo.kind } else { &repo.url }) } }
                        @if maintainer {
                            details.display.wide {
                                summary { "Edit" }
                                form method="post" action=(format!("settings/repos/{}", repo.id)) {
                                    label { "Type" select name="kind" { (kind_options(&repo.kind)) } }
                                    label { "URL" input name="url" value=(repo.url) placeholder="https://github.com/org/repo"; }
                                    label {
                                        "Pipeline flake, {rev} becomes the built commit"
                                        input name="pipeline" value=(repo.pipeline) placeholder="github:org/repo/{rev}";
                                    }
                                    button.primary { "Save" }
                                    button formaction=(format!("settings/repos/{}/token", repo.id)) title="Replaces the current token" { "New upload token" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn members_section(members: &[store::Member], owner: bool) -> Markup {
    html! {
        section {
            header {
                div { h2 { "Members" } p.dim { "Suite admins reach every org without being listed here." } }
                @if owner {
                    details.display {
                        summary { "Invite" }
                        form method="post" action="settings/invites" {
                            label { "Role" select name="role" { (role_options("viewer")) } }
                            button.primary { "Create invite link" }
                        }
                    }
                }
            }
            div.box {
                @for member in members {
                    div.item {
                        span.title { strong { (member.email) } }
                        @if owner {
                            form.auto method="post" action="settings/members" {
                                input type="hidden" name="user_id" value=(member.user_id);
                                select name="role" aria-label={ "role of " (member.email) } { (role_options(&member.role)) }
                                noscript { button { "Save" } }
                            }
                            details.display {
                                summary aria-label={ "options for " (member.email) } { (app_icon("more")) }
                                form.pop method="post" action="settings/members" {
                                    input type="hidden" name="user_id" value=(member.user_id);
                                    button.danger name="role" value="" { "Remove from org" }
                                }
                            }
                        } @else { span.dim { (member.role) } }
                    }
                }
            }
        }
    }
}

fn providers_section(providers: &[store::Provider]) -> Markup {
    html! {
        section {
            header {
                div { h2 { "Sign-in providers" } p.dim { "Other services whose accounts can sign in to this org." } }
                details.display.wide {
                    summary { "Add provider" }
                    form method="post" action="settings/providers" {
                        label { "Name shown on the sign-in page" input name="name" required; }
                        label { "Issuer URL" input name="issuer" placeholder="https://…" required; }
                        label {
                            "Roles"
                            select name="trusted" {
                                option value="0" { "Its users are always viewers" }
                                option value="1" { "Its users keep the role they are given here" }
                            }
                        }
                        button.primary { "Add provider" }
                    }
                }
            }
            div.box {
                @if providers.is_empty() { p.item.dim { "Only email and password for now." } }
                @for provider in providers {
                    div.item {
                        span.title { strong { (provider.name) } small { (provider.issuer) } }
                        form method="post" action=(format!("settings/providers/{}/delete", provider.id)) { button.danger { "Remove" } }
                    }
                }
            }
        }
    }
}

#[derive(Deserialize)]
struct AuditFilter {
    #[serde(default)]
    action: String,
}

const AUDIT_ACTIONS: [&str; 16] = [
    "signed in",
    "sign-in failed",
    "signed out",
    "invite created",
    "invite accepted",
    "member role changed",
    "member removed",
    "repo created",
    "repo updated",
    "repo token rotated",
    "sso provider added",
    "sso provider removed",
    "scim provisioned",
    "scim deprovisioned",
    "scim token rotated",
    "scim disabled",
];

async fn audit_log(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    Query(filter): Query<AuditFilter>,
) -> Result<Response, Failure> {
    ctx.require(Role::Owner)?;
    let (org_id, action) = (ctx.org_id, filter.action.clone());
    let entries = shell
        .db
        .call(move |conn| store::audit_log(conn, org_id, &action, 500))
        .await?;
    Ok(org_page(
        &ctx,
        "Settings",
        html! {
            header.head {
                (path("settings", "settings", "Settings", "Audit log"))
                form.auto method="get" action="settings/audit" {
                    select name="action" aria-label="action" {
                        option value="" { "All actions" }
                        @for name in AUDIT_ACTIONS { option value=(name) selected[name == filter.action] { (name) } }
                    }
                    noscript { button { "Filter" } }
                }
            }
            table.audit {
                thead { tr { th { "When" } th { "Who" } th { "Action" } th { "Detail" } th { "IP" } } }
                tbody {
                    @for entry in &entries {
                        tr { td title=(crate::utc(entry.at)) { (crate::ago(entry.at)) } td { (entry.email) } td { (entry.action) } td { (entry.detail) } td.dim { (entry.ip) } }
                    }
                }
            }
            @if entries.is_empty() { (empty("activity", "Nothing recorded yet", "Sign-ins, member changes and token rotations show up here.")) }
        },
    )
    .into_response())
}

async fn settings(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
) -> Result<Response, Failure> {
    let org_id = ctx.org_id;
    let provisioning = scim::enabled(&shell, ctx.org_id).await?;
    let (members, repos, providers) = shell
        .db
        .call(move |conn| {
            let providers: Vec<_> = store::providers(conn)?
                .into_iter()
                .filter(|p| p.org_id == org_id)
                .collect();
            Ok((
                store::members(conn, org_id)?,
                store::repos(conn, org_id)?,
                providers,
            ))
        })
        .await?;
    let owner = ctx.role >= Role::Owner;
    Ok(org_page(
        &ctx,
        "Settings",
        html! {
            header.head { h1 { "Settings" } a.button.ghost href="customize" { "Customize" } @if owner { a.button.ghost href="setup" { "Setup" } a.button.ghost href="settings/audit" { "Audit log" } } }
            div.panels {
                (repos_section(&repos, ctx.role >= Role::Maintainer))
                (members_section(&members, owner))
                @if owner {
                    (providers_section(&providers))
                    section {
                        header { div { h2 { "SCIM provisioning" } p.dim { "Lets Okta, Entra ID or another identity provider add and remove members. Deactivated users lose access; owners are never removed this way." } } }
                        div.box {
                            div.item {
                                span.title { strong { (if provisioning { "Enabled" } else { "Disabled" }) } small { (shell.url("/scim/v2")) } }
                                form method="post" action="settings/scim" { button { (if provisioning { "New token" } else { "Enable" }) } }
                                @if provisioning { form method="post" action="settings/scim/delete" { button.danger { "Disable" } } }
                            }
                        }
                    }
                }
            }
        },
    )
    .into_response())
}

#[derive(Deserialize)]
struct MemberForm {
    user_id: i64,
    role: String,
}

async fn save_member(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    headers: HeaderMap,
    Form(form): Form<MemberForm>,
) -> Result<Response, Failure> {
    ctx.require(Role::Owner)?;
    let role = match form.role.as_str() {
        "" => None,
        other => Some(Role::parse(other).ok_or_else(|| Failure::bad_request("unknown role"))?),
    };
    let org_id = ctx.org_id;
    let email = shell
        .db
        .call(move |conn| {
            store::set_role(conn, org_id, form.user_id, role)?;
            store::email_of(conn, form.user_id)
        })
        .await?;
    let (action, detail) = match role {
        Some(role) => ("member role changed", format!("{email}: {}", role.as_str())),
        None => ("member removed", email),
    };
    shell
        .audit(Some(org_id), Some(ctx.user_id), action, detail, &headers)
        .await?;
    Ok(Redirect::to(&ctx.href("/settings")).into_response())
}

pub(crate) fn once(ctx: &Ctx, title: &str, label: &str, value: &str) -> Response {
    org_page(
        ctx,
        title,
        html! {
            header.head { (path("settings", "settings", "Settings", title)) }
            div.panels {
                section {
                    header { div { h2 { (label) } p.dim { "Shown once. Copy it now." } } }
                    div.box { div.item { code.title { (value) } button type="button" data-copy=(value) { "Copy" } } }
                    a.dim href="settings" { "Back to settings" }
                }
            }
        },
    )
    .into_response()
}

#[derive(Deserialize)]
struct InviteForm {
    role: String,
}

async fn create_invite(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    headers: HeaderMap,
    Form(form): Form<InviteForm>,
) -> Result<Response, Failure> {
    ctx.require(Role::Owner)?;
    let role = Role::parse(&form.role).ok_or_else(|| Failure::bad_request("unknown role"))?;
    let token = secret();
    let (hash, org_id) = (sha256_hex(token.as_bytes()), ctx.org_id);
    shell
        .db
        .call(move |conn| store::create_invite(conn, &hash, Some(org_id), role, now() + INVITE_TTL))
        .await?;
    shell
        .audit(
            Some(org_id),
            Some(ctx.user_id),
            "invite created",
            role.as_str().to_owned(),
            &headers,
        )
        .await?;
    let link = shell.url(&format!("/invite/{token}"));
    Ok(once(
        &ctx,
        "Invite link",
        &format!("Valid for 7 days, one use, role {}.", role.as_str()),
        &link,
    ))
}

#[derive(Deserialize)]
struct RepoForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    pipeline: String,
}

impl RepoForm {
    fn checked(self) -> Result<(String, String, String, String), Failure> {
        let url = self.url.trim().trim_end_matches('/').to_owned();
        if !(url.is_empty() || url.starts_with("https://")) {
            return Err(Failure::bad_request("the url must be https"));
        }
        if !(self.kind.is_empty() || REPO_KINDS.iter().any(|(kind, _)| *kind == self.kind)) {
            return Err(Failure::bad_request("unknown repo type"));
        }
        let pipeline = self.pipeline.trim().to_owned();
        if pipeline.len() > 300
            || pipeline.chars().any(char::is_whitespace)
            || pipeline.starts_with('-')
        {
            return Err(Failure::bad_request("the pipeline is one flake reference"));
        }
        Ok((self.name.trim().to_owned(), url, self.kind, pipeline))
    }
}

async fn create_repo(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    headers: HeaderMap,
    Form(form): Form<RepoForm>,
) -> Result<Response, Failure> {
    ctx.require(Role::Maintainer)?;
    let (name, url, kind, _) = form.checked()?;
    if name.is_empty() {
        return Err(Failure::bad_request("a name is required"));
    }
    let token = secret();
    let (hash, org_id, label, detail) = (
        sha256_hex(token.as_bytes()),
        ctx.org_id,
        format!("Upload token for {name}."),
        name.clone(),
    );
    if !shell
        .db
        .call(move |conn| store::create_repo(conn, org_id, &name, &url, &kind, &hash))
        .await?
    {
        return Err(Failure::bad_request("a repo with that name already exists"));
    }
    shell
        .audit(
            Some(org_id),
            Some(ctx.user_id),
            "repo created",
            detail,
            &headers,
        )
        .await?;
    Ok(once(&ctx, "Upload token", &label, &token))
}

async fn update_repo(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<RepoForm>,
) -> Result<Response, Failure> {
    ctx.require(Role::Maintainer)?;
    let (_, url, kind, pipeline) = form.checked()?;
    let (org_id, detail) = (ctx.org_id, format!("repo {id}: {url}"));
    shell
        .db
        .call(move |conn| store::update_repo(conn, org_id, id, &url, &kind, &pipeline))
        .await?;
    shell
        .audit(
            Some(org_id),
            Some(ctx.user_id),
            "repo updated",
            detail,
            &headers,
        )
        .await?;
    Ok(Redirect::to(&ctx.href("/settings")).into_response())
}

async fn rotate_repo_token(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    ctx.require(Role::Maintainer)?;
    let token = secret();
    let (hash, org_id) = (sha256_hex(token.as_bytes()), ctx.org_id);
    let name = shell
        .db
        .call(move |conn| store::rotate_repo_token(conn, org_id, id, &hash))
        .await?
        .ok_or_else(Failure::not_found)?;
    shell
        .audit(
            Some(org_id),
            Some(ctx.user_id),
            "repo token rotated",
            name.clone(),
            &headers,
        )
        .await?;
    Ok(once(
        &ctx,
        "Upload token",
        &format!("New upload token for {name}. The old one stopped working."),
        &token,
    ))
}

#[derive(Deserialize)]
struct ProviderForm {
    name: String,
    issuer: String,
    trusted: String,
}

async fn create_provider(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    headers: HeaderMap,
    Form(form): Form<ProviderForm>,
) -> Result<Response, Failure> {
    ctx.require(Role::Owner)?;
    let (name, issuer) = (
        form.name.trim().to_owned(),
        form.issuer.trim().trim_end_matches('/').to_owned(),
    );
    if name.is_empty()
        || !(issuer.starts_with("https://") || issuer.starts_with("http://localhost:"))
    {
        return Err(Failure::bad_request(
            "a name and an https issuer are required",
        ));
    }
    let (probe, redirect_uri) = (issuer.clone(), shell.url("/callback"));
    let client_id =
        tokio::task::spawn_blocking(move || sso::register(&sso::discover(&probe)?, &redirect_uri))
            .await?
            .map_err(|e| Failure(StatusCode::BAD_GATEWAY, e))?;
    let (org_id, trusted, detail) = (
        ctx.org_id,
        form.trusted == "1",
        format!("{name} ({issuer})"),
    );
    shell
        .db
        .call(move |conn| store::create_provider(conn, org_id, &name, &issuer, &client_id, trusted))
        .await?;
    shell
        .audit(
            Some(org_id),
            Some(ctx.user_id),
            "sso provider added",
            detail,
            &headers,
        )
        .await?;
    Ok(Redirect::to(&ctx.href("/settings")).into_response())
}

async fn delete_provider(
    State(shell): State<Shell>,
    Extension(ctx): Extension<Ctx>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    ctx.require(Role::Owner)?;
    let org_id = ctx.org_id;
    shell
        .db
        .call(move |conn| store::delete_provider(conn, org_id, id))
        .await?;
    shell
        .audit(
            Some(org_id),
            Some(ctx.user_id),
            "sso provider removed",
            format!("provider {id}"),
            &headers,
        )
        .await?;
    Ok(Redirect::to(&ctx.href("/settings")).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_stay_inside_the_org() {
        assert_eq!(pin_target(" search?q=in:bugs "), Some("search?q=in:bugs"));
        assert_eq!(pin_target("issues/CHI-1"), Some("issues/CHI-1"));
        for bad in [
            "",
            "/x",
            "//evil.com",
            "javascript:alert(1)",
            "https://x.y",
            "a\\b",
        ] {
            assert_eq!(pin_target(bad), None, "{bad}");
        }
    }

    #[test]
    fn next_is_only_ever_a_local_path() {
        assert_eq!(local_path("/bugs?x=1"), "/bugs?x=1");
        assert_eq!(local_path("//evil.test"), "/");
        assert_eq!(local_path("https://evil.test"), "/");
        assert_eq!(local_path("/\\evil.test"), "/");
        assert_eq!(local_path(""), "/");
    }

    #[test]
    fn only_dead_ends_get_an_error_page() {
        assert_eq!(
            error_copy(StatusCode::NOT_FOUND).unwrap().0,
            "Page not found"
        );
        assert!(error_copy(StatusCode::BAD_GATEWAY).is_some());
        assert_eq!(error_copy(StatusCode::BAD_REQUEST), None);
        assert_eq!(error_copy(StatusCode::OK), None);
    }

    #[test]
    fn org_is_the_first_path_segment() {
        assert_eq!(split_org("/cc/bugs/7"), ("cc", "bugs/7"));
        assert_eq!(split_org("/cc"), ("cc", ""));
        assert_eq!(split_org("/"), ("", ""));
    }

    #[test]
    fn session_cookie_is_found_among_others() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            "a=1; chi_session=abc; chi_session_x=no".parse().unwrap(),
        );
        assert_eq!(session_token(&headers), Some("abc"));
    }

    #[test]
    fn passwords_round_trip() {
        let hash = hash_password("correct horse").unwrap();
        assert!(password_matches("correct horse", &hash));
        assert!(!password_matches("wrong", &hash));
    }
}
