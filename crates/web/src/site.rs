// SPDX-License-Identifier: GPL-3.0-or-later
//! Who may see what. The admin area only answers on this computer, and never through nginx.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use axum::extract::{ConnectInfo, Form, Path, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::door::{Door, Visitor};
use crate::login::{self, Sessions};
use crate::proxy::{self, Echo, Finding};
use crate::{Shared, lock, pages};

const COOKIE: &str = "podbooth";
const FORWARDED: &str = "x-forwarded-for";

#[derive(Clone)]
struct Site {
    shared: Shared,
    sessions: Arc<Mutex<Sessions>>,
    /// The code that a running test expects, and what the last one found.
    code: Arc<Mutex<Option<String>>>,
    findings: Arc<Mutex<Vec<Finding>>>,
}

pub async fn serve(door: Door, shared: Shared) {
    let site = Site { shared, sessions: Arc::default(), code: Arc::default(), findings: Arc::default() };
    let admin = Router::new()
        .route("/", get(overview))
        .route("/login", get(login_page).post(log_in))
        .route("/logout", post(log_out))
        .route("/public", get(public).post(save_public))
        .route("/public/test", post(test))
        .route("/public/nginx.conf", get(nginx))
        .layer(middleware::from_fn(only_here));
    let router = Router::new()
        .route("/", get(front))
        .route("/check/{code}", get(check))
        .route("/style.css", get(|| async { ([(header::CONTENT_TYPE, "text/css")], pages::STYLE) }))
        .route("/icon.png", get(|| async { ([(header::CONTENT_TYPE, "image/png")], pages::ICON) }))
        .nest("/admin", admin)
        .fallback(|| async { (StatusCode::NOT_FOUND, Html(pages::message("Nothing here", "This page doesn't exist."))) })
        .layer(middleware::from_fn_with_state(site.clone(), guard))
        .with_state(site);
    let _ = axum::serve(door, router.into_make_service_with_connect_info::<Visitor>()).await;
}

fn field(headers: &HeaderMap, name: impl header::AsHeaderName) -> &str {
    headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default()
}

/// The name in the address, without the port.
fn host(headers: &HeaderMap) -> &str {
    let host = field(headers, header::HOST);
    match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => name,
        _ => host,
    }
}

/// From this computer, and not passed on by an nginx on it.
fn here(visitor: Visitor, headers: &HeaderMap) -> bool {
    let local = matches!(host(headers), "localhost" | "127.0.0.1");
    visitor.address.ip().to_canonical().is_loopback() && !headers.contains_key(FORWARDED) && local
}

async fn guard(State(site): State<Site>, ConnectInfo(visitor): ConnectInfo<Visitor>, request: Request, next: Next) -> Response {
    let (headers, name) = (request.headers(), host(request.headers()));
    let ours = site.shared.config().name;
    // Otherwise another website could lead a browser here under its own name.
    let known = name == "localhost" || name.parse::<IpAddr>().is_ok() || (!ours.is_empty() && name.eq_ignore_ascii_case(&ours));
    let mut response = if !known {
        (StatusCode::MISDIRECTED_REQUEST, Html(pages::message("Wrong address", "PodBooth doesn't know this name.")))
            .into_response()
    } else if !visitor.encrypted && !visitor.address.ip().to_canonical().is_loopback() {
        let path = request.uri().path_and_query().map_or("/", |p| p.as_str());
        Redirect::permanent(&format!("https://{}{path}", field(headers, header::HOST))).into_response()
    } else {
        next.run(request).await
    };
    let policy =
        "default-src 'none'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, policy),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CACHE_CONTROL, "no-store"),
        (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
    ] {
        response.headers_mut().insert(name, HeaderValue::from_static(value));
    }
    response
}

async fn only_here(ConnectInfo(visitor): ConnectInfo<Visitor>, request: Request, next: Next) -> Response {
    if here(visitor, request.headers()) {
        return next.run(request).await;
    }
    (StatusCode::NOT_FOUND, Html(pages::message("Nothing here", "This page doesn't exist."))).into_response()
}

async fn front(State(site): State<Site>, ConnectInfo(visitor): ConnectInfo<Visitor>, headers: HeaderMap) -> Response {
    if here(visitor, &headers) {
        return Redirect::to("/admin").into_response();
    }
    Html(pages::front(&site.shared.info())).into_response()
}

fn token(headers: &HeaderMap) -> Option<&str> {
    field(headers, header::COOKIE).split(';').find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

impl Site {
    /// What the forms of whoever is logged in have to carry.
    fn form(&self, headers: &HeaderMap) -> Result<String, Box<Response>> {
        let form = token(headers).and_then(|t| lock(&self.sessions).form(t));
        form.ok_or_else(|| Box::new(Redirect::to("/admin/login").into_response()))
    }

    fn allowed(&self, headers: &HeaderMap, sent: &str) -> Result<String, Box<Response>> {
        let form = self.form(headers)?;
        if form == sent { Ok(form) } else { Err(Box::new(StatusCode::FORBIDDEN.into_response())) }
    }
}

fn failed(error: &anyhow::Error) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, Html(pages::message("That didn't work", &format!("{error:#}")))).into_response()
}

async fn overview(State(site): State<Site>, headers: HeaderMap) -> Response {
    match site.form(&headers) {
        Ok(form) => Html(pages::overview(&form, &site.shared.config(), &site.shared.info())).into_response(),
        Err(r) => *r,
    }
}

async fn login_page(State(site): State<Site>, headers: HeaderMap) -> Response {
    match site.form(&headers) {
        Ok(_) => Redirect::to("/admin").into_response(),
        Err(_) => Html(pages::login(None)).into_response(),
    }
}

#[derive(Deserialize)]
struct Login {
    password: String,
}

async fn log_in(State(site): State<Site>, Form(Login { password }): Form<Login>) -> Response {
    let wait =
        (StatusCode::TOO_MANY_REQUESTS, Html(pages::login(Some("Too many wrong passwords. Wait a minute, then try again."))));
    if lock(&site.sessions).waiting() {
        return wait.into_response();
    }
    let hash = site.shared.config().password;
    // Takes a moment on purpose, so not where the others are served.
    let right = tokio::task::spawn_blocking(move || login::right(&password, &hash)).await.unwrap_or(false);
    let mut sessions = lock(&site.sessions);
    if !right {
        sessions.refused();
        return (StatusCode::UNAUTHORIZED, Html(pages::login(Some("That is not the password.")))).into_response();
    }
    match sessions.begin() {
        // Only sent to us, and not readable for any script.
        Ok(token) => {
            let cookie = format!("{COOKIE}={token}; Path=/admin; HttpOnly; SameSite=Strict; Max-Age=43200");
            ([(header::SET_COOKIE, cookie)], Redirect::to("/admin")).into_response()
        }
        Err(e) => failed(&e),
    }
}

#[derive(Deserialize)]
struct Plain {
    form: String,
}

async fn log_out(State(site): State<Site>, headers: HeaderMap, Form(Plain { form }): Form<Plain>) -> Response {
    if let Err(r) = site.allowed(&headers, &form) {
        return *r;
    }
    if let Some(token) = token(&headers) {
        lock(&site.sessions).end(token);
    }
    Redirect::to("/admin/login").into_response()
}

async fn public(State(site): State<Site>, headers: HeaderMap) -> Response {
    match site.form(&headers) {
        Ok(form) => Html(pages::public(&form, &site.shared.config(), &lock(&site.findings), None)).into_response(),
        Err(r) => *r,
    }
}

#[derive(Deserialize)]
struct Public {
    form: String,
    name: String,
    nginx: String,
}

async fn save_public(State(site): State<Site>, headers: HeaderMap, Form(sent): Form<Public>) -> Response {
    let form = match site.allowed(&headers, &sent.form) {
        Ok(form) => form,
        Err(r) => return *r,
    };
    let saved = proxy::name(&sent.name).and_then(|name| {
        site.shared.change(|c| {
            let elsewhere = sent.nginx == "elsewhere";
            if c.name != name || c.elsewhere != elsewhere {
                c.tested.clear();
            }
            (c.name, c.elsewhere) = (name, elsewhere);
        })
    });
    match saved {
        Ok(()) => {
            lock(&site.findings).clear();
            Redirect::to("/admin/public").into_response()
        }
        Err(e) => {
            let page = pages::public(&form, &site.shared.config(), &[], Some(&format!("{e:#}")));
            (StatusCode::UNPROCESSABLE_ENTITY, Html(page)).into_response()
        }
    }
}

async fn nginx(State(site): State<Site>, headers: HeaderMap) -> Response {
    if let Err(r) = site.form(&headers) {
        return *r;
    }
    let config = site.shared.config();
    if config.name.is_empty() {
        return Redirect::to("/admin/public").into_response();
    }
    // The name was checked when it was saved.
    let file = format!("attachment; filename=\"{}.conf\"", config.name);
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8".to_owned()), (header::CONTENT_DISPOSITION, file)], proxy::nginx(&config))
        .into_response()
}

async fn test(State(site): State<Site>, headers: HeaderMap, Form(Plain { form }): Form<Plain>) -> Response {
    if let Err(r) = site.allowed(&headers, &form) {
        return *r;
    }
    let name = site.shared.config().name;
    let code = match login::token() {
        Ok(code) if !name.is_empty() => code,
        Ok(_) => return Redirect::to("/admin/public").into_response(),
        Err(e) => return failed(&e),
    };
    *lock(&site.code) = Some(code.clone());
    let found = tokio::task::spawn_blocking(move || proxy::test(&name, &code)).await.unwrap_or_default();
    *lock(&site.code) = None;
    let good = !found.is_empty() && found.iter().all(|f| f.result.is_ok());
    *lock(&site.findings) = found;
    let today = if good { jiff::ZonedDateTime::now().date().to_string() } else { String::new() };
    match site.shared.change(|c| c.tested = today) {
        Ok(()) => Redirect::to("/admin/public").into_response(),
        Err(e) => failed(&e),
    }
}

/// Answers only while a test runs, and only whoever knows its code.
async fn check(State(site): State<Site>, Path(code): Path<String>, headers: HeaderMap) -> Response {
    if lock(&site.code).as_ref() != Some(&code) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let encrypted = field(&headers, "x-forwarded-proto") == "https";
    let upgrade = field(&headers, header::UPGRADE).eq_ignore_ascii_case("websocket");
    Json(Echo { code, encrypted, forwarded: headers.contains_key(FORWARDED), upgrade }).into_response()
}
