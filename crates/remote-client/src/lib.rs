//! A device's side of the Yardsort server's HTTP API ([`remote_proto::account`],
//! [`remote_proto::pairing`], and a host's [`remote_proto::sync`]).
//!
//! **Signing in** goes through the system browser and comes back to a listener on this machine's
//! loopback address, on whichever port was free ([`SignIn`]). The browser never carries a
//! credential: it brings back a one-time code that is worth nothing without the verifier this
//! process kept.
//!
//! **Credentials** are handed to the caller and never kept here. The refresh credential is the one
//! that matters: each works once, and presenting a spent one signs the device out, so a caller
//! must keep each new one ([`Session::access`] says how).
//!
//! **The relay** ([`Client::open_relay`]) is a WebSocket opened with a single-use ticket, for a
//! host's own link or a device's way to a host.
//!
//! Only HTTPS servers are spoken to, apart from a server on a loopback address written as one
//! (`http://127.0.0.1:8787`), which is how a development server runs. Certificates are checked
//! against the operating system's roots; there is no switch to skip that.

use std::time::{Duration, SystemTime};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use remote_proto::account::{
    Credentials, DevicePage, NewDevice, Secret, ServerDescription, TokenRequest, CHALLENGE_METHOD,
};
use remote_proto::pairing::{
    AccessRequest, GrantDecision, GrantPage, GrantSummary, HostPage, HostRegistration, HostSummary,
    Offer, PairingRequest,
};
use remote_proto::{DeviceId, ErrorCode, GrantId, HostId, RemoteError};
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

pub mod channel;
mod relay;
pub use channel::{Channel, ChannelEnd, ChannelError};
pub use relay::{Incoming, LinkReader, LinkWriter, RelayLink};

/// How long one request may take.
const TIMEOUT: Duration = Duration::from_secs(30);
/// How long a refresh may take. The server takes the same refresh credential once more within 30
/// seconds, for an answer lost on the way, and after that signs the device out as one whose
/// credential was copied: given up on early enough, the next try is still in time.
const REFRESH_TIMEOUT: Duration = Duration::from_secs(12);
/// How long reaching the server may take, of that. A computer that just woke, or changed network,
/// has a try or two that go nowhere, and each one that waits is time it cannot be reached.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a connection is kept for the next request. Short: one that died without a word, as in
/// a sleep, looks as good as any until a request on it runs out its [`TIMEOUT`].
const KEEP_IDLE: Duration = Duration::from_secs(15);
/// How long a person has to sign in at the provider. The server keeps a sign-in for ten minutes.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(600);
/// An access credential is refreshed this long before it would lapse.
const REFRESH_MARGIN_MS: u64 = 60_000;
/// How long a connection to the loopback listener has to send its request. Connections are
/// served one at a time, so one that sends nothing must not hold up the browser's.
const RETURN_READ_TIMEOUT: Duration = Duration::from_secs(5);
/// How many times a page of an export is asked for again after the server's rate limit, and the
/// first wait before it; each wait is twice the one before. The pages already read are kept.
const EXPORT_RETRIES: u32 = 6;
const EXPORT_BACKOFF: Duration = Duration::from_millis(500);

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The server refused, with its reason.
    #[error("{0}")]
    Remote(RemoteError),
    #[error("Could not reach the server: {0}")]
    Unreachable(String),
    /// The server answered something this build does not understand.
    #[error("The server's answer was not understood: {0}")]
    Unexpected(String),
    #[error("{0}")]
    Invalid(String),
    #[error("The sign-in did not come back in time. Start again.")]
    TimedOut,
    /// The server issued a new refresh credential and the caller could not keep it. The session
    /// still holds it, so it works until this process ends.
    #[error("The new sign-in could not be kept: {0}")]
    NotKept(String),
}

impl ClientError {
    /// Whether the server said this device's account was deleted.
    pub fn account_deleted(&self) -> bool {
        matches!(self, Self::Remote(e) if e.reason == Some(remote_proto::ErrorReason::AccountDeleted))
    }

    /// The server's reason, when it gave one.
    pub fn code(&self) -> Option<ErrorCode> {
        match self {
            Self::Remote(error) => Some(error.code),
            _ => None,
        }
    }
}

pub type Result<T> = std::result::Result<T, ClientError>;

/// One server, as a device speaks to it.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    /// Ends in `/`, so paths join onto it.
    base: Url,
}

impl Client {
    /// A client of the server at `address`: `https://remote.example.com`, or a loopback address
    /// for a development server.
    pub fn new(address: &str) -> Result<Self> {
        let mut base = Url::parse(address.trim())
            .map_err(|e| ClientError::Invalid(format!("{address:?} is not an address: {e}")))?;
        if !secure_enough(&base) {
            return Err(ClientError::Invalid(
                "A server's address starts with https:// (plain http only on 127.0.0.1 or [::1])."
                    .into(),
            ));
        }
        if base.query().is_some() || base.fragment().is_some() || !base.username().is_empty() {
            return Err(ClientError::Invalid(
                "A server's address has no query, fragment or user name.".into(),
            ));
        }
        if !base.path().ends_with('/') {
            base.set_path(&format!("{}/", base.path()));
        }
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .pool_idle_timeout(KEEP_IDLE)
            .user_agent(concat!("Yardsort/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| ClientError::Invalid(chain(&e)))?;
        Ok(Self { http, base })
    }

    /// The server's address, as given, ending in `/`.
    pub fn address(&self) -> &Url {
        &self.base
    }

    /// `GET /v1/server`.
    pub async fn describe(&self) -> Result<ServerDescription> {
        self.send(self.http.get(self.url("v1/server")?)).await
    }

    /// Start signing in: listen on a free loopback port, and make the address to open in the
    /// browser. [`SignIn::finish`] waits for it to come back.
    pub async fn begin_sign_in(&self) -> Result<SignIn> {
        self.begin(None).await
    }

    /// Start signing in again to confirm deleting the account: the provider is asked to have the
    /// person sign in whatever session it has, and the code that comes back is good for
    /// [`SignIn::delete_account`] alone.
    pub async fn begin_confirm(&self) -> Result<SignIn> {
        self.begin(Some("confirm")).await
    }

    async fn begin(&self, purpose: Option<&str>) -> Result<SignIn> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| ClientError::Invalid(format!("listening for the sign-in: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| ClientError::Invalid(e.to_string()))?
            .port();
        let verifier = random();
        let mut url = self.url("v1/login")?;
        url.query_pairs_mut()
            .append_pair("challenge", &s256(&verifier))
            .append_pair("challengeMethod", CHALLENGE_METHOD)
            .append_pair("redirect", &format!("http://127.0.0.1:{port}/signed-in"));
        if let Some(purpose) = purpose {
            url.query_pairs_mut().append_pair("purpose", purpose);
        }
        Ok(SignIn {
            url,
            listener,
            verifier: Secret::new(verifier),
        })
    }

    /// `POST /v1/token` with a refresh credential. The answer's refresh credential replaces it.
    pub async fn refresh(&self, refresh: &Secret) -> Result<Credentials> {
        let request = TokenRequest::Refresh {
            refresh: refresh.clone(),
        };
        self.send(
            self.http
                .post(self.url("v1/token")?)
                .timeout(REFRESH_TIMEOUT)
                .json(&request),
        )
        .await
    }

    /// `GET /v1/devices`.
    pub async fn devices(&self, access: &Secret) -> Result<DevicePage> {
        self.send(self.authed(self.http.get(self.url("v1/devices")?), access))
            .await
    }

    /// `POST /v1/devices/{device}/revoke`.
    pub async fn revoke_device(&self, access: &Secret, device: &DeviceId) -> Result<()> {
        let url = self.url(&format!("v1/devices/{device}/revoke"))?;
        self.send_empty(self.authed(self.http.post(url), access))
            .await
    }

    /// `POST /v1/notices`: one activity notice for the phones on this account.
    pub async fn submit_notice(
        &self,
        access: &Secret,
        notice: &remote_proto::notify::NoticeSubmission,
    ) -> Result<remote_proto::notify::NoticeReceipt> {
        let request = self.http.post(self.url("v1/notices")?).json(notice);
        self.send(self.authed(request, access)).await
    }

    /// `POST /v1/hosts`.
    pub async fn register_host(
        &self,
        access: &Secret,
        registration: &HostRegistration,
    ) -> Result<HostSummary> {
        let request = self.http.post(self.url("v1/hosts")?).json(registration);
        self.send(self.authed(request, access)).await
    }

    /// `GET /v1/hosts`.
    pub async fn hosts(&self, access: &Secret) -> Result<HostPage> {
        self.send(self.authed(self.http.get(self.url("v1/hosts")?), access))
            .await
    }

    /// `POST /v1/hosts/{host}/offers`. The body states the protocol this host speaks.
    pub async fn offer(&self, access: &Secret, host: &HostId) -> Result<Offer> {
        let url = self.url(&format!("v1/hosts/{host}/offers"))?;
        let body = remote_proto::pairing::OfferRequest {
            protocol: Some(remote_proto::ProtocolVersion::CURRENT),
        };
        let request = self.http.post(url).json(&body);
        self.send(self.authed(request, access)).await
    }

    /// `GET /v1/hosts/{host}/grants`.
    pub async fn host_grants(&self, access: &Secret, host: &HostId) -> Result<GrantPage> {
        let url = self.url(&format!("v1/hosts/{host}/grants"))?;
        self.send(self.authed(self.http.get(url), access)).await
    }

    /// `POST /v1/hosts/{host}/remove`.
    pub async fn remove_host(&self, access: &Secret, host: &HostId) -> Result<()> {
        let url = self.url(&format!("v1/hosts/{host}/remove"))?;
        self.send_empty(self.authed(self.http.post(url), access))
            .await
    }

    /// `POST /v1/grants/{grant}/approve` with a decision, `…/deny` without one.
    pub async fn decide(
        &self,
        access: &Secret,
        grant: &GrantId,
        decision: Option<&GrantDecision>,
    ) -> Result<GrantSummary> {
        let request = match decision {
            Some(decision) => self
                .http
                .post(self.url(&format!("v1/grants/{grant}/approve"))?)
                .json(decision),
            None => self
                .http
                .post(self.url(&format!("v1/grants/{grant}/deny"))?),
        };
        self.send(self.authed(request, access)).await
    }

    /// `POST /v1/pairings`.
    pub async fn pair(&self, access: &Secret, request: &PairingRequest) -> Result<GrantSummary> {
        let request = self.http.post(self.url("v1/pairings")?).json(request);
        self.send(self.authed(request, access)).await
    }

    /// `POST /v1/hosts/{host}/access`: ask a host of this account for access, with no code.
    pub async fn ask_access(
        &self,
        access: &Secret,
        host: &HostId,
        request: &AccessRequest,
    ) -> Result<GrantSummary> {
        let url = self.url(&format!("v1/hosts/{host}/access"))?;
        self.send(self.authed(self.http.post(url).json(request), access))
            .await
    }

    /// `GET /v1/grants/{grant}`.
    pub async fn grant(&self, access: &Secret, grant: &GrantId) -> Result<GrantSummary> {
        let url = self.url(&format!("v1/grants/{grant}"))?;
        self.send(self.authed(self.http.get(url), access)).await
    }

    /// `GET /v1/grants`.
    pub async fn grants(&self, access: &Secret) -> Result<GrantPage> {
        self.send(self.authed(self.http.get(self.url("v1/grants")?), access))
            .await
    }

    /// `POST /v1/grants/{grant}/revoke`.
    pub async fn revoke_grant(&self, access: &Secret, grant: &GrantId) -> Result<()> {
        let url = self.url(&format!("v1/grants/{grant}/revoke"))?;
        self.send_empty(self.authed(self.http.post(url), access))
            .await
    }

    /// `POST /v1/sync/push`: a host's ops, answered one by one.
    pub async fn sync_push(
        &self,
        access: &Secret,
        push: &remote_proto::sync::PushRequest,
    ) -> Result<remote_proto::sync::PushReply> {
        let request = self.http.post(self.url("v1/sync/push")?).json(push);
        self.send(self.authed(request, access)).await
    }

    /// `GET /v1/sync/pull?after=`: what changed in the linked projects after `after`.
    pub async fn sync_pull(
        &self,
        access: &Secret,
        after: remote_proto::sync::Cursor,
    ) -> Result<remote_proto::sync::SyncPage> {
        let mut url = self.url("v1/sync/pull")?;
        url.query_pairs_mut()
            .append_pair("after", &after.to_string());
        self.send(self.authed(self.http.get(url), access)).await
    }

    /// `GET /v1/sync/snapshot`: a page of one linked project's records, or of all of them, by id.
    pub async fn sync_snapshot(
        &self,
        access: &Secret,
        project: Option<&remote_proto::sync::SyncId>,
        after: Option<&remote_proto::sync::SyncId>,
    ) -> Result<remote_proto::sync::SnapshotPage> {
        let mut url = self.url("v1/sync/snapshot")?;
        {
            let mut query = url.query_pairs_mut();
            if let Some(project) = project {
                query.append_pair("project", project.as_str());
            }
            if let Some(after) = after {
                query.append_pair("after", after.as_str());
            }
        }
        self.send(self.authed(self.http.get(url), access)).await
    }

    /// `GET /v1/account/export`: one page of the account's export, the first without `after`.
    pub async fn export_page(
        &self,
        access: &Secret,
        after: Option<&remote_proto::sync::SyncId>,
    ) -> Result<remote_proto::export::ExportPage> {
        let mut url = self.url("v1/account/export")?;
        if let Some(after) = after {
            url.query_pairs_mut().append_pair("after", after.as_str());
        }
        self.send(self.authed(self.http.get(url), access)).await
    }

    /// The whole of the account's export, every page put together, as the file a person keeps.
    /// A server too old to export answers `not_found`.
    pub async fn export(
        &self,
        access: &Secret,
        exported_at: i64,
    ) -> Result<remote_proto::export::AccountExport> {
        let server = self.describe().await?;
        let first = self.export_page_patiently(access, None).await?;
        let account = first.account.ok_or_else(|| {
            ClientError::Unexpected("the export's first page had no account".into())
        })?;
        let mut records = first.records;
        let mut next = first.next;
        while let Some(after) = next {
            let page = self.export_page_patiently(access, Some(&after)).await?;
            // Pages go by id: one that does not move on would never end.
            if page.records.first().is_none_or(|r| r.id <= after) {
                return Err(ClientError::Unexpected(
                    "the export's pages did not move on".into(),
                ));
            }
            records.extend(page.records);
            next = page.next;
        }
        Ok(remote_proto::export::AccountExport {
            format: remote_proto::export::EXPORT_FORMAT,
            server: server.server,
            server_name: server.name,
            exported_at,
            account,
            records,
        })
    }

    /// A page of the export, asked for again after a wait while the server says it is asked too
    /// often: its limit is shared with sync, and a large account has many pages.
    async fn export_page_patiently(
        &self,
        access: &Secret,
        after: Option<&remote_proto::sync::SyncId>,
    ) -> Result<remote_proto::export::ExportPage> {
        let mut wait = EXPORT_BACKOFF;
        for _ in 0..EXPORT_RETRIES {
            match self.export_page(access, after).await {
                Err(error) if error.code() == Some(ErrorCode::RateLimited) => {
                    tokio::time::sleep(wait).await;
                    wait *= 2;
                }
                answer => return answer,
            }
        }
        self.export_page(access, after).await
    }

    /// `GET /v1/sync/projects`: the account's synced projects, to link one.
    pub async fn sync_projects(&self, access: &Secret) -> Result<remote_proto::sync::SyncProjects> {
        self.send(self.authed(self.http.get(self.url("v1/sync/projects")?), access))
            .await
    }

    /// `POST /v1/sync/projects/{project}/link`, or `…/unlink`.
    pub async fn sync_link(
        &self,
        access: &Secret,
        project: &remote_proto::sync::SyncId,
        linked: bool,
    ) -> Result<()> {
        let verb = if linked { "link" } else { "unlink" };
        let url = self.url(&format!("v1/sync/projects/{project}/{verb}"))?;
        self.send_empty(self.authed(self.http.post(url), access))
            .await
    }

    fn url(&self, path: &str) -> Result<Url> {
        self.base
            .join(path)
            .map_err(|e| ClientError::Invalid(e.to_string()))
    }

    fn authed(&self, request: reqwest::RequestBuilder, access: &Secret) -> reqwest::RequestBuilder {
        request.bearer_auth(access.expose())
    }

    async fn send<T: DeserializeOwned>(&self, request: reqwest::RequestBuilder) -> Result<T> {
        let response = self.answer(request).await?;
        response
            .json()
            .await
            .map_err(|e| ClientError::Unexpected(chain(&e)))
    }

    async fn send_empty(&self, request: reqwest::RequestBuilder) -> Result<()> {
        self.answer(request).await.map(drop)
    }

    /// The response, if it is a success; the server's error otherwise.
    async fn answer(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let response = request
            .send()
            .await
            .map_err(|e| ClientError::Unreachable(chain(&e)))?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        match response.json::<RemoteError>().await {
            Ok(error) => Err(ClientError::Remote(error)),
            Err(_) => Err(ClientError::Unexpected(format!("HTTP {status}"))),
        }
    }
}

/// A sign-in under way: open [`SignIn::url`] in the browser, then [`SignIn::finish`].
pub struct SignIn {
    url: Url,
    listener: TcpListener,
    verifier: Secret,
}

impl SignIn {
    /// Where to send the browser. It holds no secret: the challenge is a hash.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// The loopback address the browser comes back to.
    pub fn redirect_port(&self) -> u16 {
        self.listener.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    /// Wait for the browser to come back, then redeem its code as `device`.
    pub async fn finish(
        self,
        client: &Client,
        device: NewDevice,
        timeout: Duration,
    ) -> Result<Credentials> {
        let code = self.returned(timeout).await?;
        self.redeem(client, device, code).await
    }

    /// Wait for the browser to come back to the loopback address, and take its code.
    pub async fn returned(&self, timeout: Duration) -> Result<String> {
        tokio::time::timeout(timeout, returned(&self.listener, RETURN_READ_TIMEOUT))
            .await
            .map_err(|_| ClientError::TimedOut)?
    }

    /// The code in the address the browser was sent back to, copied out of its address bar: for a
    /// computer with no browser, signed in from another one, where that address went nowhere. Only
    /// this sign-in's own loopback address is taken. The code is worth nothing without this
    /// sign-in's verifier, which never leaves the process.
    pub fn pasted(&self, address: &str) -> Result<String> {
        let not_it = || {
            ClientError::Invalid(format!(
                "That is not the address this sign-in waits for. Copy the whole address the \
                 browser shows once signed in: it starts http://127.0.0.1:{}/signed-in?",
                self.redirect_port()
            ))
        };
        let url = Url::parse(address.trim()).map_err(|_| not_it())?;
        let ours = url.scheme() == "http"
            && url.host() == Some(url::Host::Ipv4(std::net::Ipv4Addr::LOCALHOST))
            && url.port() == Some(self.redirect_port())
            && url.path() == "/signed-in";
        if !ours {
            return Err(not_it());
        }
        came_back(&url).unwrap_or_else(|| Err(not_it()))
    }

    /// Delete the account of the device holding `access`, with the code a confirming sign-in
    /// ([`Client::begin_confirm`]) brought back. A server too old to delete answers `not_found`.
    pub async fn delete_account(
        self,
        client: &Client,
        access: &Secret,
        code: String,
    ) -> Result<remote_proto::delete::AccountDeleted> {
        let request = remote_proto::delete::DeleteRequest {
            code: Secret::new(code),
            verifier: self.verifier,
        };
        client
            .send(
                client.authed(
                    client
                        .http
                        .post(client.url("v1/account/delete")?)
                        .json(&request),
                    access,
                ),
            )
            .await
    }

    /// Redeem the code the browser brought back as `device`.
    pub async fn redeem(
        self,
        client: &Client,
        device: NewDevice,
        code: String,
    ) -> Result<Credentials> {
        let request = TokenRequest::SignIn {
            code: Secret::new(code),
            verifier: self.verifier,
            device,
        };
        client
            .send(client.http.post(client.url("v1/token")?).json(&request))
            .await
    }
}

/// A signed-in device's credentials, refreshed when its access is about to lapse.
pub struct Session {
    pub client: Client,
    pub device: DeviceId,
    access: Secret,
    /// When `access` should be refreshed.
    refresh_at: Due,
    refresh: Secret,
}

impl Session {
    /// From credentials the server just issued.
    pub fn new(client: Client, credentials: Credentials) -> Self {
        let refresh_at = Due::before(credentials.access_expires_in_ms);
        Self {
            client,
            device: credentials.device,
            access: credentials.access,
            refresh_at,
            refresh: credentials.refresh,
        }
    }

    /// From a refresh credential kept from before, refreshed at once. The one given is spent
    /// by then: keep [`Session::refresh_credential`] in its place before anything else.
    pub async fn resume(client: Client, refresh: &Secret) -> Result<Self> {
        let credentials = client.refresh(refresh).await?;
        Ok(Self::new(client, credentials))
    }

    /// An access credential that works for at least another minute, refreshing first when
    /// needed. `keep` is given the new refresh credential: the old one is spent, and presenting
    /// it again would sign the device out. The session takes the new one first, so when `keep`
    /// fails ([`ClientError::NotKept`]) this process can carry on with it.
    pub async fn access(
        &mut self,
        keep: impl FnOnce(&Secret) -> std::result::Result<(), String>,
    ) -> Result<Secret> {
        if self.refresh_at.passed() {
            let credentials = self.client.refresh(&self.refresh).await?;
            self.refresh_at = Due::before(credentials.access_expires_in_ms);
            self.access = credentials.access;
            self.refresh = credentials.refresh;
            keep(&self.refresh).map_err(ClientError::NotKept)?;
        }
        Ok(self.access.clone())
    }

    /// The refresh credential in force, to keep.
    pub fn refresh_credential(&self) -> &Secret {
        &self.refresh
    }
}

/// When something lapses, by this process's clock and by the one on the wall, whichever says so
/// first. The first stands still while the computer sleeps, and the server's does not: access that
/// lapsed in a sleep would be presented as good, and the refusal read as being signed out. The
/// second can be set back.
struct Due {
    ran: tokio::time::Instant,
    wall: SystemTime,
}

impl Due {
    /// A little before a credential that lapses in `expires_in_ms` does.
    fn before(expires_in_ms: u64) -> Self {
        let left = Duration::from_millis(expires_in_ms.saturating_sub(REFRESH_MARGIN_MS));
        Self {
            ran: tokio::time::Instant::now() + left,
            wall: SystemTime::now() + left,
        }
    }

    fn passed(&self) -> bool {
        tokio::time::Instant::now() >= self.ran || SystemTime::now() >= self.wall
    }
}

/// HTTPS, or plain HTTP to a loopback address written as one.
fn secure_enough(url: &Url) -> bool {
    match url.scheme() {
        "https" => true,
        "http" => match url.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        },
        _ => false,
    }
}

/// The one-time code the browser brings back to the loopback listener.
async fn returned(listener: &TcpListener, read_timeout: Duration) -> Result<String> {
    loop {
        let (mut socket, _) = listener
            .accept()
            .await
            .map_err(|e| ClientError::Invalid(e.to_string()))?;
        let mut buffer = vec![0u8; 8192];
        let Ok(Ok(read)) = tokio::time::timeout(read_timeout, socket.read(&mut buffer)).await
        else {
            continue;
        };
        let request = String::from_utf8_lossy(&buffer[..read]);
        let Some(target) = request
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
        else {
            continue;
        };
        let Ok(url) = Url::parse(&format!("http://127.0.0.1{target}")) else {
            continue;
        };
        if url.path() != "/signed-in" {
            let _ = socket
                .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n")
                .await;
            continue;
        }
        let Some(outcome) = came_back(&url) else {
            continue;
        };
        let body = match outcome {
            Ok(_) => "Signed in. You can close this window.",
            Err(_) => "Not signed in. You can close this window.",
        };
        let _ = socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/plain; charset=utf-8\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await;
        return outcome;
    }
}

/// What the browser brought back to `/signed-in`: a code, or the provider's error. `None` for
/// neither, which is not a return at all.
fn came_back(url: &Url) -> Option<Result<String>> {
    let query = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    };
    match (query("code"), query("error")) {
        (Some(code), _) => Some(Ok(code)),
        (None, Some(error)) => Some(Err(ClientError::Remote(RemoteError::new(
            ErrorCode::Unauthenticated,
            format!("The sign-in was not completed ({}).", clip(&error)),
        )))),
        (None, None) => None,
    }
}

/// An error code from the browser, bounded: it came through a URL anyone could have opened.
fn clip(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(32)
        .collect()
}

/// 256 random bits, base64url: a PKCE verifier.
fn random() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the operating system's random source");
    URL_SAFE_NO_PAD.encode(bytes)
}

fn s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// An error and its causes: reqwest's own message is often only "error sending request".
pub(crate) fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        text.push_str(&format!(": {next}"));
        cause = next.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn only_https_or_a_loopback_address_is_spoken_to() {
        for ok in [
            "https://remote.example.com",
            "https://example.com/yardsort/",
            "http://127.0.0.1:8787",
            "http://[::1]:8787",
        ] {
            assert!(Client::new(ok).is_ok(), "{ok}");
        }
        for bad in [
            "http://remote.example.com",
            "http://localhost:8787",
            "ftp://example.com",
            "https://example.com/?next=x",
            "https://user@example.com",
            "not an address",
        ] {
            assert!(Client::new(bad).is_err(), "{bad}");
        }
        let client = Client::new("https://example.com/yardsort").unwrap();
        assert_eq!(
            client.url("v1/server").unwrap().as_str(),
            "https://example.com/yardsort/v1/server"
        );
    }

    #[test]
    fn the_challenge_is_the_rfc_7636_one() {
        assert_eq!(
            s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(random().len(), 43);
    }

    #[tokio::test]
    async fn the_browser_brings_the_code_back_once() {
        let client = Client::new("http://127.0.0.1:9").unwrap();
        let sign_in = client.begin_sign_in().await.unwrap();
        let port = sign_in.redirect_port();
        let challenge = sign_in
            .url()
            .query_pairs()
            .find(|(k, _)| k == "challenge")
            .unwrap()
            .1
            .into_owned();
        assert_eq!(challenge, s256(sign_in.verifier.expose()));
        let browser = tokio::spawn(async move {
            let get = |path: &str| {
                let path = path.to_owned();
                async move {
                    let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
                        .await
                        .unwrap();
                    socket
                        .write_all(format!("GET {path} HTTP/1.1\r\nhost: x\r\n\r\n").as_bytes())
                        .await
                        .unwrap();
                    let mut answer = String::new();
                    socket.read_to_string(&mut answer).await.unwrap();
                    answer
                }
            };
            // Something else on the port first, then the answer.
            assert!(get("/favicon.ico").await.starts_with("HTTP/1.1 404"));
            assert!(get("/signed-in?code=the-code").await.contains("Signed in."));
        });
        let code = returned(&sign_in.listener, RETURN_READ_TIMEOUT)
            .await
            .unwrap();
        browser.await.unwrap();
        assert_eq!(code, "the-code");
    }

    /// Signed in on another computer, the address the browser was sent back to is pasted here:
    /// only this sign-in's own, with its code or the provider's error.
    #[tokio::test]
    async fn the_address_pasted_back_gives_its_code_and_nothing_else_is_taken() {
        let client = Client::new("http://127.0.0.1:9").unwrap();
        let sign_in = client.begin_sign_in().await.unwrap();
        let port = sign_in.redirect_port();
        let ours = |rest: &str| format!("http://127.0.0.1:{port}{rest}");
        assert_eq!(
            sign_in
                .pasted(&format!("  {}\n", ours("/signed-in?code=the-code")))
                .unwrap(),
            "the-code"
        );
        let refused = sign_in
            .pasted(&ours("/signed-in?error=access_denied"))
            .unwrap_err();
        assert_eq!(refused.code(), Some(ErrorCode::Unauthenticated));
        for other in [
            format!("http://127.0.0.1:{}/signed-in?code=x", port.wrapping_add(1)),
            format!("http://localhost:{port}/signed-in?code=x"),
            format!("https://127.0.0.1:{port}/signed-in?code=x"),
            format!("http://example.com:{port}/signed-in?code=x"),
            ours("/elsewhere?code=x"),
            ours("/signed-in"),
            "the-code".to_owned(),
        ] {
            let error = sign_in.pasted(&other).unwrap_err();
            assert!(
                matches!(&error, ClientError::Invalid(why) if why.contains("/signed-in?")),
                "{other}: {error}"
            );
        }
    }

    #[tokio::test]
    async fn a_refused_sign_in_says_so_without_echoing_the_page() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            socket
                .write_all(b"GET /signed-in?error=%3Cscript%3Eunauthenticated HTTP/1.1\r\n\r\n")
                .await
                .unwrap();
        });
        let error = returned(&listener, RETURN_READ_TIMEOUT).await.unwrap_err();
        assert_eq!(error.code(), Some(ErrorCode::Unauthenticated));
        assert!(!error.to_string().contains('<'), "{error}");
    }

    #[tokio::test]
    async fn a_connection_that_sends_nothing_does_not_hold_up_the_browser() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            // Opened first and kept open, saying nothing, as a browser's preconnect does.
            let _quiet = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            socket
                .write_all(b"GET /signed-in?code=the-code HTTP/1.1\r\n\r\n")
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_secs(60)).await;
        });
        let code = tokio::time::timeout(
            Duration::from_secs(10),
            returned(&listener, Duration::from_millis(200)),
        )
        .await
        .expect("the quiet connection held it up")
        .unwrap();
        assert_eq!(code, "the-code");
    }

    /// A stand-in for `POST /v1/token` that answers each refresh with the next credentials,
    /// lapsing at once, and reports each refresh credential presented to it.
    /// An export of two pages, the second refused as too often `refusals` times first.
    async fn export_server(refusals: usize) -> (Client, Arc<Mutex<Vec<String>>>) {
        use axum::extract::{RawQuery, State};
        use axum::http::StatusCode;
        use axum::response::IntoResponse;
        use axum::routing::get;
        type Shared = (Arc<Mutex<Vec<String>>>, Arc<Mutex<usize>>);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let state: Shared = (Arc::clone(&asked), Arc::new(Mutex::new(refusals)));
        let note = |id: &str| {
            serde_json::json!({
                "kind": "note", "id": id, "project": id, "revision": 1, "schema": 1,
                "body": { "text": id }, "host": "5c4d3e2f-1a0b-4c9d-8e7f-6a5b4c3d2e1f",
                "changedAt": 1,
            })
        };
        const A: &str = "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
        const B: &str = "2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f";
        let page = move |State((asked, refusals)): State<Shared>, RawQuery(query): RawQuery| async move {
            asked
                .lock()
                .unwrap()
                .push(query.clone().unwrap_or_default());
            if query.is_none() {
                return axum::Json(serde_json::json!({
                    "account": {
                        "id": "account", "issuer": "https://id.example", "subject": "ada",
                        "createdAt": 1, "devices": [], "hosts": [], "grants": [], "pushRoutes": [],
                        "notifications": {
                            "muted": false, "task": true, "review": true, "failure": true,
                            "desktopUpdate": true, "workflow": true,
                        },
                    },
                    "records": [note(A)],
                    "next": A,
                }))
                .into_response();
            }
            let mut left = refusals.lock().unwrap();
            if *left > 0 {
                *left -= 1;
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    axum::Json(RemoteError::new(ErrorCode::RateLimited, "Too many.")),
                )
                    .into_response();
            }
            axum::Json(serde_json::json!({ "records": [note(B)] })).into_response()
        };
        let app = axum::Router::new()
            .route(
                "/v1/server",
                get(|| async {
                    axum::Json(serde_json::json!({
                        "server": "4b3c2d1e-0f9a-4b8c-9d7e-6f5a4b3c2d1e", "name": "Example",
                        "protocol": { "major": 1, "minor": 0 }, "issuer": "https://id.example",
                        "capabilities": ["account.export"],
                    }))
                }),
            )
            .route("/v1/account/export", get(page))
            .with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (
            Client::new(&format!("http://127.0.0.1:{port}")).unwrap(),
            asked,
        )
    }

    /// A confirming sign-in asks for one, and its code goes to the deletion with this sign-in's
    /// verifier and the device's access; the server's word that the account is gone is read.
    #[tokio::test]
    async fn a_confirming_sign_in_deletes_with_its_own_verifier() {
        use axum::http::HeaderMap;
        use axum::routing::post;
        let seen: Arc<Mutex<Option<(String, serde_json::Value)>>> = Arc::default();
        let kept = Arc::clone(&seen);
        let app = axum::Router::new().route(
            "/v1/account/delete",
            post(
                move |headers: HeaderMap, axum::Json(body): axum::Json<serde_json::Value>| async move {
                    let bearer = headers["authorization"].to_str().unwrap().to_owned();
                    *kept.lock().unwrap() = Some((bearer, body));
                    axum::Json(serde_json::json!({ "devices": 3, "hosts": 1, "records": 2 }))
                },
            ),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = Client::new(&format!("http://127.0.0.1:{port}")).unwrap();

        let confirm = client.begin_confirm().await.unwrap();
        let purpose = |sign_in: &SignIn| {
            sign_in
                .url()
                .query_pairs()
                .find(|(k, _)| k == "purpose")
                .map(|(_, v)| v.into_owned())
        };
        assert_eq!(purpose(&confirm).as_deref(), Some("confirm"));
        assert_eq!(purpose(&client.begin_sign_in().await.unwrap()), None);
        let verifier = confirm.verifier.expose().to_owned();
        let deleted = confirm
            .delete_account(&client, &Secret::new("the-access"), "the-code".into())
            .await
            .unwrap();
        assert_eq!((deleted.devices, deleted.hosts, deleted.records), (3, 1, 2));
        let (bearer, body) = seen.lock().unwrap().take().unwrap();
        assert_eq!(bearer, "Bearer the-access");
        assert_eq!(
            body,
            serde_json::json!({ "code": "the-code", "verifier": verifier })
        );

        let deleted = ClientError::Remote(
            RemoteError::new(ErrorCode::Unauthenticated, "Gone.")
                .because(remote_proto::ErrorReason::AccountDeleted),
        );
        assert!(deleted.account_deleted());
        assert!(
            !ClientError::Remote(RemoteError::new(ErrorCode::Unauthenticated, "Out."))
                .account_deleted()
        );
    }

    #[tokio::test]
    async fn an_export_waits_out_the_rate_limit_and_keeps_the_pages_it_has() {
        let (client, asked) = export_server(2).await;
        let export = client.export(&Secret::new("access"), 7).await.unwrap();
        assert_eq!(export.records.len(), 2);
        assert_eq!(export.account.subject, "ada");
        let asked = asked.lock().unwrap().clone();
        assert_eq!(
            asked.len(),
            4,
            "the first page once, the second three times: {asked:?}"
        );
        assert_eq!(asked[0], "", "the first page is never asked again");
        assert!(asked[1..].iter().all(|q| q.starts_with("after=")));
    }

    async fn token_server() -> (Client, tokio::sync::mpsc::UnboundedReceiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (seen, presented) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            for issued in 1..=u32::MAX {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut buffer = [0u8; 4096];
                let body = loop {
                    let read = socket.read(&mut buffer).await.unwrap();
                    request.extend_from_slice(&buffer[..read]);
                    let text = String::from_utf8_lossy(&request).into_owned();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let length = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length: ")
                                .map(str::to_owned)
                        })
                        .and_then(|l| l.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if body.len() >= length {
                        break body.to_owned();
                    }
                };
                let request: serde_json::Value = serde_json::from_str(&body).unwrap();
                seen.send(request["refresh"].as_str().unwrap().to_owned())
                    .unwrap();
                let answer = serde_json::json!({
                    "device": "4f1c2a3b-5d6e-4f70-8192-a3b4c5d6e7f8",
                    "access": format!("ys1.at.{issued}"),
                    "accessExpiresInMs": 0,
                    "refresh": format!("ys1.rt.{issued}"),
                })
                .to_string();
                socket
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                            answer.len()
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
            }
        });
        (
            Client::new(&format!("http://127.0.0.1:{port}")).unwrap(),
            presented,
        )
    }

    #[tokio::test]
    async fn a_refresh_credential_that_could_not_be_kept_is_still_the_one_used_next() {
        let (client, mut presented) = token_server().await;
        let mut session = Session::resume(client, &Secret::new("ys1.rt.0"))
            .await
            .unwrap();
        assert_eq!(presented.recv().await.unwrap(), "ys1.rt.0");
        assert_eq!(session.refresh_credential().expose(), "ys1.rt.1");

        let error = session
            .access(|_| Err("the credential store is locked".into()))
            .await
            .unwrap_err();
        assert!(matches!(error, ClientError::NotKept(_)), "{error}");
        assert_eq!(presented.recv().await.unwrap(), "ys1.rt.1");

        let mut kept = None;
        let access = session
            .access(|refresh| {
                kept = Some(refresh.expose().to_owned());
                Ok(())
            })
            .await
            .unwrap();
        // The one issued with the failed keep, not the spent one before it.
        assert_eq!(presented.recv().await.unwrap(), "ys1.rt.2");
        assert_eq!(access.expose(), "ys1.at.3");
        assert_eq!(kept.as_deref(), Some("ys1.rt.3"));
    }

    #[tokio::test]
    async fn access_that_lapsed_while_the_computer_slept_is_refreshed() {
        let (client, _presented) = token_server().await;
        let mut session = Session::resume(client, &Secret::new("ys1.rt.0"))
            .await
            .unwrap();
        session.refresh_at = Due::before(15 * 60_000);
        let access = session.access(|_| Ok(())).await.unwrap();
        assert_eq!(access.expose(), "ys1.at.1", "still good");

        // A night asleep: the clock on the wall went on, and this process's did not.
        session.refresh_at.wall -= Duration::from_secs(7 * 3600);
        let access = session.access(|_| Ok(())).await.unwrap();
        assert_eq!(access.expose(), "ys1.at.2");
    }
}
