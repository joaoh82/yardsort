//! The server on a real port, with the stand-in identity provider, for tests that go through
//! HTTP the way a device does.

use std::collections::HashMap;
use std::sync::Arc;

use remote_proto::account::{Credentials, DeviceKind, NewDevice, Secret, TokenRequest};
use remote_proto::{Platform, RemoteError, ServerId};
use reqwest::header::LOCATION;
use url::Url;
use yardsort_server::entitlements::Entitlements;
use yardsort_server::journal::Journal;
use yardsort_server::oidc::{self, ProviderConfig};
use yardsort_server::push::PushProvider;
use yardsort_server::records::Records;
use yardsort_server::relay::Relay;
use yardsort_server::{http, tokens, ControlService, ServerConfig};

use super::idp::{Idp, APP, CLIENT_ID};

pub const SECRET: &str = "the client secret";

pub struct Served {
    pub idp: Idp,
    pub base: Url,
    pub client: reqwest::Client,
    /// The relay's sockets, to fail them all as a restart would.
    #[allow(dead_code)]
    pub relay: yardsort_server::relay::Relay,
    serving: tokio::task::JoinHandle<()>,
}

impl Served {
    pub async fn start(records: impl Records + Clone + 'static) -> Self {
        Self::start_with(records, http::Options::default()).await
    }

    pub async fn start_with(
        records: impl Records + Clone + 'static,
        options: http::Options,
    ) -> Self {
        Self::start_as(records, options, Relay::default()).await
    }

    /// As one of several instances of a server: `relay` names this one, and how requests reach
    /// the others.
    pub async fn start_as(
        records: impl Records + Clone + 'static,
        options: http::Options,
        relay: Relay,
    ) -> Self {
        Self::start_allowing(records, options, relay, vec![APP.into()]).await
    }

    /// With `push` recording or refusing what would be sent to a phone.
    pub async fn start_notifying(
        records: impl Records + Clone + 'static,
        push: Arc<dyn PushProvider>,
    ) -> Self {
        Self::start_notifying_with(records, push, http::Options::default()).await
    }

    pub async fn start_notifying_with(
        records: impl Records + Clone + 'static,
        push: Arc<dyn PushProvider>,
        options: http::Options,
    ) -> Self {
        Self::open(
            records,
            options,
            Relay::default(),
            vec![APP.into()],
            Some(push),
            Entitlements::none(),
            Journal::none(),
        )
        .await
    }

    /// With `redirects` as the device redirects the server allows.
    pub async fn start_allowing(
        records: impl Records + Clone + 'static,
        options: http::Options,
        relay: Relay,
        redirects: Vec<String>,
    ) -> Self {
        Self::open(
            records,
            options,
            relay,
            redirects,
            None,
            Entitlements::none(),
            Journal::none(),
        )
        .await
    }

    /// [`Self::start_allowing`], with `push` handed what would be sent to a phone, and asking
    /// `entitlements`.
    #[allow(dead_code)]
    pub async fn start_allowing_notifying(
        records: impl Records + Clone + 'static,
        options: http::Options,
        relay: Relay,
        redirects: Vec<String>,
        push: Arc<dyn PushProvider>,
        entitlements: Entitlements,
    ) -> Self {
        Self::open(
            records,
            options,
            relay,
            redirects,
            Some(push),
            entitlements,
            Journal::none(),
        )
        .await
    }

    /// Asking `entitlements` before another device, a connection or more synced data.
    #[allow(dead_code)]
    pub async fn start_entitled(
        records: impl Records + Clone + 'static,
        entitlements: Entitlements,
    ) -> Self {
        Self::open(
            records,
            http::Options::default(),
            Relay::default(),
            vec![APP.into()],
            None,
            entitlements,
            Journal::none(),
        )
        .await
    }

    /// Asking `entitlements`, with the operator's endpoints on for `token`.
    #[allow(dead_code)]
    pub async fn start_operated(
        records: impl Records + Clone + 'static,
        entitlements: Entitlements,
        token: &str,
    ) -> Self {
        Self::open_with(
            records,
            http::Options::default(),
            Relay::default(),
            vec![APP.into()],
            None,
            entitlements,
            Journal::none(),
            Some(Secret::new(token)),
        )
        .await
    }

    /// Writing revocations and deletions out to `journal`, and refusing requests while the
    /// records are behind it.
    #[allow(dead_code)]
    pub async fn start_journaled(
        records: impl Records + Clone + 'static,
        journal: Journal,
    ) -> Self {
        Self::open(
            records,
            http::Options::default(),
            Relay::default(),
            vec![APP.into()],
            None,
            Entitlements::none(),
            journal,
        )
        .await
    }

    async fn open(
        records: impl Records + Clone + 'static,
        options: http::Options,
        relay: Relay,
        redirects: Vec<String>,
        push: Option<Arc<dyn PushProvider>>,
        entitlements: Entitlements,
        journal: Journal,
    ) -> Self {
        Self::open_with(
            records,
            options,
            relay,
            redirects,
            push,
            entitlements,
            journal,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn open_with(
        records: impl Records + Clone + 'static,
        options: http::Options,
        relay: Relay,
        redirects: Vec<String>,
        push: Option<Arc<dyn PushProvider>>,
        entitlements: Entitlements,
        journal: Journal,
        operator: Option<Secret>,
    ) -> Self {
        let idp = Idp::start(Some(SECRET)).await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let client = oidc::http_client_builder().no_proxy().build().unwrap();
        let service = ControlService::new(
            ServerConfig {
                server: ServerId::new("srv-test").unwrap(),
                // The stand-in's demo, for the stores' screenshots (examples/stand-in.rs), names
                // the managed service; every test is served as the test server.
                name: if std::env::var_os("YARDSORT_STAND_IN_DEMO").is_some() {
                    "Yardsort".into()
                } else {
                    "Test server".into()
                },
                public_url: base.clone(),
                provider: ProviderConfig {
                    issuer: idp.issuer(),
                    client_id: CLIENT_ID.into(),
                    client_secret: Some(Secret::new(SECRET)),
                },
                device_redirects: redirects,
            },
            records,
            client.clone(),
        )
        .unwrap()
        .with_relay(relay)
        .with_entitlements(entitlements)
        .with_journal(journal);
        let service = match push {
            Some(push) => service.with_push(push),
            None => service,
        };
        let service = match operator {
            Some(token) => service.with_operator_token(token),
            None => service,
        };
        let relay = service.relay().clone();
        let app = http::router(service, options)
            .into_make_service_with_connect_info::<std::net::SocketAddr>();
        let serving = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            idp,
            base,
            client,
            relay,
            serving,
        }
    }

    /// Stop the server as a crash would: no new connections, every relay socket closed.
    #[allow(dead_code)]
    pub fn fail(&self) {
        self.serving.abort();
        self.relay.shutdown();
    }

    pub fn url(&self, path: &str) -> Url {
        self.base.join(path).unwrap()
    }

    pub async fn get(&self, path: &str) -> reqwest::Response {
        self.client.get(self.url(path)).send().await.unwrap()
    }

    pub async fn token(&self, request: &TokenRequest) -> reqwest::Response {
        self.client
            .post(self.url("v1/token"))
            .json(request)
            .send()
            .await
            .unwrap()
    }

    pub async fn devices(&self, access: Option<&Secret>) -> reqwest::Response {
        let mut request = self.client.get(self.url("v1/devices"));
        if let Some(access) = access {
            request = request.bearer_auth(access.expose());
        }
        request.send().await.unwrap()
    }
}

pub fn location(response: &reqwest::Response) -> Url {
    Url::parse(response.headers()[LOCATION].to_str().unwrap()).unwrap()
}

pub fn query(url: &Url) -> HashMap<String, String> {
    url.query_pairs().into_owned().collect()
}

pub async fn error(response: reqwest::Response) -> RemoteError {
    response.json().await.unwrap()
}

impl Served {
    /// Through the browser and back, as `subject`, then redeemed: a device of `kind` signed in.
    pub async fn sign_in(&self, subject: &str, name: &str, kind: DeviceKind) -> Credentials {
        let signed_in = self.try_sign_in(subject, name, kind).await;
        assert!(signed_in.status().is_success(), "{}", signed_in.status());
        signed_in.json().await.unwrap()
    }

    /// [`Self::sign_in`], with the server's answer to redeeming the code as it came.
    pub async fn try_sign_in(
        &self,
        subject: &str,
        name: &str,
        kind: DeviceKind,
    ) -> reqwest::Response {
        let verifier = tokens::random();
        let mut start = self.url("v1/login");
        start
            .query_pairs_mut()
            .append_pair("challenge", &tokens::s256(&verifier))
            .append_pair("challengeMethod", "S256")
            .append_pair("redirect", APP);
        let to_provider = self.client.get(start).send().await.unwrap();
        let (code, state) = self.idp.approve(&location(&to_provider), subject);
        let mut callback = self.url("v1/login/callback");
        callback
            .query_pairs_mut()
            .append_pair("code", &code)
            .append_pair("state", &state);
        let back = location(&self.client.get(callback).send().await.unwrap());
        self.token(&TokenRequest::SignIn {
            code: Secret::new(query(&back)["code"].clone()),
            verifier: Secret::new(verifier),
            device: NewDevice {
                name: name.into(),
                kind,
                platform: Platform::Linux,
            },
        })
        .await
    }

    /// A sign-in again that confirms a deletion, through the browser and back, as `subject`: the
    /// provider's authorize address the server sent the browser to, and the device's verifier
    /// and the redirect it came back to.
    #[allow(dead_code)]
    pub async fn confirm(&self, subject: &str) -> (Url, String, Url) {
        let verifier = tokens::random();
        let mut start = self.url("v1/login");
        start
            .query_pairs_mut()
            .append_pair("challenge", &tokens::s256(&verifier))
            .append_pair("challengeMethod", "S256")
            .append_pair("redirect", APP)
            .append_pair("purpose", "confirm");
        let to_provider = location(&self.client.get(start).send().await.unwrap());
        let (code, state) = self.idp.approve(&to_provider, subject);
        let mut callback = self.url("v1/login/callback");
        callback
            .query_pairs_mut()
            .append_pair("code", &code)
            .append_pair("state", &state);
        let back = location(&self.client.get(callback).send().await.unwrap());
        (to_provider, verifier, back)
    }

    /// `GET` as the device holding `access`.
    pub async fn get_as(&self, access: &Secret, path: &str) -> reqwest::Response {
        self.client
            .get(self.url(path))
            .bearer_auth(access.expose())
            .send()
            .await
            .unwrap()
    }

    /// `POST` as the device holding `access`, with `body` as JSON when there is one.
    pub async fn post_as(
        &self,
        access: &Secret,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> reqwest::Response {
        let mut request = self
            .client
            .post(self.url(path))
            .bearer_auth(access.expose());
        if let Some(body) = body {
            request = request.json(body);
        }
        request.send().await.unwrap()
    }
}
