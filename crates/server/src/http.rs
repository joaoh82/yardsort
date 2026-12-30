//! The control service over HTTP. See [`remote_proto::account`] for the routes and messages.
//!
//! Two routes are for a browser, not an app: `/v1/login` and its callback answer with redirects,
//! and with a short plain-text page when there is nowhere to send the browser. So are the pages
//! under `/account/delete` ([`crate::delete_page`]), for deleting an account without an app.
//! Everything else is JSON, and a failure is a [`RemoteError`] with the HTTP status that matches
//! its code.
//!
//! Starting a sign-in, `/v1/token`, making a pairing offer, redeeming one and asking for a relay
//! ticket are limited per client address, across every instance ([`crate::limit`]). Behind a
//! proxy, the address is the one the proxy names in [`Options::client_ip_header`]; otherwise the
//! connection's own, which needs the router served with `into_make_service_with_connect_info`.
//! Submitting a notice, registering a push token and saying the phone is reachable are limited
//! per device, by a hash of its id, and so is every sync call ([`crate::sync`]). A sync push may be
//! up to [`MAX_SYNC_BODY`]; every other body, [`MAX_BODY`]. A request with no usable access token is limited by address.
//!
//! Nothing secret is logged: a request is logged by method, path and status, never its query
//! (where sign-in codes travel) or its headers (where access credentials do).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Extension, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use remote_proto::account::{LoginParams, TokenRequest};
use remote_proto::delete::DeleteRequest;
use remote_proto::export::ExportQuery;
use remote_proto::notify::{NoticeSubmission, NotificationPreferences, PushRegistration};
use remote_proto::pairing::{AccessRequest, GrantDecision, HostRegistration, PairingRequest};
use remote_proto::relay::{TicketRequest, MAX_MESSAGE};
use remote_proto::sync::{Cursor, PushRequest, SyncId, MAX_SYNC_BODY};
use remote_proto::{DeviceId, ErrorCode, GrantId, HostId, RemoteError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::limit::Limiter;
use crate::records::{Allowance, Records};
use crate::relay::{Instance, Ticketed};
use crate::{Caller, ControlService, LoginFinish};

/// The answer's header that has Fly.io's proxy send the request to another instance.
const FLY_REPLAY: &str = "fly-replay";

/// The largest request body accepted. The biggest real one, a sign-in redemption, is well under a
/// kilobyte.
pub const MAX_BODY: usize = 16 * 1024;

/// Sign-ins one address may start a minute, after a burst of as many.
pub const LOGINS_PER_MINUTE: u32 = 20;
/// Token requests one address may make a minute. A device refreshes every quarter hour, so this
/// leaves room for a few hundred devices behind one address.
pub const TOKENS_PER_MINUTE: u32 = 60;
/// Pairing offers one address may ask for a minute. A host makes one each time its person shows
/// a code.
pub const OFFERS_PER_MINUTE: u32 = 10;
/// Pairings one address may try a minute, right or wrong. An account's wrong codes are also
/// limited on their own (`MAX_OFFER_MISSES`), wherever they come from.
pub const PAIRINGS_PER_MINUTE: u32 = 10;
/// Requests for access without a code one device may make a minute: one for each computer on its
/// account, and again for those that have not answered.
pub const ACCESS_PER_MINUTE: u32 = 60;
/// Relay tickets one address may ask for a minute. A host asks for one each time it connects,
/// and a device each time it opens a host.
pub const TICKETS_PER_MINUTE: u32 = 60;
/// Notices, token registrations and reachable calls one device may make a minute.
pub const NOTICES_PER_MINUTE: u32 = 60;
/// Sync calls one host may make a minute, and pages of an export one device may ask for. A host
/// pushes after each change and pulls when told,
/// in batches; catching up after a long time offline is a few dozen pages.
pub const SYNC_PER_MINUTE: u32 = 120;
/// Account look-ups an operator's service may make a minute from one address: a billing service
/// catching up on a burst of webhooks, or reconciling every customer at start.
pub const OPERATOR_PER_MINUTE: u32 = 600;

pub struct Options {
    /// The header a trusted proxy puts the client's address in (`Fly-Client-IP` on Fly.io). Set
    /// it only behind such a proxy: anyone can send the header to a server that is not.
    pub client_ip_header: Option<HeaderName>,
    pub logins_per_minute: u32,
    pub tokens_per_minute: u32,
    pub offers_per_minute: u32,
    pub pairings_per_minute: u32,
    pub access_per_minute: u32,
    pub tickets_per_minute: u32,
    pub notices_per_minute: u32,
    pub sync_per_minute: u32,
    pub operator_per_minute: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            client_ip_header: None,
            logins_per_minute: LOGINS_PER_MINUTE,
            tokens_per_minute: TOKENS_PER_MINUTE,
            offers_per_minute: OFFERS_PER_MINUTE,
            pairings_per_minute: PAIRINGS_PER_MINUTE,
            access_per_minute: ACCESS_PER_MINUTE,
            tickets_per_minute: TICKETS_PER_MINUTE,
            notices_per_minute: NOTICES_PER_MINUTE,
            sync_per_minute: SYNC_PER_MINUTE,
            operator_per_minute: OPERATOR_PER_MINUTE,
        }
    }
}

pub(crate) type Service<R> = Arc<ControlService<R>>;

pub fn router<R: Records + Clone + 'static>(
    service: ControlService<R>,
    options: Options,
) -> Router {
    let service = Arc::new(service);
    let gate = |name, per_minute, answer, per_device| {
        Arc::new(Gate {
            name,
            per_minute,
            limiter: Limiter::per_minute(per_minute),
            service: Arc::clone(&service),
            client_ip_header: options.client_ip_header.clone(),
            answer,
            per_device,
        })
    };
    let logins = gate("logins", options.logins_per_minute, Answer::Page, false);
    let tokens = gate("tokens", options.tokens_per_minute, Answer::Json, false);
    // Deleting counts against the same as signing in: through a browser, or with a code.
    let pages = Arc::clone(&logins);
    let deletions = Arc::clone(&tokens);
    let offers = gate("offers", options.offers_per_minute, Answer::Json, false);
    let pairings = gate("pairings", options.pairings_per_minute, Answer::Json, false);
    let access = gate("access", options.access_per_minute, Answer::Json, true);
    let tickets = gate("tickets", options.tickets_per_minute, Answer::Json, false);
    let notices = gate("notices", options.notices_per_minute, Answer::Json, true);
    let sync = gate("sync", options.sync_per_minute, Answer::Json, true);
    let operator = gate("operator", options.operator_per_minute, Answer::Json, false);
    let synced = |route: axum::routing::MethodRouter<Service<R>>| {
        route.route_layer(middleware::from_fn_with_state(
            Arc::clone(&sync),
            limited::<R>,
        ))
    };
    crate::relay::start_rechecks(Arc::clone(&service));
    crate::limit::start_sweeping(Arc::downgrade(&service));
    crate::sync::start_pruning(Arc::downgrade(&service));
    crate::usage::start_flushing(Arc::downgrade(&service));
    crate::journal::start(Arc::downgrade(&service));
    let restoring = Arc::clone(&service);
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/v1/server", get(describe::<R>))
        .route(
            "/v1/operator/account",
            post(operator_account::<R>).route_layer(middleware::from_fn_with_state(
                operator.clone(),
                limited::<R>,
            )),
        )
        .route(
            "/v1/operator/deleted",
            get(operator_deleted::<R>)
                .route_layer(middleware::from_fn_with_state(operator, limited::<R>)),
        )
        .route(
            "/v1/login",
            get(login::<R>).route_layer(middleware::from_fn_with_state(logins, limited::<R>)),
        )
        .route("/v1/login/callback", get(callback::<R>))
        .route(
            "/v1/token",
            post(token::<R>).route_layer(middleware::from_fn_with_state(tokens, limited::<R>)),
        )
        .route("/v1/devices", get(devices::<R>))
        .route("/v1/devices/{id}/revoke", post(revoke::<R>))
        .route("/v1/hosts", get(hosts::<R>).post(register_host::<R>))
        .route(
            "/v1/hosts/{id}/offers",
            post(offer::<R>).route_layer(middleware::from_fn_with_state(offers, limited::<R>)),
        )
        .route("/v1/hosts/{id}/grants", get(host_grants::<R>))
        .route("/v1/hosts/{id}/remove", post(remove_host::<R>))
        .route(
            "/v1/hosts/{id}/access",
            post(ask_access::<R>).route_layer(middleware::from_fn_with_state(access, limited::<R>)),
        )
        .route(
            "/v1/pairings",
            post(pair::<R>).route_layer(middleware::from_fn_with_state(pairings, limited::<R>)),
        )
        .route("/v1/grants", get(device_grants::<R>))
        .route("/v1/grants/{id}", get(grant::<R>))
        .route("/v1/grants/{id}/approve", post(approve::<R>))
        .route("/v1/grants/{id}/deny", post(deny::<R>))
        .route("/v1/grants/{id}/revoke", post(revoke_grant::<R>))
        .route(
            "/v1/relay/tickets",
            post(ticket::<R>).route_layer(middleware::from_fn_with_state(tickets, limited::<R>)),
        )
        .route("/v1/relay", get(relay::<R>))
        .route(
            "/v1/notices",
            post(submit_notice::<R>).route_layer(middleware::from_fn_with_state(
                Arc::clone(&notices),
                limited::<R>,
            )),
        )
        .route(
            "/v1/notifications/token",
            post(save_push_token::<R>).route_layer(middleware::from_fn_with_state(
                Arc::clone(&notices),
                limited::<R>,
            )),
        )
        .route(
            "/v1/notifications/preferences",
            get(notification_preferences::<R>).post(set_notification_preferences::<R>),
        )
        .route(
            "/v1/notifications/reachable",
            post(mark_reachable::<R>)
                .route_layer(middleware::from_fn_with_state(notices, limited::<R>)),
        )
        .route("/v1/notifications/{id}", get(read_notice::<R>))
        .route(
            "/v1/sync/push",
            synced(post(sync_push::<R>)).route_layer(DefaultBodyLimit::max(MAX_SYNC_BODY)),
        )
        .route("/v1/sync/pull", synced(get(sync_pull::<R>)))
        .route("/v1/sync/snapshot", synced(get(sync_snapshot::<R>)))
        .route("/v1/account/export", synced(get(export::<R>)))
        .route(
            "/v1/account/delete",
            post(delete_account::<R>).route_layer(middleware::from_fn_with_state(
                Arc::clone(&deletions),
                limited::<R>,
            )),
        )
        .route(
            "/account/delete",
            get(crate::delete_page::intro::<R>).route_layer(middleware::from_fn_with_state(
                Arc::clone(&pages),
                limited::<R>,
            )),
        )
        .route(
            "/account/delete/start",
            get(crate::delete_page::start::<R>).route_layer(middleware::from_fn_with_state(
                Arc::clone(&pages),
                limited::<R>,
            )),
        )
        .route(
            "/account/delete/confirm",
            get(crate::delete_page::confirm::<R>)
                .post(crate::delete_page::delete::<R>)
                .route_layer(middleware::from_fn_with_state(
                    Arc::clone(&pages),
                    limited::<R>,
                )),
        )
        .route("/v1/sync/projects", synced(get(sync_projects::<R>)))
        .route("/v1/sync/projects/{id}/link", synced(post(sync_link::<R>)))
        .route(
            "/v1/sync/projects/{id}/unlink",
            synced(post(sync_unlink::<R>)),
        )
        .fallback(|| async { failure(RemoteError::not_found()) })
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn_with_state(restoring, behind::<R>))
        .layer(middleware::from_fn(guard))
        .with_state(service)
}

/// One rate limit: counted here, then in the records every instance shares ([`crate::limit`]).
struct Gate<R> {
    /// Its name in the records.
    name: &'static str,
    per_minute: u32,
    limiter: Limiter,
    service: Service<R>,
    client_ip_header: Option<HeaderName>,
    answer: Answer,
    /// Count the signed-in device, rather than the address the request came from.
    per_device: bool,
}

/// How a refusal is shown: as a page to a browser, or as JSON to an app.
enum Answer {
    Page,
    Json,
}

async fn limited<R: Records>(
    State(gate): State<Arc<Gate<R>>>,
    mut request: Request,
    next: Next,
) -> Response {
    // The bearer is copied out before any await. Holding a borrow of the request across one
    // makes this middleware's future unsendable, which axum refuses.
    let bearer = presented_bearer(&request);
    let fallback = client_address(&request, gate.client_ip_header.as_ref());
    let (address, known) = device_or_address(&gate, bearer.as_deref(), fallback).await;
    if let Some(caller) = known {
        // The three notice routes read this and skip a second authenticate of the same token.
        request.extensions_mut().insert(caller);
    }
    let records = &gate.service.records;
    let shared = match gate.limiter.check(address, Instant::now()) {
        Ok(()) => crate::limit::take_shared(records, gate.name, address, gate.per_minute).await,
        Err(wait) => Some(Allowance::Wait(wait)),
    };
    let wait = match shared {
        Some(Allowance::Wait(wait)) => wait,
        taken => {
            let response = next.run(request).await;
            // Sent on to the instance holding the link, which counts it: given back before the
            // proxy sends it there.
            if taken == Some(Allowance::Taken) && response.headers().contains_key(FLY_REPLAY) {
                crate::limit::return_shared(records, gate.name, address, gate.per_minute).await;
            }
            return response;
        }
    };
    let message = if gate.per_device {
        "Too many attempts from this device. Try again in a minute."
    } else {
        "Too many attempts from this address. Try again in a minute."
    };
    let mut response = match gate.answer {
        Answer::Page => page(StatusCode::TOO_MANY_REQUESTS, message),
        Answer::Json => failure(RemoteError::new(ErrorCode::RateLimited, message)),
    };
    let seconds = (wait.as_secs_f64().ceil() as u64).max(1).to_string();
    if let Ok(value) = HeaderValue::from_str(&seconds) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

/// The access token a request presents, owned so the request itself is not borrowed across an await.
fn presented_bearer(request: &Request) -> Option<String> {
    request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// The device, when this gate counts devices and the access token names one. Otherwise `fallback`.
/// A caller that authenticated is returned so the handler does not ask again.
async fn device_or_address<R: Records>(
    gate: &Gate<R>,
    bearer: Option<&str>,
    fallback: IpAddr,
) -> (IpAddr, Option<Caller>) {
    if !gate.per_device {
        return (fallback, None);
    }
    let Some(access) = bearer else {
        return (fallback, None);
    };
    match gate.service.authenticate(access, now_ms()).await {
        Ok(caller) => (device_address(&caller.device), Some(caller)),
        Err(_) => (fallback, None),
    }
}

/// A stable address for one device. The first 64 bits are its own, so it does not share a bucket
/// with another device the way an IPv6 /64 does.
fn device_address(device: &DeviceId) -> IpAddr {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(device.as_str().as_bytes());
    let word = |index: usize| u16::from_be_bytes([digest[index], digest[index + 1]]);
    IpAddr::V6(Ipv6Addr::new(
        word(0),
        word(2),
        word(4),
        word(6),
        0,
        0,
        0,
        0,
    ))
}

/// Who is asking: the trusted proxy's word, else the connection's address.
fn client_address(request: &Request, proxy_header: Option<&HeaderName>) -> IpAddr {
    proxy_header
        .and_then(|name| request.headers().get(name))
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.trim().parse().ok())
        .or_else(|| {
            request
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .map(|info| info.0.ip())
        })
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
}

/// Milliseconds since the Unix epoch, the protocol's clock.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

async fn describe<R: Records>(State(service): State<Service<R>>) -> Response {
    Json(service.describe()).into_response()
}

async fn login<R: Records>(
    State(service): State<Service<R>>,
    params: Result<Query<LoginParams>, QueryRejection>,
) -> Response {
    let Ok(Query(params)) = params else {
        return page(
            StatusCode::BAD_REQUEST,
            "This sign-in link is incomplete. Start again from the app.",
        );
    };
    match service.begin_login(&params, now_ms()).await {
        Ok(to) => Redirect::to(to.as_str()).into_response(),
        Err(error) => page(status(error.code), &error.message),
    }
}

#[derive(Deserialize)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

async fn callback<R: Records>(
    State(service): State<Service<R>>,
    query: Result<Query<Callback>, QueryRejection>,
) -> Response {
    let Ok(Query(answer)) = query else {
        return page(StatusCode::BAD_REQUEST, "This sign-in answer is malformed.");
    };
    let finish = service
        .finish_login(
            answer.code.as_deref(),
            answer.state.as_deref(),
            answer.error.as_deref(),
            now_ms(),
        )
        .await;
    match finish {
        LoginFinish::SignedIn(to) => Redirect::to(to.as_str()).into_response(),
        LoginFinish::Refused { to, why } => {
            tracing::info!(%why, "sign-in refused");
            Redirect::to(to.as_str()).into_response()
        }
        LoginFinish::Unknown(error) => page(status(error.code), &error.message),
    }
}

async fn token<R: Records + Clone + 'static>(
    State(service): State<Service<R>>,
    request: Result<Json<TokenRequest>, JsonRejection>,
) -> Response {
    let request = match request {
        Ok(Json(request)) => request,
        Err(rejection) => {
            let mut response = failure(RemoteError::new(
                ErrorCode::InvalidRequest,
                "The request is not a token request.",
            ));
            // Too large stays too large, rather than looking like any other malformed body.
            if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                *response.status_mut() = StatusCode::PAYLOAD_TOO_LARGE;
            }
            return response;
        }
    };
    match service.token(&request, now_ms()).await {
        Ok(credentials) => Json(credentials).into_response(),
        Err(error) => failure(error),
    }
}

async fn devices<R: Records>(State(service): State<Service<R>>, headers: HeaderMap) -> Response {
    let caller = match caller(&service, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    match service.devices(&caller).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(error),
    }
}

async fn revoke<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let caller = match caller(&service, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    let Ok(id) = DeviceId::new(id) else {
        return failure(RemoteError::not_found());
    };
    match service.revoke(&caller, &id, now_ms()).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error),
    }
}

async fn hosts<R: Records>(State(service): State<Service<R>>, headers: HeaderMap) -> Response {
    match caller(&service, &headers).await {
        Ok(caller) => answer(service.hosts(&caller).await),
        Err(error) => failure(error),
    }
}

async fn register_host<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    body: Result<Json<HostRegistration>, JsonRejection>,
) -> Response {
    let caller = match caller(&service, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    match body_of(body, "The request is not a host registration.") {
        Ok(registration) => answer(
            service
                .register_host(&caller, &registration, now_ms())
                .await,
        ),
        Err(refused) => refused.into_response(),
    }
}

async fn offer<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let (caller, host) = match host_call(&service, &headers, id).await {
        Ok(call) => call,
        Err(error) => return failure(error),
    };
    let stated = match stated_minor(&body) {
        Ok(stated) => stated,
        Err(error) => return failure(error),
    };
    answer(service.offer(&caller, &host, stated, now_ms()).await)
}

/// An empty body is a host that has not stated a protocol. A body is an [`OfferRequest`].
fn stated_minor(body: &[u8]) -> Result<Option<u16>, RemoteError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    let request: remote_proto::pairing::OfferRequest =
        serde_json::from_slice(body).map_err(|_| {
            RemoteError::new(
                ErrorCode::InvalidRequest,
                "The request is not a pairing offer.",
            )
        })?;
    Ok(crate::pairing::stated_minor(request.protocol))
}

async fn host_grants<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (caller, host) = match host_call(&service, &headers, id).await {
        Ok(call) => call,
        Err(error) => return failure(error),
    };
    answer(service.host_grants(&caller, &host, now_ms()).await)
}

async fn ask_access<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Result<Json<AccessRequest>, JsonRejection>,
) -> Response {
    let (caller, host) = match host_call(&service, &headers, id).await {
        Ok(call) => call,
        Err(error) => return failure(error),
    };
    match body_of(body, "The request is not a request for access.") {
        Ok(request) => answer(service.ask_access(&caller, &host, &request, now_ms()).await),
        Err(refused) => refused.into_response(),
    }
}

async fn remove_host<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (caller, host) = match host_call(&service, &headers, id).await {
        Ok(call) => call,
        Err(error) => return failure(error),
    };
    match service.remove_host(&caller, &host, now_ms()).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error),
    }
}

async fn pair<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    body: Result<Json<PairingRequest>, JsonRejection>,
) -> Response {
    let caller = match caller(&service, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    match body_of(body, "The request is not a pairing request.") {
        Ok(request) => answer(service.pair(&caller, &request, now_ms()).await),
        Err(refused) => refused.into_response(),
    }
}

async fn ticket<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    body: Result<Json<TicketRequest>, JsonRejection>,
) -> Response {
    let caller = match caller(&service, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    let request = match body_of(body, "The request is not a ticket request.") {
        Ok(request) => request,
        Err(refused) => return refused.into_response(),
    };
    let replayed = service.relay.routing().replayed(&headers);
    match service.ticket(&caller, &request, replayed, now_ms()).await {
        Ok(Ticketed::Here(ticket)) => Json(ticket).into_response(),
        Ok(Ticketed::Elsewhere(instance)) => replay_to(&instance),
        Err(error) => failure(error),
    }
}

#[derive(Deserialize)]
struct RelayQuery {
    route: Option<String>,
}

/// Send this request on to `instance`, through the proxy in front of every instance
/// ([`crate::relay::Routing::FlyReplay`]). If the instance cannot be reached, the proxy gives the request to
/// another, which answers it as best it can; a client that sees this answer itself has no such
/// proxy in front of the server.
fn replay_to(instance: &Instance) -> Response {
    let mut response = failure(RemoteError::new(
        ErrorCode::HostOffline,
        "That host is connected to another instance of this server, and nothing sent this \
         request there.",
    ));
    *response.status_mut() = StatusCode::CONFLICT;
    if let Ok(value) = HeaderValue::from_str(&format!("prefer_instance={instance}")) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(FLY_REPLAY), value);
    }
    response
}

/// The relay's WebSocket. Anyone may open one; what it may do is the ticket it presents first.
/// One that names another instance's route is sent there before it is upgraded.
async fn relay<R: Records + 'static>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    query: Result<Query<RelayQuery>, QueryRejection>,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let route = query.ok().and_then(|Query(q)| q.route);
    let replayed = service.relay.routing().replayed(&headers);
    match service.relay.socket_route(route.as_deref(), replayed) {
        Ok(None) => {}
        Ok(Some(instance)) => return replay_to(&instance),
        Err(error) => return failure(error),
    }
    let Ok(upgrade) = upgrade else {
        return failure(RemoteError::new(
            ErrorCode::InvalidRequest,
            "The relay speaks WebSocket only.",
        ));
    };
    upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| service.serve_socket(socket))
}

async fn device_grants<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
) -> Response {
    match caller(&service, &headers).await {
        Ok(caller) => answer(service.device_grants(&caller, now_ms()).await),
        Err(error) => failure(error),
    }
}

async fn grant<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (caller, id) = match grant_call(&service, &headers, id).await {
        Ok(call) => call,
        Err(error) => return failure(error),
    };
    answer(service.grant(&caller, &id, now_ms()).await)
}

async fn approve<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Result<Json<GrantDecision>, JsonRejection>,
) -> Response {
    let (caller, id) = match grant_call(&service, &headers, id).await {
        Ok(call) => call,
        Err(error) => return failure(error),
    };
    match body_of(body, "The request is not an approval.") {
        Ok(decision) => answer(
            service
                .decide(&caller, &id, Some(&decision), now_ms())
                .await,
        ),
        Err(refused) => refused.into_response(),
    }
}

async fn deny<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (caller, id) = match grant_call(&service, &headers, id).await {
        Ok(call) => call,
        Err(error) => return failure(error),
    };
    answer(service.decide(&caller, &id, None, now_ms()).await)
}

async fn revoke_grant<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let (caller, id) = match grant_call(&service, &headers, id).await {
        Ok(call) => call,
        Err(error) => return failure(error),
    };
    match service.revoke_grant(&caller, &id, now_ms()).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error),
    }
}

/// The caller, and the host its path names. A path that is not an id is `not_found`.
async fn host_call<R: Records>(
    service: &ControlService<R>,
    headers: &HeaderMap,
    id: String,
) -> Result<(Caller, HostId), RemoteError> {
    let caller = caller(service, headers).await?;
    let host = HostId::new(id).map_err(|_| RemoteError::not_found())?;
    Ok((caller, host))
}

/// The caller, and the grant its path names.
async fn grant_call<R: Records>(
    service: &ControlService<R>,
    headers: &HeaderMap,
    id: String,
) -> Result<(Caller, GrantId), RemoteError> {
    let caller = caller(service, headers).await?;
    let grant = GrantId::new(id).map_err(|_| RemoteError::not_found())?;
    Ok((caller, grant))
}

/// A JSON body, or the answer to one that is not what the route takes.
fn body_of<T: DeserializeOwned>(
    body: Result<Json<T>, JsonRejection>,
    not_it: &'static str,
) -> Result<T, NotTheBody> {
    body.map(|Json(body)| body).map_err(|rejection| NotTheBody {
        too_large: rejection.status() == StatusCode::PAYLOAD_TOO_LARGE,
        not_it,
    })
}

/// Why a body was refused: too large stays too large, rather than looking like any other
/// malformed body.
struct NotTheBody {
    too_large: bool,
    not_it: &'static str,
}

impl IntoResponse for NotTheBody {
    fn into_response(self) -> Response {
        let mut response = failure(RemoteError::new(ErrorCode::InvalidRequest, self.not_it));
        if self.too_large {
            *response.status_mut() = StatusCode::PAYLOAD_TOO_LARGE;
        }
        response
    }
}

fn answer<T: Serialize>(result: Result<T, RemoteError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => failure(error),
    }
}

async fn submit_notice<R: Records + Clone + 'static>(
    State(service): State<Service<R>>,
    known: Option<Extension<Caller>>,
    headers: HeaderMap,
    body: Result<Json<NoticeSubmission>, JsonRejection>,
) -> Response {
    let caller = match known {
        Some(Extension(caller)) => caller,
        None => match caller(&service, &headers).await {
            Ok(caller) => caller,
            Err(error) => return failure(error),
        },
    };
    let submission = match body_of(body, "That notice is not one Yardsort sends.") {
        Ok(submission) => submission,
        Err(error) => return error.into_response(),
    };
    answer(service.submit_notice(&caller, submission, now_ms()).await)
}

async fn save_push_token<R: Records>(
    State(service): State<Service<R>>,
    known: Option<Extension<Caller>>,
    headers: HeaderMap,
    body: Result<Json<PushRegistration>, JsonRejection>,
) -> Response {
    let caller = match known {
        Some(Extension(caller)) => caller,
        None => match caller(&service, &headers).await {
            Ok(caller) => caller,
            Err(error) => return failure(error),
        },
    };
    let registration = match body_of(body, "That push token cannot be used.") {
        Ok(registration) => registration,
        Err(error) => return error.into_response(),
    };
    match service
        .save_push_token(&caller, registration, now_ms())
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error),
    }
}

async fn notification_preferences<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
) -> Response {
    let caller = match caller(&service, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    answer(service.notification_preferences(&caller).await)
}

async fn set_notification_preferences<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    body: Result<Json<NotificationPreferences>, JsonRejection>,
) -> Response {
    let caller = match caller(&service, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    let preferences = match body_of(body, "Those notification settings are not usable.") {
        Ok(preferences) => preferences,
        Err(error) => return error.into_response(),
    };
    match service
        .set_notification_preferences(&caller, preferences)
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error),
    }
}

async fn mark_reachable<R: Records>(
    State(service): State<Service<R>>,
    known: Option<Extension<Caller>>,
    headers: HeaderMap,
) -> Response {
    let caller = match known {
        Some(Extension(caller)) => caller,
        None => match caller(&service, &headers).await {
            Ok(caller) => caller,
            Err(error) => return failure(error),
        },
    };
    answer(service.mark_reachable(&caller, now_ms()).await)
}

async fn read_notice<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let caller = match caller(&service, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    answer(service.read_notice(&caller, &id).await)
}

/// The caller a per-device gate already authenticated, or the one the request's token names.
async fn known_caller<R: Records>(
    service: &ControlService<R>,
    known: Option<Extension<Caller>>,
    headers: &HeaderMap,
) -> Result<Caller, RemoteError> {
    match known {
        Some(Extension(caller)) => Ok(caller),
        None => caller(service, headers).await,
    }
}

async fn sync_push<R: Records>(
    State(service): State<Service<R>>,
    known: Option<Extension<Caller>>,
    headers: HeaderMap,
    body: Result<Json<PushRequest>, JsonRejection>,
) -> Response {
    let caller = match known_caller(&service, known, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    let request = match body_of(body, "The request is not a sync push.") {
        Ok(request) => request,
        Err(error) => return error.into_response(),
    };
    answer(service.sync_push(&caller, request).await)
}

#[derive(Deserialize)]
struct PullQuery {
    after: Option<Cursor>,
}

async fn sync_pull<R: Records>(
    State(service): State<Service<R>>,
    known: Option<Extension<Caller>>,
    headers: HeaderMap,
    query: Result<Query<PullQuery>, QueryRejection>,
) -> Response {
    let caller = match known_caller(&service, known, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    let Ok(Query(query)) = query else {
        return failure(RemoteError::new(
            ErrorCode::InvalidRequest,
            "A pull names the cursor to start after.",
        ));
    };
    answer(service.sync_pull(&caller, query.after.unwrap_or(0)).await)
}

async fn delete_account<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    body: Result<Json<DeleteRequest>, JsonRejection>,
) -> Response {
    let caller = match caller(&service, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    let request = match body_of(body, "The request is not a deletion request.") {
        Ok(request) => request,
        Err(not) => return not.into_response(),
    };
    answer(service.delete_account(&caller, &request, now_ms()).await)
}

/// What an operator's service asks `POST /v1/operator/account`: a person, by their subject at this
/// server's identity provider.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OperatorAccountRequest {
    subject: String,
    /// Make the account if the person has none. Only for a person signing in to the operator's
    /// page right now, as signing in to an app would make it; a webhook or a reconcile must not,
    /// or a person who deleted their account would get one back.
    #[serde(default)]
    create: bool,
}

/// The server's own id for that person's account.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OperatorAccount {
    account: String,
}

async fn operator_account<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    body: Result<Json<OperatorAccountRequest>, JsonRejection>,
) -> Response {
    let presented = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim);
    // The token first, so a caller without it learns nothing from how the body is read.
    if let Err(error) = service.operator(presented) {
        return failure(error);
    }
    let request = match body_of(body, "The request names no subject.") {
        Ok(request) => request,
        Err(not) => return not.into_response(),
    };
    answer(
        service
            .operator_account(&request.subject, request.create, now_ms())
            .await
            .map(|account| OperatorAccount { account: account.0 }),
    )
}

/// `GET /v1/operator/deleted?after=<cursor>`: what an operator's service asks to learn of
/// deleted accounts ([`ControlService::operator_deleted`]).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OperatorDeletedQuery {
    after: Option<String>,
}

async fn operator_deleted<R: Records>(
    State(service): State<Service<R>>,
    headers: HeaderMap,
    query: Result<Query<OperatorDeletedQuery>, QueryRejection>,
) -> Response {
    let presented = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim);
    // The token first, as for the account look-up.
    if let Err(error) = service.operator(presented) {
        return failure(error);
    }
    let Ok(Query(query)) = query else {
        return failure(RemoteError::new(
            ErrorCode::InvalidRequest,
            "Ask with at most `after`, a cursor this answered.",
        ));
    };
    answer(
        service
            .operator_deleted(query.after.as_deref(), now_ms())
            .await,
    )
}

async fn export<R: Records>(
    State(service): State<Service<R>>,
    known: Option<Extension<Caller>>,
    headers: HeaderMap,
    query: Result<Query<ExportQuery>, QueryRejection>,
) -> Response {
    let caller = match known_caller(&service, known, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    let after = query
        .ok()
        .map(|Query(q)| q.after.map(SyncId::new).transpose());
    let Some(Ok(after)) = after else {
        return failure(RemoteError::new(
            ErrorCode::InvalidRequest,
            "An export's next page starts after a record's sync id.",
        ));
    };
    answer(service.export(&caller, after, now_ms()).await)
}

#[derive(Deserialize)]
struct SnapshotQuery {
    project: Option<String>,
    after: Option<String>,
}

async fn sync_snapshot<R: Records>(
    State(service): State<Service<R>>,
    known: Option<Extension<Caller>>,
    headers: HeaderMap,
    query: Result<Query<SnapshotQuery>, QueryRejection>,
) -> Response {
    let caller = match known_caller(&service, known, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    let not_it = || {
        failure(RemoteError::new(
            ErrorCode::InvalidRequest,
            "A snapshot names a project and a record by their sync ids.",
        ))
    };
    let Ok(Query(query)) = query else {
        return not_it();
    };
    let (Ok(project), Ok(after)) = (
        query.project.map(SyncId::new).transpose(),
        query.after.map(SyncId::new).transpose(),
    ) else {
        return not_it();
    };
    answer(service.sync_snapshot(&caller, project, after).await)
}

async fn sync_projects<R: Records>(
    State(service): State<Service<R>>,
    known: Option<Extension<Caller>>,
    headers: HeaderMap,
) -> Response {
    let caller = match known_caller(&service, known, &headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    answer(service.sync_projects(&caller).await)
}

async fn sync_link<R: Records>(
    State(service): State<Service<R>>,
    known: Option<Extension<Caller>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    linking(&service, known, &headers, &id, true).await
}

async fn sync_unlink<R: Records>(
    State(service): State<Service<R>>,
    known: Option<Extension<Caller>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    linking(&service, known, &headers, &id, false).await
}

async fn linking<R: Records>(
    service: &ControlService<R>,
    known: Option<Extension<Caller>>,
    headers: &HeaderMap,
    id: &str,
    linked: bool,
) -> Response {
    let caller = match known_caller(service, known, headers).await {
        Ok(caller) => caller,
        Err(error) => return failure(error),
    };
    let Ok(project) = SyncId::new(id) else {
        return failure(RemoteError::not_found());
    };
    match service.sync_link(&caller, &project, linked).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error),
    }
}

/// The device behind `Authorization: Bearer …`.
async fn caller<R: Records>(
    service: &ControlService<R>,
    headers: &HeaderMap,
) -> Result<Caller, RemoteError> {
    let access = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or_else(|| RemoteError::new(ErrorCode::Unauthenticated, "Sign in first."))?;
    service.authenticate(access.trim(), now_ms()).await
}

fn status(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::Unauthenticated => StatusCode::UNAUTHORIZED,
        ErrorCode::Forbidden => StatusCode::FORBIDDEN,
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::InvalidRequest | ErrorCode::ProtocolIncompatible => StatusCode::BAD_REQUEST,
        ErrorCode::Unsupported => StatusCode::NOT_IMPLEMENTED,
        ErrorCode::HostOffline => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::ControlConflict
        | ErrorCode::LeaseLost
        | ErrorCode::SessionEnded
        | ErrorCode::UncommittedWork
        | ErrorCode::Stale => StatusCode::CONFLICT,
        ErrorCode::ResnapshotRequired | ErrorCode::CursorExpired => StatusCode::GONE,
        ErrorCode::Internal | ErrorCode::Unknown => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn failure(error: RemoteError) -> Response {
    let mut response = (status(error.code), Json(&error)).into_response();
    if error.code == ErrorCode::Unauthenticated {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    }
    response
}

/// A page for a browser that has nowhere else to go.
fn page(status: StatusCode, message: &str) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!("{message}\n\nYou can close this window.\n"),
    )
        .into_response()
}

/// Every request, `/health` included, while the records are found behind the journal: they were
/// restored from a backup, and serving them could let a revoked device back in or show a deleted
/// account. Refused until `yardsort-server reconcile` has replayed it (`crate::journal`).
async fn behind<R: Records>(
    State(service): State<Service<R>>,
    request: Request,
    next: Next,
) -> Response {
    if !service.journal.behind() {
        return next.run(request).await;
    }
    let mut error = RemoteError::new(
        ErrorCode::Internal,
        "This server's records are being brought up to date after a restore. Try again in a few \
         minutes.",
    );
    error.retryable = true;
    let mut response = (StatusCode::SERVICE_UNAVAILABLE, Json(&error)).into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
    response
}

/// On every response: nothing is cached (credentials and codes pass through here), and a page the
/// browser lands on sends no `Referer` onward. Then one log line, without the query.
async fn guard(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    tracing::info!(
        %method,
        path = %logged_path(&path),
        status = response.status().as_u16(),
        ms = started.elapsed().as_millis() as u64,
    );
    response
}

/// A path as logged: bounded, since anyone can send any path.
fn logged_path(path: &str) -> &str {
    match path.char_indices().nth(128) {
        Some((at, _)) => &path[..at],
        None => path,
    }
}
