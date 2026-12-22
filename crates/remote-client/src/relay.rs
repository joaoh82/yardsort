//! The relay's WebSocket, from either end: a host's link, or a device's way to a host. See
//! [`remote_proto::relay`].
//!
//! [`Client::open_relay`] asks for a ticket with the access credential, opens the socket,
//! presents the ticket and reads the relay's greeting. What it hands back is a [`LinkReader`] and
//! a [`LinkWriter`], to be used from separate tasks: reading never waits on writing.
//!
//! The access credential goes only to the HTTPS ticket request. The socket is `wss://`, checked
//! against the operating system's roots as every other request is, except to a loopback address
//! written as one, as [`Client::new`] allows.

use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use remote_proto::account::Secret;
use remote_proto::relay::{
    CloseReason, Greeting, Presented, RelayTicket, TicketRequest, MAX_MESSAGE, ROUTE_PARAM,
    SILENCE_MS,
};
use remote_proto::HostId;
use tokio::net::TcpStream;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

use crate::{chain, Client, ClientError, Result};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// How long opening the socket and hearing the relay's greeting may take. Short enough that a try
/// made as the network comes back does not use up the time the next one would have worked in.
const OPEN_TIMEOUT: Duration = Duration::from_secs(15);

/// A connected relay socket, as its two halves.
pub struct RelayLink {
    /// The host this socket reaches, or is.
    pub host: HostId,
    pub reader: LinkReader,
    pub writer: LinkWriter,
}

/// What arrived on a relay socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    Text(String),
    Binary(Vec<u8>),
}

pub struct LinkReader {
    stream: SplitStream<Socket>,
    /// The close frame's code, once one came.
    close_code: Option<u16>,
    /// When anything at all last arrived, a ping included.
    heard_at: Instant,
    /// When the socket is taken to be dead, unless something arrives first. Kept here and not in
    /// [`next`](Self::next): a caller that waits on something else too drops that call and makes
    /// it again, and the time the socket has been silent must not start over each time.
    dead_at: Instant,
}

impl LinkReader {
    fn new(stream: SplitStream<Socket>) -> Self {
        let now = Instant::now();
        Self {
            stream,
            close_code: None,
            heard_at: now,
            dead_at: now + Duration::from_millis(SILENCE_MS),
        }
    }

    /// The next message, or why the socket closed. Pings are answered and not shown. A socket
    /// that says nothing at all for [`SILENCE_MS`] is taken to be dead, however many times this
    /// was called meanwhile: it can be dropped and called again, as in a `select!`.
    pub async fn next(&mut self) -> std::result::Result<Incoming, CloseReason> {
        loop {
            let arrived = tokio::time::timeout_at(self.dead_at, self.stream.next()).await;
            if matches!(arrived, Ok(Some(Ok(_)))) {
                self.heard_at = Instant::now();
                self.dead_at = self.heard_at + Duration::from_millis(SILENCE_MS);
            }
            match arrived {
                Err(_) | Ok(None) | Ok(Some(Err(_))) => return Err(CloseReason::Gone),
                Ok(Some(Ok(Message::Text(text)))) => return Ok(Incoming::Text(text.to_string())),
                Ok(Some(Ok(Message::Binary(bytes)))) => return Ok(Incoming::Binary(bytes.into())),
                Ok(Some(Ok(Message::Close(frame)))) => {
                    let Some(frame) = frame else {
                        return Err(CloseReason::Gone);
                    };
                    let code = u16::from(frame.code);
                    self.close_code = Some(code);
                    return Err(CloseReason::from_code(code));
                }
                Ok(Some(Ok(_))) => {}
            }
        }
    }

    /// How long nothing at all has arrived.
    pub fn quiet_for(&self) -> Duration {
        self.heard_at.elapsed()
    }

    /// Take the socket to be dead unless something arrives `within` this long, or sooner if it
    /// was to be already. For after a [`LinkWriter::ping`], which a live one answers at once.
    pub fn expect_within(&mut self, within: Duration) {
        self.dead_at = self.dead_at.min(Instant::now() + within);
    }

    /// Why the socket closed, in a few words: [`CloseReason::text`], and the close frame's code
    /// when the reason is not one of the relay's. Something between the two ends, such as a
    /// proxy, can close a socket with a code of its own, and the code is then all there is.
    pub fn describe(&self, reason: CloseReason) -> String {
        match (reason, self.close_code) {
            (CloseReason::Unknown, Some(code)) => format!("{} (code {code})", reason.text()),
            _ => reason.text().to_owned(),
        }
    }
}

pub struct LinkWriter(SplitSink<Socket, Message>);

impl LinkWriter {
    pub async fn text(&mut self, text: String) -> Result<()> {
        self.send(Message::Text(text.into())).await
    }

    pub async fn binary(&mut self, bytes: Vec<u8>) -> Result<()> {
        self.send(Message::Binary(bytes.into())).await
    }

    /// Ask the other end whether it is there: anything it answers with counts as heard.
    pub async fn ping(&mut self) -> Result<()> {
        self.send(Message::Ping(Vec::new().into())).await
    }

    /// Say goodbye and close the socket.
    pub async fn close(&mut self) {
        let _ = self
            .0
            .send(Message::Close(Some(CloseFrame {
                code: CloseCode::Normal,
                reason: "".into(),
            })))
            .await;
        let _ = self.0.close().await;
    }

    async fn send(&mut self, message: Message) -> Result<()> {
        self.0
            .send(message)
            .await
            .map_err(|e| ClientError::Unreachable(chain(&e)))
    }
}

impl Client {
    /// `POST /v1/relay/tickets`.
    pub async fn ticket(&self, access: &Secret, request: &TicketRequest) -> Result<RelayTicket> {
        let url = self.url("v1/relay/tickets")?;
        self.send(self.authed(self.http.post(url), access).json(request))
            .await
    }

    /// Ask for a ticket and open the relay with it: a host's own link with
    /// [`TicketRequest::Host`], or a device's way to a host with [`TicketRequest::Device`].
    pub async fn open_relay(&self, access: &Secret, request: &TicketRequest) -> Result<RelayLink> {
        let ticket = self.ticket(access, request).await?;
        self.open_relay_with(ticket).await
    }

    /// Open the relay with a ticket already in hand, at the instance its route names.
    pub async fn open_relay_with(&self, ticket: RelayTicket) -> Result<RelayLink> {
        tokio::time::timeout(OPEN_TIMEOUT, self.present(ticket))
            .await
            .map_err(|_| ClientError::Unreachable("the relay did not answer in time".into()))?
    }

    async fn present(&self, RelayTicket { ticket, route, .. }: RelayTicket) -> Result<RelayLink> {
        let mut url = self.url("v1/relay")?;
        if let Some(route) = route {
            url.query_pairs_mut().append_pair(ROUTE_PARAM, &route);
        }
        let tls = url.scheme() == "https";
        url.set_scheme(if tls { "wss" } else { "ws" })
            .map_err(|()| ClientError::Invalid("not a relay address".into()))?;
        let connector = if tls {
            use rustls_platform_verifier::ConfigVerifierExt;
            let config = rustls::ClientConfig::with_platform_verifier()
                .map_err(|e| ClientError::Invalid(e.to_string()))?;
            Connector::Rustls(Arc::new(config))
        } else {
            Connector::Plain
        };
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let (socket, _) = tokio_tungstenite::connect_async_tls_with_config(
            url.as_str(),
            Some(config),
            true,
            Some(connector),
        )
        .await
        .map_err(|e| ClientError::Unreachable(chain(&e)))?;
        let (writer, reader) = socket.split();
        let mut reader = LinkReader::new(reader);
        let mut writer = LinkWriter(writer);
        let presented = serde_json::to_string(&Presented { ticket }).expect("serialises");
        writer.text(presented).await?;
        let greeting = match reader.next().await {
            Ok(Incoming::Text(text)) => serde_json::from_str::<Greeting>(&text)
                .map_err(|e| ClientError::Unexpected(e.to_string()))?,
            Ok(Incoming::Binary(_)) => {
                return Err(ClientError::Unexpected("binary before the greeting".into()))
            }
            Err(reason) => return Err(ClientError::Unreachable(reader.describe(reason))),
        };
        match greeting {
            Greeting::Connected { host } => Ok(RelayLink {
                host,
                reader,
                writer,
            }),
            Greeting::Refused(error) => Err(ClientError::Remote(error)),
        }
    }
}
