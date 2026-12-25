//! The website: a JSON API over the house's items, places, devices, maintenance and
//! responsibilities, the page and its assets, printable QR codes. docs/API.md describes every
//! route.
//!
//! Who asks: the house's login at the reverse proxy (forward auth). The proxy passes the person
//! on as the neutral X-House-* headers after dropping a client's own copies, and proves it is
//! the proxy with the secret in X-HouseOps-Proxy-Secret (HOUSEOPS_PROXY_SECRET), compared in
//! constant time. The check is mxbot-common's (`mxbot_common::web::ForwardAuth`): the secret,
//! then the login, then `[web] allowed_groups`; `[web] admin_groups` make an admin. Everything
//! but the static assets needs it, the page included.
//!
//! Who they are in the house: the Matrix account the directory gives for their id (when it
//! names the same login and they are active), else their house account
//! (`@<login>:<the bot's server>`); people.rs. Writes need such an account (it is who the
//! history names) and the header `X-HouseOps: 1`, which a cross-site form cannot send.
//!
//! The building model is read from the configured path at the start and served only here, to
//! people signed in, without what residents need not see (`Places::model_for`).

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    net::SocketAddr,
    sync::{Arc, OnceLock},
};

use anyhow::{Context, Result};
use axum::{
    async_trait,
    extract::{DefaultBodyLimit, FromRequestParts, Path, RawQuery, State},
    http::{header, request::Parts, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use mxbot_common::{
    matrix_sdk::ruma::UserId,
    web::{
        self as forward_auth,
        lang::{self, Lang},
        site, Access, ForwardAuth, ProxySecret, Refusal, WebPerson,
    },
};
use serde_json::json;
use tracing::{error, info};

use crate::{config::WebConfig, domain::Problem, house::House};

mod api;
mod qr;

pub const PROXY_SECRET_HEADER: &str = "x-houseops-proxy-secret";
/// The environment variable with the proxy's secret.
pub const PROXY_SECRET_ENV: &str = "HOUSEOPS_PROXY_SECRET";
/// Sent by the page with every write (`X-HouseOps: 1`).
pub const WRITE_HEADER: &str = "x-houseops";

/// The page's policy: its own scripts, styles and pictures only (photos as blobs and data
/// URLs for previews), talking to this site only.
const PAGE_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
img-src 'self' data: blob:; connect-src 'self'; manifest-src 'self'; font-src 'self'; \
frame-ancestors 'none'; base-uri 'none'; form-action 'self'";
/// The API's: nothing at all.
const API_CSP: &str = "default-src 'none'; frame-ancestors 'none'; base-uri 'none'";

const INDEX: &str = include_str!("../assets/index.html");
const ICON: &str = include_str!("../assets/icon.svg");
const MANIFEST: &str = include_str!("../assets/manifest.webmanifest");

const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";

/// The page's scripts (modules importing each other by relative paths) and styles, under
/// `/s/<version>/<path>`. The version is a hash of them all: an update changes every address,
/// so a browser never mixes an old module with a new one.
macro_rules! page_assets {
    ($($path:literal => $type:expr),* $(,)?) => {
        &[$(($path, $type, include_str!(concat!("../assets/", $path)))),*]
    };
}
const ASSETS: &[(&str, &str, &str)] = page_assets![
    "css/base.css" => CSS,
    "css/plan.css" => CSS,
    "css/views.css" => CSS,
    "js/app.js" => JS,
    "js/api.js" => JS,
    "js/dom.js" => JS,
    "js/i18n.js" => JS,
    "js/strings.js" => JS,
    "js/store.js" => JS,
    "js/ui.js" => JS,
    "js/plan.js" => JS,
    "js/views/house.js" => JS,
    "js/views/floor.js" => JS,
    "js/views/room.js" => JS,
    "js/views/report.js" => JS,
    "js/views/item.js" => JS,
    "js/views/list.js" => JS,
    "js/views/maintenance.js" => JS,
    "js/views/admin.js" => JS,
    "js/views/me.js" => JS,
];
/// The editor's renderer, the same file the floor-plan editor uses (no building in it).
const PLAN_CORE: (&str, &str, &str) = (
    "plan-core.js",
    JS,
    include_str!("../plan-editor/plan-core.js"),
);

fn page_asset(path: &str) -> Option<(&'static str, &'static str)> {
    ASSETS
        .iter()
        .chain([&PLAN_CORE])
        .find(|(p, _, _)| *p == path)
        .map(|(_, t, body)| (*t, *body))
}

/// The assets' version: a hash of their contents.
pub fn assets_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        let mut h = DefaultHasher::new();
        for (path, _, body) in ASSETS.iter().chain([&PLAN_CORE]) {
            (path, body).hash(&mut h);
        }
        format!("{:012x}", h.finish() & 0xffff_ffff_ffff)
    })
}

/// The proxy's secret from the environment: required, at least 32 characters.
pub fn proxy_secret_from_env() -> Result<ProxySecret> {
    ProxySecret::new(
        PROXY_SECRET_HEADER,
        forward_auth::secret_from_env(PROXY_SECRET_ENV)?,
    )
}

/// How visitors are known.
pub enum Auth {
    /// The house's proxy (forward auth).
    Proxy(ForwardAuth),
    /// The local preview: everyone is this person.
    Preview(WebPerson),
}

pub struct Web {
    pub(crate) house: House,
    auth: Auth,
    public_url: String,
    /// The house bar's link home: (address, name).
    home: Option<(String, String)>,
}

pub type WebState = Arc<Web>;

impl Web {
    /// The website of `house` as `cfg` says; `server_name`: the bot's Matrix server, where
    /// the house accounts are.
    pub fn new(
        house: House,
        cfg: &WebConfig,
        secret: ProxySecret,
        server_name: &str,
    ) -> Result<Web> {
        let access = Access {
            allowed_groups: cfg.allowed_groups.clone(),
            admin_groups: cfg.admin_groups.clone(),
            guests: false,
        };
        let auth = ForwardAuth::new(secret, access, server_name)?;
        let public_url = cfg.public_url();
        Ok(Web {
            home: site::home_link(
                &public_url,
                cfg.home_url.as_deref(),
                cfg.home_name.as_deref(),
            ),
            house,
            auth: Auth::Proxy(auth),
            public_url,
        })
    }

    /// The local preview: `person` is everyone.
    pub fn preview(house: House, person: WebPerson, public_url: &str) -> Web {
        Web {
            house,
            auth: Auth::Preview(person),
            public_url: public_url.trim_end_matches('/').to_owned(),
            home: None,
        }
    }

    pub fn public_url(&self) -> &str {
        &self.public_url
    }

    fn is_preview(&self) -> bool {
        matches!(self.auth, Auth::Preview(_))
    }
}

pub fn router(web: WebState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/s/:version/*path", get(static_asset))
        .route("/icon.svg", get(|| async { asset("image/svg+xml", ICON) }))
        .route(
            "/manifest.webmanifest",
            get(|| async { asset("application/manifest+json", MANIFEST) }),
        )
        .route("/q/r/:room", get(qr::room_link))
        .route("/q/d/:device", get(qr::device_link))
        .route("/api/me", get(api::me))
        .route("/api/version", get(api::version))
        .route("/api/building", get(api::building))
        .route("/api/places", get(api::places))
        .route("/api/items", get(api::items).post(api::create_item))
        .route(
            "/api/items/:id",
            get(api::item)
                .patch(api::edit_item)
                .delete(api::delete_item),
        )
        .route("/api/items/:id/action", post(api::item_action))
        .route("/api/items/:id/comments", post(api::comment))
        .route("/api/items/:id/photos", post(api::add_photo))
        .route(
            "/api/items/:id/photos/:photo",
            axum::routing::delete(api::remove_photo),
        )
        .route("/api/photos/:photo", get(api::photo))
        .route("/api/devices", get(api::devices).post(api::add_device))
        .route(
            "/api/devices/:id",
            get(api::device)
                .patch(api::edit_device)
                .delete(api::retire_device),
        )
        .route("/api/plans", get(api::plans).post(api::add_plan))
        .route(
            "/api/plans/:id",
            axum::routing::patch(api::edit_plan).delete(api::stop_plan),
        )
        .route(
            "/api/responsibilities",
            get(api::responsibilities).post(api::add_responsibility),
        )
        .route(
            "/api/responsibilities/:id",
            axum::routing::delete(api::remove_responsibility),
        )
        .route("/api/journal", get(api::journal))
        .route("/api/people", get(api::people))
        .route("/api/groups", get(api::groups))
        .route(
            "/api/settings",
            get(api::settings).patch(api::edit_settings),
        )
        .route("/api/qr", get(qr::list))
        .route("/api/qr/room/:id", get(qr::room_svg))
        .route("/api/qr/device/:id", get(qr::device_svg))
        .fallback(|| async { ApiError::not_found("No such page.") })
        .layer(DefaultBodyLimit::max(
            crate::house::MAX_PHOTO_BYTES + 64 * 1024,
        ))
        .layer(axum::middleware::map_response(secure))
        .with_state(web)
}

/// Every answer without its own policy gets the API's (never cached, not indexed).
async fn secure(mut response: Response) -> Response {
    let headers = response.headers_mut();
    if !headers.contains_key(header::CONTENT_SECURITY_POLICY)
        && !headers.contains_key(header::CACHE_CONTROL)
    {
        site::page_headers(headers, API_CSP);
    }
    response
}

/// Serve the website on `bind` until the bot stops.
pub async fn serve(web: Web, bind: &str) -> Result<()> {
    let addr: SocketAddr = bind
        .parse()
        .with_context(|| format!("[web] bind_addr {bind:?}"))?;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("[web] binding {bind}"))?;
    info!(addr = %bind, url = %web.public_url, "Website listening");
    axum::serve(listener, router(Arc::new(web))).await?;
    Ok(())
}

/// A script or style of the page; any version gets the current one.
async fn static_asset(Path((_version, path)): Path<(String, String)>) -> Response {
    match page_asset(&path) {
        Some((content_type, body)) => asset(content_type, body),
        None => ApiError::not_found("No such file.").into_response(),
    }
}

fn asset(content_type: &'static str, body: &'static str) -> Response {
    let mut response = body.into_response();
    site::asset_headers(response.headers_mut(), content_type);
    response
}

/// What a browser that asked for a page reads instead, by the error's code. The English is the
/// API's.
const REFUSED: &lang::Texts = &[
    (
        "sign_in",
        "Melde dich mit deinem Login des Hauses an.",
        "Sign in with your house login.",
        "Увійди зі своїм обліковим записом будинку.",
    ),
    (
        "proxy",
        "Nur über die Website des Hauses.",
        "Only through the house's website.",
        "Лише через вебсайт будинку.",
    ),
    (
        "not_allowed",
        "Dein Login darf diese Website nicht benutzen.",
        "Your login may not use this website.",
        "Твоєму обліковому запису не дозволено користуватися цим вебсайтом.",
    ),
    (
        "no_building",
        "Vom Haus gibt es hier keinen Plan.",
        "There is no building model.",
        "Плану будинку тут немає.",
    ),
    (
        "no_place",
        "Diesen Ort gibt es im Haus nicht mehr.",
        "This place is not in the building any more.",
        "Цього місця в будинку вже немає.",
    ),
    (
        "no_device",
        "Dieses Gerät ist nicht mehr in Betrieb.",
        "This device is not in service any more.",
        "Цей пристрій уже не використовується.",
    ),
];

/// An error where a page was asked for: a sentence in the visitor's language.
fn refused(error: ApiError, headers: &HeaderMap, query: &RawQuery) -> Response {
    let lang = lang::pick(headers, query.0.as_deref(), Lang::De);
    let words = match error.code {
        Some(code) if REFUSED.iter().any(|(known, ..)| *known == code) => {
            lang::text(REFUSED, lang, code).to_owned()
        }
        _ => error.message,
    };
    let mut response = (error.status, words).into_response();
    site::page_headers(response.headers_mut(), API_CSP);
    response
}

/// The page, in the visitor's language (`<html lang>`); the house bar's link home in it.
async fn index(
    State(web): State<WebState>,
    who: Result<Who, ApiError>,
    headers: HeaderMap,
    query: RawQuery,
) -> Response {
    let who = match who {
        Ok(who) => who,
        Err(error) => return refused(error, &headers, &query),
    };
    let (home_url, home_name) = web.home.clone().unwrap_or_default();
    let page = INDEX
        .replace("{{lang}}", who.lang.code())
        .replace("{{v}}", assets_version())
        .replace("{{house}}", &html_escape(&web.house.config().name))
        .replace("{{home_url}}", &html_escape(&home_url))
        .replace("{{home_name}}", &html_escape(&home_name));
    let mut response = page.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    site::page_headers(headers, PAGE_CSP);
    response
}

fn html_escape(s: &str) -> String {
    mxbot_common::format::html_escape(s)
}

// ── Who asks ────────────────────────────────────────────────────────────────

/// Someone the proxy let through.
#[derive(Clone, Debug)]
pub struct Who {
    pub person: WebPerson,
    /// Their Matrix account in the house; `None`: they can look, not write.
    pub account: Option<String>,
    pub admin: bool,
    pub lang: Lang,
}

impl Who {
    /// Their account, for a write.
    fn writer(&self, headers: &HeaderMap) -> Result<&str, ApiError> {
        if headers.get(WRITE_HEADER).and_then(|v| v.to_str().ok()) != Some("1") {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "A write needs the header X-HouseOps: 1.",
            ));
        }
        self.account.as_deref().ok_or_else(|| {
            ApiError::new(
                StatusCode::FORBIDDEN,
                "Your login has no Matrix account in the house: you can look, not change.",
            )
            .code("no_account")
        })
    }

    /// Their account, for a write only admins may make.
    fn admin_writer(&self, headers: &HeaderMap) -> Result<&str, ApiError> {
        let account = self.writer(headers)?;
        self.must_be_admin()?;
        Ok(account)
    }

    fn must_be_admin(&self) -> Result<(), ApiError> {
        if self.admin {
            Ok(())
        } else {
            Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "Only the house's admins may do this.",
            )
            .code("admins_only"))
        }
    }
}

#[async_trait]
impl FromRequestParts<WebState> for Who {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        web: &WebState,
    ) -> Result<Self, Self::Rejection> {
        let lang = lang::pick(&parts.headers, parts.uri.query(), Lang::De);
        let person = match &web.auth {
            Auth::Preview(person) => person.clone(),
            Auth::Proxy(auth) => match auth.identify(&parts.headers) {
                Ok(forward_auth::Visitor::Person(person)) => person,
                // guests are off: no login is no visitor
                Ok(forward_auth::Visitor::Guest) | Err(Refusal::NoLogin) => {
                    return Err(ApiError::new(
                        StatusCode::UNAUTHORIZED,
                        "Sign in with your house login.",
                    )
                    .code("sign_in"))
                }
                Err(Refusal::Proxy) => {
                    return Err(ApiError::new(
                        StatusCode::FORBIDDEN,
                        "Only through the house's website.",
                    )
                    .code("proxy"))
                }
                Err(Refusal::NotAllowed) => {
                    return Err(ApiError::new(
                        StatusCode::FORBIDDEN,
                        "Your login may not use this website.",
                    )
                    .code("not_allowed"))
                }
            },
        };
        let account = web
            .house
            .people()
            .web_account(&person)
            .filter(|a| UserId::parse(a.as_str()).is_ok());
        Ok(Who {
            admin: person.admin_group,
            account,
            person,
            lang,
        })
    }
}

// ── Errors ──────────────────────────────────────────────────────────────────

/// An answer that is no success: `{"error": "…"}`, for what people can meet with a `code` that
/// never changes (crate::domain::Problem), and the candidates of an ambiguous place.
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
    pub code: Option<&'static str>,
    pub candidates: Vec<String>,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> ApiError {
        ApiError {
            status,
            message: message.into(),
            code: None,
            candidates: Vec::new(),
        }
    }

    pub fn code(mut self, code: &'static str) -> ApiError {
        self.code = Some(code);
        self
    }

    pub fn not_found(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, message)
    }

    pub fn bad(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, message)
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> ApiError {
        match e.downcast_ref::<Problem>() {
            Some(Problem::NotFound(code, m)) => ApiError::not_found(m.clone()).code(code),
            Some(Problem::Invalid(code, m)) => ApiError::bad(m.clone()).code(code),
            None => {
                error!("Website: {e:#}");
                ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong.")
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({ "error": self.message });
        if let Some(code) = self.code {
            body["code"] = json!(code);
        }
        if !self.candidates.is_empty() {
            body["candidates"] = json!(self.candidates);
        }
        (self.status, Json(body)).into_response()
    }
}

/// A JSON body that does not parse is a 400 with what was wrong.
pub struct Body<T>(pub T);

#[async_trait]
impl<T, S> axum::extract::FromRequest<S> for Body<T>
where
    T: serde::de::DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: axum::extract::Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(Body(value)),
            Err(rejection) => Err(ApiError::bad(rejection.body_text())),
        }
    }
}

/// `key=value` pairs of a query, decoded.
pub fn query_pairs(query: &RawQuery) -> Vec<(String, String)> {
    let Some(q) = query.0.as_deref() else {
        return Vec::new();
    };
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(k), decode(v))
        })
        .collect()
}

/// Percent-decoding (and `+` as a space) of a query part.
fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| (b as char).to_digit(16);
                match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(high), Some(low)) => {
                        out.push((high * 16 + low) as u8);
                        i += 2;
                    }
                    _ => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests;
