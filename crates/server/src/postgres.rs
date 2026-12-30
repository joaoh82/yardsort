//! The records in PostgreSQL: what a server that is run for real keeps.
//!
//! Each [`Records`] method is one statement or one transaction, so "one step" (see
//! [`crate::records`]) holds across every instance of the server sharing the database: a one-time
//! value is taken with `DELETE … RETURNING`, and a refresh credential is checked and replaced with
//! its row and its device's locked.
//!
//! **Signals** between instances ([`Signal`]) are PostgreSQL notifications on one channel
//! ([`SIGNAL_CHANNEL`]): sent on any pooled connection, and heard on one connection of each
//! instance's own, opened the first time something listens and opened again when it breaks, with a
//! [`Signal::RecheckAll`] each time it starts listening, for whatever went by meanwhile. That
//! connection sends itself a probe every 30 seconds; one that does not come back means the
//! connection has died quietly, or goes through a pooler that never passes notifications on, and
//! it is opened again, with a warning that says so. It closes once nobody listens, and the next
//! listener opens it again.
//!
//! The schema is in `migrations/`, applied in order when the server connects, under an advisory
//! lock so that two instances starting together do not both apply it. Migrations are append-only:
//! a shipped file is never edited, and a change is a new file.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod, Transaction};
use std::collections::BTreeSet;

use remote_proto::account::{DeviceKind, Secret};
use remote_proto::export::PushRoute;
use remote_proto::notify::{NotificationPreferences, FLUSH_CAP};
use remote_proto::pairing::MAX_OFFER_MISSES;
use remote_proto::sync::{
    Cursor, OpResult, RecordKind, Revision, SyncId, SyncOp, SyncProject, SyncRecord,
};
use remote_proto::{DeviceId, GrantId, HostId, Platform, ProjectGrant, Scope, ServerId};
use tokio::sync::{broadcast, mpsc};
use tokio_postgres::{AsyncMessage, Client, IsolationLevel, Row};

use crate::journal::{self, Closed, Entry};
use crate::records::{
    allowance, refused_notices, AccountId, AccountRow, Allowance, Decision, Deleted, DeliveryEnd,
    Device, GrantFilter, GrantRecord, GrantStatus, GrantView, Handoff, Host, HostOffer,
    IncomingNotice, Issued, LinkPlace, NoticePage, NoticeRecord, NoticeToSend, PendingLogin,
    Records, RecordsError, Redemption, Result, RevokeReason, Revoked, Rotation, Signal,
    CLAIM_LEASE_MS, OPEN_NOTICE_CAP, SEEN_RESOLUTION_MS, SIGNALS_KEPT,
};
use crate::sync::{
    decide, kind_of, kind_spelled, Applied, ProjectState, Pulled, Snapshot, Verdict,
};
use crate::tokens::TokenHash;
use crate::usage::{UsageDay, UsageDelta};

/// The schema, in the order it is applied. Append only.
const MIGRATIONS: &[(i32, &str, &str)] = &[
    (
        1,
        "accounts_and_devices",
        include_str!("../migrations/0001_accounts_and_devices.sql"),
    ),
    (
        2,
        "hosts_and_grants",
        include_str!("../migrations/0002_hosts_and_grants.sql"),
    ),
    (
        3,
        "relay_links",
        include_str!("../migrations/0003_relay_links.sql"),
    ),
    (
        4,
        "rate_limits",
        include_str!("../migrations/0004_rate_limits.sql"),
    ),
    (
        5,
        "refresh_retry",
        include_str!("../migrations/0005_refresh_retry.sql"),
    ),
    (
        6,
        "push_routes",
        include_str!("../migrations/0006_push_routes.sql"),
    ),
    (
        7,
        "notice_subjects",
        include_str!("../migrations/0007_notice_subjects.sql"),
    ),
    (
        8,
        "host_protocol",
        include_str!("../migrations/0008_host_protocol.sql"),
    ),
    (
        9,
        "agent_notices",
        include_str!("../migrations/0009_agent_notices.sql"),
    ),
    (10, "sync", include_str!("../migrations/0010_sync.sql")),
    (
        11,
        "account_deletion",
        include_str!("../migrations/0011_account_deletion.sql"),
    ),
    (12, "usage", include_str!("../migrations/0012_usage.sql")),
    (
        13,
        "agent_finished",
        include_str!("../migrations/0013_agent_finished.sql"),
    ),
    (
        14,
        "journal",
        include_str!("../migrations/0014_journal.sql"),
    ),
    (
        15,
        "handoff_email",
        include_str!("../migrations/0015_handoff_email.sql"),
    ),
    (
        16,
        "device_notices",
        include_str!("../migrations/0016_device_notices.sql"),
    ),
];

/// Held while migrating, so instances starting together take turns. Any constant will do, as
/// long as nothing else in the database uses it: "ysrv".
const MIGRATION_LOCK: i64 = 0x7973_7276;

/// Connections kept open per instance.
const POOL_SIZE: usize = 8;

/// A device row, as every query that returns one selects it.
const DEVICE: &str = "d.id, d.account, d.name, d.kind, d.platform, d.created_at, \
                      d.last_seen_at, d.revoked_at, d.revoked_reason";

/// A host row, joined to its device for when that was last seen.
const HOST: &str =
    "h.id, h.account, h.device, h.name, h.created_at, hd.last_seen_at, h.protocol_minor";

/// A grant row and its names, as [`GrantView`] holds them.
const GRANT: &str = "g.id, g.account, g.host, g.device, g.requested, g.scopes, g.projects, \
                     g.status, g.created_at, g.expires_at, g.decided_at, \
                     h.name, d.name, d.revoked_at IS NOT NULL, d.kind, h.protocol_minor";

/// The notification channel signals travel on.
pub const SIGNAL_CHANNEL: &str = "yardsort_relay";

/// The longest wait before listening again after the connection broke.
const MAX_LISTEN_BACKOFF: Duration = Duration::from_secs(30);

/// How often the listening connection sends itself a probe, and how long the probe has to come
/// back before the connection counts as broken.
const PROBE_EVERY: Duration = Duration::from_secs(30);

/// The first word of a probe's text, which no [`Signal`] reads as.
const PROBE: &str = "probe";

/// Where an instance's signals are handed out: `None` while nothing listens for them.
type Listeners = Arc<Mutex<Option<broadcast::Sender<Signal>>>>;

#[derive(Clone)]
pub struct PgRecords {
    pool: Pool,
    /// For the listening connection, which is not one of the pool's.
    config: tokio_postgres::Config,
    listeners: Listeners,
}

impl PgRecords {
    /// Connect to `url` (`postgres://user:password@host/database?sslmode=require`) and bring the
    /// schema up to date. TLS is used as `sslmode` says, checked against the public web roots.
    pub async fn connect(url: &str) -> Result<Self> {
        let config: tokio_postgres::Config = url
            .parse()
            .map_err(|e| RecordsError(format!("the database URL: {e}")))?;
        Self::connect_with(config).await
    }

    pub async fn connect_with(config: tokio_postgres::Config) -> Result<Self> {
        let manager = Manager::from_config(
            config.clone(),
            tls()?,
            ManagerConfig {
                recycling_method: RecyclingMethod::Fast,
            },
        );
        let pool = Pool::builder(manager)
            .max_size(POOL_SIZE)
            .build()
            .map_err(failed)?;
        let records = Self {
            pool,
            config,
            listeners: Listeners::default(),
        };
        let mut client = records.client().await?;
        migrate(&mut client).await?;
        Ok(records)
    }

    /// This server's id: made up the first time any instance starts, the same ever after.
    pub async fn server_id(&self, now: i64) -> Result<ServerId> {
        let client = self.client().await?;
        client
            .execute(
                "INSERT INTO server_identity (id, created_at) VALUES ($1, $2)
                 ON CONFLICT (singleton) DO NOTHING",
                &[&uuid::Uuid::new_v4().to_string(), &now],
            )
            .await
            .map_err(failed)?;
        let row = client
            .query_one("SELECT id FROM server_identity", &[])
            .await
            .map_err(failed)?;
        ServerId::new(row.get::<_, String>(0)).map_err(failed)
    }

    async fn client(&self) -> Result<deadpool_postgres::Object> {
        self.pool.get().await.map_err(failed)
    }
}

/// Hear the signals every instance sends, on a connection of this instance's own, until nobody
/// listens any more. Each time it starts listening it says [`Signal::RecheckAll`]: whatever went
/// by while it was not is checked that way.
async fn listen(
    config: tokio_postgres::Config,
    listeners: Listeners,
    signals: broadcast::Sender<Signal>,
) {
    let mut backoff = Duration::from_secs(1);
    loop {
        match listen_once(&config, &listeners, &signals, &mut backoff).await {
            Ok(()) => return,
            Err(error) => tracing::warn!("records: not listening for signals: {error}"),
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_LISTEN_BACKOFF);
        if nobody_listens(&listeners, &signals) {
            return;
        }
    }
}

/// One connection's worth of listening: until it breaks, or nobody listens. `backoff` starts over
/// once its probe comes back, so a connection that keeps breaking at once waits longer each time.
async fn listen_once(
    config: &tokio_postgres::Config,
    listeners: &Listeners,
    signals: &broadcast::Sender<Signal>,
    backoff: &mut Duration,
) -> Result<()> {
    let (client, mut connection) = config.connect(tls()?).await.map_err(failed)?;
    let (heard, mut hearing) = mpsc::unbounded_channel();
    // The connection is driven here, which is also where its notifications come out.
    let driving = tokio::spawn(async move {
        let mut messages = futures_util::stream::poll_fn(move |cx| connection.poll_message(cx));
        while let Some(Ok(message)) = futures_util::StreamExt::next(&mut messages).await {
            if let AsyncMessage::Notification(notification) = message {
                if heard.send(notification.payload().to_owned()).is_err() {
                    return;
                }
            }
        }
    });
    let listening = hear(&client, &mut hearing, listeners, signals, backoff).await;
    driving.abort();
    listening
}

async fn hear(
    client: &Client,
    hearing: &mut mpsc::UnboundedReceiver<String>,
    listeners: &Listeners,
    signals: &broadcast::Sender<Signal>,
    backoff: &mut Duration,
) -> Result<()> {
    client
        .batch_execute(&format!("LISTEN {SIGNAL_CHANNEL}"))
        .await
        .map_err(failed)?;
    let _ = signals.send(Signal::RecheckAll);
    // This connection's own, so that another instance's probe is not taken for it.
    let probe = format!("{PROBE} {}", uuid::Uuid::new_v4());
    let mut waiting = false;
    let mut probing = tokio::time::interval(PROBE_EVERY);
    probing.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            payload = hearing.recv() => {
                let Some(payload) = payload else {
                    return Err(RecordsError("the listening connection closed".into()));
                };
                if nobody_listens(listeners, signals) {
                    return Ok(());
                }
                if payload == probe {
                    waiting = false;
                    *backoff = Duration::from_secs(1);
                } else if let Some(signal) = Signal::decode(&payload) {
                    let _ = signals.send(signal);
                }
            }
            _ = probing.tick() => {
                if waiting {
                    return Err(RecordsError(format!(
                        "its own probe did not come back within {}s, so signals are not arriving \
                         and revocations wait for the relay's rounds; DATABASE_URL must be a direct \
                         connection, not a transaction pooler",
                        PROBE_EVERY.as_secs()
                    )));
                }
                if nobody_listens(listeners, signals) {
                    return Ok(());
                }
                tokio::time::timeout(
                    PROBE_EVERY,
                    client.execute("SELECT pg_notify($1, $2)", &[&SIGNAL_CHANNEL, &probe]),
                )
                .await
                .map_err(|_| RecordsError("sending a probe timed out".into()))?
                .map_err(failed)?;
                waiting = true;
            }
        }
    }
}

/// Whether nobody listens any more, in which case listening stops and the next listener starts it
/// again. Decided under the lock new listeners subscribe under, so that none subscribes to a
/// channel nothing feeds.
fn nobody_listens(listeners: &Listeners, signals: &broadcast::Sender<Signal>) -> bool {
    let mut listeners = listeners.lock().unwrap();
    if signals.receiver_count() > 0 {
        return false;
    }
    *listeners = None;
    true
}

fn tls() -> Result<tokio_postgres_rustls::MakeRustlsConnect> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(failed)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(tokio_postgres_rustls::MakeRustlsConnect::new(config))
}

async fn migrate(client: &mut Client) -> Result<()> {
    let tx = client.transaction().await.map_err(failed)?;
    tx.execute("SELECT pg_advisory_xact_lock($1)", &[&MIGRATION_LOCK])
        .await
        .map_err(failed)?;
    tx.batch_execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
             version    INTEGER PRIMARY KEY,
             name       TEXT NOT NULL,
             applied_at BIGINT NOT NULL
         )",
    )
    .await
    .map_err(failed)?;
    let applied: Vec<i32> = tx
        .query("SELECT version FROM schema_migrations", &[])
        .await
        .map_err(failed)?
        .iter()
        .map(|row| row.get(0))
        .collect();
    // A database a newer server already migrated is left as it is: an older instance still
    // running through a rolling deploy reads only what it knows.
    for (version, name, sql) in MIGRATIONS {
        if applied.contains(version) {
            continue;
        }
        tx.batch_execute(sql)
            .await
            .map_err(|e| RecordsError(format!("migration {version} ({name}): {e}")))?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at)
             VALUES ($1, $2, (extract(epoch FROM now()) * 1000)::BIGINT)",
            &[version, name],
        )
        .await
        .map_err(failed)?;
    }
    tx.commit().await.map_err(failed)
}

impl Records for PgRecords {
    async fn account(&self, issuer: &str, subject: &str, now: i64) -> Result<AccountId> {
        // The no-op update makes `RETURNING` answer for an account that already existed.
        let row = self
            .client()
            .await?
            .query_one(
                "INSERT INTO accounts (id, issuer, subject, created_at) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (issuer, subject) DO UPDATE SET issuer = EXCLUDED.issuer
                 RETURNING id",
                &[&uuid::Uuid::new_v4().to_string(), &issuer, &subject, &now],
            )
            .await
            .map_err(failed)?;
        Ok(AccountId(row.get(0)))
    }

    async fn find_account(&self, issuer: &str, subject: &str) -> Result<Option<AccountId>> {
        Ok(self
            .client()
            .await?
            .query_opt(
                "SELECT id FROM accounts WHERE issuer = $1 AND subject = $2",
                &[&issuer, &subject],
            )
            .await
            .map_err(failed)?
            .map(|row| AccountId(row.get(0))))
    }

    async fn delete_account(&self, account: &AccountId, now: i64) -> Result<Option<Deleted>> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        let Some(deleted) = delete_account(&tx, account, now).await? else {
            return Ok(None);
        };
        write_entry(
            &tx,
            &Entry::new(
                now,
                Closed::AccountDeleted {
                    account: account.0.clone(),
                },
            ),
        )
        .await?;
        tx.commit().await.map_err(failed)?;
        Ok(Some(deleted))
    }

    async fn deleted_credential(&self, credential: &TokenHash, now: i64) -> Result<bool> {
        Ok(self
            .client()
            .await?
            .query_opt(
                "SELECT 1 FROM deleted_credentials WHERE hash = $1 AND expires_at > $2",
                &[&bytes(credential), &now],
            )
            .await
            .map_err(failed)?
            .is_some())
    }

    async fn add_usage(&self, deltas: &[UsageDelta], now: i64) -> Result<()> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        for delta in deltas {
            let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
            // An account deleted since it was counted adds nothing.
            tx.execute(
                "INSERT INTO usage_days (account, day, relay_bytes, peak_streams, sync_bytes)
                 SELECT $1, $2, $3, $4, $5 WHERE EXISTS (SELECT 1 FROM accounts WHERE id = $1)
                 ON CONFLICT (account, day) DO UPDATE SET
                     relay_bytes = usage_days.relay_bytes + EXCLUDED.relay_bytes,
                     peak_streams = GREATEST(usage_days.peak_streams, EXCLUDED.peak_streams),
                     sync_bytes = usage_days.sync_bytes + EXCLUDED.sync_bytes",
                &[
                    &delta.account.0,
                    &delta.day,
                    &n(delta.relay_bytes),
                    &n(delta.peak_streams),
                    &n(delta.sync_bytes),
                ],
            )
            .await
            .map_err(failed)?;
            if delta.devices.is_empty() {
                continue;
            }
            let devices: Vec<&str> = delta.devices.iter().map(DeviceId::as_str).collect();
            tx.execute(
                "INSERT INTO usage_devices (account, day, device)
                 SELECT $1, $2, d.id FROM devices d
                     WHERE d.account = $1 AND d.id = ANY($3)
                 ON CONFLICT DO NOTHING",
                &[&delta.account.0, &delta.day, &devices],
            )
            .await
            .map_err(failed)?;
            tx.execute(
                "UPDATE usage_days SET active_devices = (
                     SELECT count(*) FROM usage_devices WHERE account = $1 AND day = $2)
                 WHERE account = $1 AND day = $2",
                &[&delta.account.0, &delta.day],
            )
            .await
            .map_err(failed)?;
        }
        let today = crate::usage::day_of(now);
        tx.execute("DELETE FROM usage_devices WHERE day < $1", &[&(today - 1)])
            .await
            .map_err(failed)?;
        tx.execute(
            "DELETE FROM usage_days WHERE day < $1",
            &[&(today - crate::usage::USAGE_RETENTION_DAYS)],
        )
        .await
        .map_err(failed)?;
        tx.commit().await.map_err(failed)
    }

    async fn usage(&self, from: i64, to: i64) -> Result<Vec<UsageDay>> {
        let rows = self
            .client()
            .await?
            .query(
                "SELECT account, day, relay_bytes, peak_streams, sync_bytes, active_devices
                 FROM usage_days WHERE day BETWEEN $1 AND $2 ORDER BY day, account",
                &[&from, &to],
            )
            .await
            .map_err(failed)?;
        Ok(rows.iter().map(usage_day).collect())
    }

    async fn account_usage(&self, account: &AccountId) -> Result<Vec<UsageDay>> {
        let rows = self
            .client()
            .await?
            .query(
                "SELECT account, day, relay_bytes, peak_streams, sync_bytes, active_devices
                 FROM usage_days WHERE account = $1 ORDER BY day",
                &[&account.0],
            )
            .await
            .map_err(failed)?;
        Ok(rows.iter().map(usage_day).collect())
    }

    async fn sync_bytes(&self, account: &AccountId) -> Result<u64> {
        let row = self
            .client()
            .await?
            .query_one(
                "SELECT COALESCE(SUM(octet_length(body)), 0)::BIGINT FROM sync_records
                 WHERE account = $1 AND body IS NOT NULL",
                &[&account.0],
            )
            .await
            .map_err(failed)?;
        Ok(u64::try_from(row.get::<_, i64>(0)).unwrap_or(0))
    }

    async fn put_login(&self, login: PendingLogin, now: i64) -> Result<()> {
        self.client()
            .await?
            .execute(
                "WITH lapsed AS (DELETE FROM pending_logins WHERE expires_at <= $7)
                 INSERT INTO pending_logins
                     (state, nonce, provider_verifier, device_challenge, device_redirect,
                      expires_at, confirm)
                 VALUES ($1, $2, $3, $4, $5, $6, $8)",
                &[
                    &bytes(&login.state),
                    &bytes(&login.nonce),
                    &login.provider_verifier.expose(),
                    &login.device_challenge,
                    &login.device_redirect,
                    &login.expires_at,
                    &now,
                    &login.confirm,
                ],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn take_login(&self, state: &TokenHash) -> Result<Option<PendingLogin>> {
        let row = self
            .client()
            .await?
            .query_opt(
                "DELETE FROM pending_logins WHERE state = $1
                 RETURNING nonce, provider_verifier, device_challenge, device_redirect,
                           expires_at, confirm",
                &[&bytes(state)],
            )
            .await
            .map_err(failed)?;
        row.map(|row| {
            Ok(PendingLogin {
                state: *state,
                nonce: hash(&row, 0)?,
                provider_verifier: Secret::new(row.get::<_, String>(1)),
                device_challenge: row.get(2),
                device_redirect: row.get(3),
                expires_at: row.get(4),
                confirm: row.get(5),
            })
        })
        .transpose()
    }

    async fn put_handoff(&self, handoff: Handoff, now: i64) -> Result<()> {
        self.client()
            .await?
            .execute(
                "WITH lapsed AS (DELETE FROM handoffs WHERE expires_at <= $5)
                 INSERT INTO handoffs
                     (code, account, device_challenge, expires_at, confirm, email)
                 VALUES ($1, $2, $3, $4, $6, $7)",
                &[
                    &bytes(&handoff.code),
                    &handoff.account.0,
                    &handoff.device_challenge,
                    &handoff.expires_at,
                    &now,
                    &handoff.confirm,
                    &handoff.email,
                ],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn take_handoff(&self, code: &TokenHash) -> Result<Option<Handoff>> {
        let row = self
            .client()
            .await?
            .query_opt(
                "DELETE FROM handoffs WHERE code = $1
                 RETURNING account, device_challenge, expires_at, confirm, email",
                &[&bytes(code)],
            )
            .await
            .map_err(failed)?;
        Ok(row.map(|row| Handoff {
            code: *code,
            account: AccountId(row.get(0)),
            device_challenge: row.get(1),
            expires_at: row.get(2),
            confirm: row.get(3),
            email: row.get(4),
        }))
    }

    async fn add_device(&self, device: Device, issued: Issued) -> Result<()> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        tx.execute(
            "INSERT INTO devices (id, account, name, kind, platform, created_at)
             VALUES ($1, $2, $3, $4, $5, $6)",
            &[
                &device.id.as_str(),
                &device.account.0,
                &device.name,
                &spelled(&device.kind)?,
                &spelled(&device.platform)?,
                &device.created_at,
            ],
        )
        .await
        .map_err(failed)?;
        issue(&tx, &device.id, &issued).await?;
        tx.commit().await.map_err(failed)
    }

    async fn access(&self, access: &TokenHash) -> Result<Option<(Device, i64)>> {
        let client = self.client().await?;
        let Some(row) = client
            .query_opt(
                &format!(
                    "SELECT {DEVICE}, a.expires_at, a.used FROM access_credentials a
                     JOIN devices d ON d.id = a.device WHERE a.hash = $1"
                ),
                &[&bytes(access)],
            )
            .await
            .map_err(failed)?
        else {
            return Ok(None);
        };
        if row.get::<_, bool>(10) {
            return Ok(Some((device(&row)?, row.get(9))));
        }
        // Its first use, so a second round trip that claims it. A retry holds the row's lock while
        // it decides, so this waits for it; if the retry dropped the credential, this finds
        // nothing, and the read above, which saw it, does not count.
        let row = client
            .query_opt(
                &format!(
                    "WITH claimed AS (
                         UPDATE access_credentials SET used = TRUE WHERE hash = $1
                         RETURNING device, expires_at
                     )
                     SELECT {DEVICE}, a.expires_at FROM claimed a JOIN devices d ON d.id = a.device"
                ),
                &[&bytes(access)],
            )
            .await
            .map_err(failed)?;
        row.map(|row| Ok((device(&row)?, row.get(9)))).transpose()
    }

    async fn rotate(&self, refresh: &TokenHash, issued: Issued, now: i64) -> Result<Rotation> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        // Both rows locked: a second rotation with the same credential waits here, then finds
        // it spent; a revocation waits, or is waited for.
        let Some(row) = tx
            .query_opt(
                &format!(
                    "SELECT {DEVICE}, r.expires_at, r.spent_at, r.retried, r.successor_access,
                            (s.hash IS NOT NULL AND s.spent_at IS NULL)
                     FROM refresh_credentials r
                     JOIN devices d ON d.id = r.device
                     LEFT JOIN refresh_credentials s ON s.hash = r.successor_refresh
                     WHERE r.hash = $1
                     FOR UPDATE OF r, d"
                ),
                &[&bytes(refresh)],
            )
            .await
            .map_err(failed)?
        else {
            return Ok(Rotation::Unknown);
        };
        let device = device(&row)?;
        let expires_at: i64 = row.get(9);
        let spent_at: Option<i64> = row.get(10);
        let retried: bool = row.get(11);
        let successor_access: Option<Vec<u8>> = row.get(12);
        // False when the successor refresh is gone: then it is not a retry.
        let successor_unspent: bool = row.get(13);
        let may_retry = device.revoked.is_none()
            && successor_unspent
            && spent_at.is_some_and(|at| !retried && now - at < crate::REFRESH_RETRY_MS);
        let retry = match successor_access.filter(|_| may_retry) {
            // Locked, so a request's first use of it (`access`) waits until this is decided, or
            // this waits for that. PostgreSQL cannot lock the nullable side of an outer join, so
            // it is read on its own.
            Some(successor) => tx
                .query_opt(
                    "SELECT used FROM access_credentials WHERE hash = $1 FOR UPDATE",
                    &[&successor],
                )
                .await
                .map_err(failed)?
                .is_some_and(|row| !row.get::<_, bool>(0)),
            None => false,
        };
        let outcome = if device.revoked.is_some() {
            Rotation::Revoked
        } else if retry {
            // The device never had what was issued in its place: drop it, and issue again. The
            // successor refresh was read under the device's lock, which every rotation of this
            // device takes, so it cannot be traded in meanwhile; the successor access is locked.
            tx.execute(
                "DELETE FROM refresh_credentials WHERE hash = (
                     SELECT successor_refresh FROM refresh_credentials WHERE hash = $1)",
                &[&bytes(refresh)],
            )
            .await
            .map_err(failed)?;
            tx.execute(
                "DELETE FROM access_credentials WHERE hash = (
                     SELECT successor_access FROM refresh_credentials WHERE hash = $1)",
                &[&bytes(refresh)],
            )
            .await
            .map_err(failed)?;
            issue(&tx, &device.id, &issued).await?;
            tx.execute(
                "UPDATE refresh_credentials
                 SET retried = TRUE, successor_refresh = $2, successor_access = $3
                 WHERE hash = $1",
                &[
                    &bytes(refresh),
                    &bytes(&issued.refresh),
                    &bytes(&issued.access),
                ],
            )
            .await
            .map_err(failed)?;
            Rotation::Retried(device)
        } else if spent_at.is_some() {
            tx.execute(
                "UPDATE devices SET revoked_at = $2, revoked_reason = $3 WHERE id = $1",
                &[
                    &device.id.as_str(),
                    &now,
                    &reason_spelled(RevokeReason::RefreshReused),
                ],
            )
            .await
            .map_err(failed)?;
            write_entry(
                &tx,
                &Entry::new(
                    now,
                    Closed::DevicesRevoked {
                        account: device.account.0.clone(),
                        devices: vec![device.id.as_str().to_owned()],
                        reason: journal::Reason::RefreshReused,
                    },
                ),
            )
            .await?;
            Rotation::Reused(device.account.clone())
        } else if expires_at <= now {
            Rotation::Expired
        } else {
            tx.execute(
                "UPDATE refresh_credentials
                 SET spent_at = $2, successor_refresh = $3, successor_access = $4
                 WHERE hash = $1",
                &[
                    &bytes(refresh),
                    &now,
                    &bytes(&issued.refresh),
                    &bytes(&issued.access),
                ],
            )
            .await
            .map_err(failed)?;
            issue(&tx, &device.id, &issued).await?;
            // What can no longer matter: lapsed access, and spent refresh credentials past the
            // time they would have lapsed anyway, so presenting one is plain `Expired`.
            tx.execute(
                "DELETE FROM access_credentials WHERE device = $1 AND expires_at <= $2",
                &[&device.id.as_str(), &now],
            )
            .await
            .map_err(failed)?;
            tx.execute(
                "DELETE FROM refresh_credentials
                 WHERE device = $1 AND spent_at IS NOT NULL AND expires_at <= $2",
                &[&device.id.as_str(), &now],
            )
            .await
            .map_err(failed)?;
            Rotation::Rotated(device)
        };
        tx.commit().await.map_err(failed)?;
        Ok(outcome)
    }

    async fn seen(&self, device: &DeviceId, now: i64) -> Result<()> {
        self.client()
            .await?
            .execute(
                "UPDATE devices SET last_seen_at = $2
                 WHERE id = $1
                   AND (last_seen_at IS NULL OR last_seen_at <= $2::BIGINT - $3::BIGINT)",
                &[&device.as_str(), &now, &SEEN_RESOLUTION_MS],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn devices(&self, account: &AccountId) -> Result<Vec<Device>> {
        self.client()
            .await?
            .query(
                &format!("SELECT {DEVICE} FROM devices d WHERE d.account = $1"),
                &[&account.0],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(device)
            .collect()
    }

    async fn signed_in_devices(&self, account: &AccountId, now: i64) -> Result<usize> {
        let row = self
            .client()
            .await?
            .query_one(
                "SELECT count(*) FROM devices d
                 WHERE d.account = $1 AND d.revoked_at IS NULL AND EXISTS (
                     SELECT 1 FROM refresh_credentials r
                     WHERE r.device = d.id AND r.spent_at IS NULL AND r.expires_at > $2
                 )",
                &[&account.0, &now],
            )
            .await
            .map_err(failed)?;
        let count: i64 = row.get(0);
        Ok(usize::try_from(count).unwrap_or(usize::MAX))
    }

    async fn revoke(
        &self,
        account: &AccountId,
        device: &DeviceId,
        revoked: Revoked,
    ) -> Result<bool> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        let found = tx
            .query_opt(
                "SELECT 1 FROM devices WHERE id = $1 AND account = $2 FOR UPDATE",
                &[&device.as_str(), &account.0],
            )
            .await
            .map_err(failed)?;
        if found.is_none() {
            return Ok(false);
        }
        // An earlier revocation, and its reason, stand.
        let newly =
            revoke_devices(&tx, account, Some(&[device.as_str().to_owned()]), revoked).await?;
        if !newly.is_empty() {
            write_entry(
                &tx,
                &Entry::new(
                    revoked.at,
                    Closed::DevicesRevoked {
                        account: account.0.clone(),
                        devices: newly,
                        reason: revoked.reason.into(),
                    },
                ),
            )
            .await?;
        }
        tx.commit().await.map_err(failed)?;
        Ok(true)
    }

    async fn revoke_account(
        &self,
        issuer: &str,
        subject: &str,
        revoked: Revoked,
    ) -> Result<Option<usize>> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        let Some(row) = tx
            .query_opt(
                "SELECT id FROM accounts WHERE issuer = $1 AND subject = $2 FOR UPDATE",
                &[&issuer, &subject],
            )
            .await
            .map_err(failed)?
        else {
            return Ok(None);
        };
        let account = AccountId(row.get(0));
        let newly = revoke_devices(&tx, &account, None, revoked).await?;
        let count = newly.len();
        if !newly.is_empty() {
            write_entry(
                &tx,
                &Entry::new(
                    revoked.at,
                    Closed::DevicesRevoked {
                        account: account.0.clone(),
                        devices: newly,
                        reason: revoked.reason.into(),
                    },
                ),
            )
            .await?;
        }
        tx.commit().await.map_err(failed)?;
        Ok(Some(count))
    }

    async fn add_host(&self, host: Host) -> Result<()> {
        self.client()
            .await?
            .execute(
                "INSERT INTO hosts (id, account, device, name, created_at)
                 VALUES ($1, $2, $3, $4, $5)",
                &[
                    &host.id.as_str(),
                    &host.account.0,
                    &host.device.as_str(),
                    &host.name,
                    &host.created_at,
                ],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn rebind_host(
        &self,
        account: &AccountId,
        id: &HostId,
        device: &DeviceId,
        name: &str,
    ) -> Result<Option<Host>> {
        let row = self
            .client()
            .await?
            .query_opt(
                &format!(
                    "WITH h AS (
                         UPDATE hosts SET device = $3, name = $4, protocol_minor = NULL
                         WHERE id = $1 AND account = $2 AND removed_at IS NULL
                         RETURNING *
                     )
                     SELECT {HOST} FROM h JOIN devices hd ON hd.id = h.device"
                ),
                &[&id.as_str(), &account.0, &device.as_str(), &name],
            )
            .await
            .map_err(failed)?;
        row.map(|row| host(&row)).transpose()
    }

    async fn host(&self, account: &AccountId, id: &HostId) -> Result<Option<Host>> {
        let row = self
            .client()
            .await?
            .query_opt(
                &format!(
                    "SELECT {HOST} FROM hosts h JOIN devices hd ON hd.id = h.device
                     WHERE h.id = $1 AND h.account = $2 AND h.removed_at IS NULL"
                ),
                &[&id.as_str(), &account.0],
            )
            .await
            .map_err(failed)?;
        row.map(|row| host(&row)).transpose()
    }

    async fn note_host_protocol(
        &self,
        account: &AccountId,
        id: &HostId,
        minor: Option<u16>,
    ) -> Result<()> {
        self.client()
            .await?
            .execute(
                "UPDATE hosts SET protocol_minor = $3
                 WHERE id = $1 AND account = $2 AND removed_at IS NULL",
                &[&id.as_str(), &account.0, &minor.map(i32::from)],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn hosts(&self, account: &AccountId) -> Result<Vec<Host>> {
        self.client()
            .await?
            .query(
                &format!(
                    "SELECT {HOST} FROM hosts h JOIN devices hd ON hd.id = h.device
                     WHERE h.account = $1 AND h.removed_at IS NULL"
                ),
                &[&account.0],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(host)
            .collect()
    }

    async fn put_offer(&self, offer: HostOffer, now: i64) -> Result<()> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        tx.execute(
            "DELETE FROM host_offers WHERE host = $1 OR expires_at <= $2",
            &[&offer.host.as_str(), &now],
        )
        .await
        .map_err(failed)?;
        tx.execute(
            "INSERT INTO host_offers (secret, code, host, account, expires_at)
             VALUES ($1, $2, $3, $4, $5)",
            &[
                &bytes(&offer.secret),
                &bytes(&offer.code),
                &offer.host.as_str(),
                &offer.account.0,
                &offer.expires_at,
            ],
        )
        .await
        .map_err(failed)?;
        tx.commit().await.map_err(failed)
    }

    async fn redeem_offer(
        &self,
        account: &AccountId,
        key: &TokenHash,
        now: i64,
    ) -> Result<Redemption> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        let taken = tx
            .query_opt(
                "DELETE FROM host_offers
                 WHERE account = $1 AND (secret = $2 OR code = $2)
                   AND expires_at > $3 AND misses < $4
                 RETURNING secret, code, host, expires_at",
                &[&account.0, &bytes(key), &now, &MAX_OFFER_MISSES],
            )
            .await
            .map_err(failed)?;
        let redemption = match taken {
            Some(row) => Redemption::Taken(HostOffer {
                secret: hash(&row, 0)?,
                code: hash(&row, 1)?,
                host: HostId::new(row.get::<_, String>(2)).map_err(failed)?,
                account: account.clone(),
                expires_at: row.get(3),
            }),
            None => {
                tx.execute(
                    "UPDATE host_offers SET misses = misses + 1
                     WHERE account = $1 AND expires_at > $2 AND misses < $3",
                    &[&account.0, &now, &MAX_OFFER_MISSES],
                )
                .await
                .map_err(failed)?;
                Redemption::Missed
            }
        };
        tx.commit().await.map_err(failed)?;
        Ok(redemption)
    }

    async fn add_grant(&self, grant: GrantRecord) -> Result<()> {
        self.client()
            .await?
            .execute(
                "INSERT INTO grants (id, account, host, device, requested, scopes, projects,
                                     status, created_at, expires_at, decided_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
                &[
                    &grant.id.as_str(),
                    &grant.account.0,
                    &grant.host.as_str(),
                    &grant.device.as_str(),
                    &scopes_spelled(&grant.requested)?,
                    &scopes_spelled(&grant.scopes)?,
                    &projects_spelled(grant.projects.as_ref())?,
                    &status_spelled(grant.status),
                    &grant.created_at,
                    &grant.expires_at,
                    &grant.decided_at,
                ],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn grants(&self, account: &AccountId, filter: GrantFilter) -> Result<Vec<GrantView>> {
        let (column, id) = match &filter {
            GrantFilter::One(id) => ("g.id", id.as_str()),
            GrantFilter::OfHost(host) => ("g.host", host.as_str()),
            GrantFilter::ForDevice(device) => ("g.device", device.as_str()),
            // Every grant has its account in `g.account`, which the query matches already.
            GrantFilter::All => ("g.account", account.0.as_str()),
        };
        self.client()
            .await?
            .query(
                &format!(
                    "SELECT {GRANT} FROM grants g
                     JOIN hosts h ON h.id = g.host JOIN devices d ON d.id = g.device
                     WHERE g.account = $1 AND {column} = $2
                     ORDER BY g.created_at DESC"
                ),
                &[&account.0, &id],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(grant_view)
            .collect()
    }

    async fn decide(
        &self,
        account: &AccountId,
        id: &GrantId,
        decision: Decision,
        now: i64,
    ) -> Result<Option<GrantRecord>> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        let (status, scopes, projects) = match &decision {
            Decision::Approve { scopes, projects } => {
                (GrantStatus::Approved, scopes.clone(), Some(projects))
            }
            Decision::Deny => (GrantStatus::Denied, BTreeSet::new(), None),
        };
        // Answers on one host take turns, so two approvals for the same device cannot both stand.
        // The grant's row is then locked by the update: a revocation or another answer to it
        // waits, and finds it no longer pending.
        tx.execute(
            "SELECT 1 FROM hosts WHERE id = (SELECT host FROM grants WHERE id = $1) FOR UPDATE",
            &[&id.as_str()],
        )
        .await
        .map_err(failed)?;
        let Some(row) = tx
            .query_opt(
                &format!(
                    "WITH g AS (
                         UPDATE grants SET status = $3, scopes = $4, projects = $5,
                                           decided_at = $6
                         WHERE id = $1 AND account = $2 AND status = 'pending'
                           AND expires_at > $6
                         RETURNING *
                     )
                     SELECT {GRANT} FROM g
                     JOIN hosts h ON h.id = g.host JOIN devices d ON d.id = g.device"
                ),
                &[
                    &id.as_str(),
                    &account.0,
                    &status_spelled(status),
                    &scopes_spelled(&scopes)?,
                    &projects_spelled(projects)?,
                    &now,
                ],
            )
            .await
            .map_err(failed)?
        else {
            return Ok(None);
        };
        let grant = grant_view(&row)?.grant;
        if status == GrantStatus::Approved {
            tx.execute(
                "UPDATE grants SET status = 'revoked', decided_at = $4
                 WHERE host = $1 AND device = $2 AND status = 'approved' AND id <> $3",
                &[
                    &grant.host.as_str(),
                    &grant.device.as_str(),
                    &id.as_str(),
                    &now,
                ],
            )
            .await
            .map_err(failed)?;
        }
        tx.commit().await.map_err(failed)?;
        Ok(Some(grant))
    }

    async fn revoke_grant(&self, account: &AccountId, id: &GrantId, now: i64) -> Result<bool> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        let Some(open) = revoke_grant(&tx, account, id, now).await? else {
            return Ok(false);
        };
        if open {
            write_entry(
                &tx,
                &Entry::new(
                    now,
                    Closed::GrantRevoked {
                        account: account.0.clone(),
                        grant: id.as_str().to_owned(),
                    },
                ),
            )
            .await?;
        }
        tx.commit().await.map_err(failed)?;
        Ok(true)
    }

    async fn remove_host(&self, account: &AccountId, id: &HostId, now: i64) -> Result<bool> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        let removed = remove_host(&tx, account, id, now).await?;
        if removed {
            write_entry(
                &tx,
                &Entry::new(
                    now,
                    Closed::HostRemoved {
                        account: account.0.clone(),
                        host: id.as_str().to_owned(),
                    },
                ),
            )
            .await?;
        }
        tx.commit().await.map_err(failed)?;
        Ok(removed)
    }

    async fn put_link(&self, place: LinkPlace) -> Result<()> {
        self.client()
            .await?
            .execute(
                "INSERT INTO relay_links (host, instance, link, seen_at) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (host) DO UPDATE
                 SET instance = EXCLUDED.instance, link = EXCLUDED.link,
                     seen_at = EXCLUDED.seen_at",
                &[
                    &place.host.as_str(),
                    &place.instance,
                    &place.link,
                    &place.seen_at,
                ],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn link_place(&self, host: &HostId) -> Result<Option<LinkPlace>> {
        let row = self
            .client()
            .await?
            .query_opt(
                "SELECT host, instance, link, seen_at FROM relay_links WHERE host = $1",
                &[&host.as_str()],
            )
            .await
            .map_err(failed)?;
        row.map(|row| link_place(&row)).transpose()
    }

    async fn keep_links(&self, instance: &str, now: i64) -> Result<Vec<LinkPlace>> {
        self.client()
            .await?
            .query(
                "UPDATE relay_links SET seen_at = $2 WHERE instance = $1
                 RETURNING host, instance, link, seen_at",
                &[&instance, &now],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(link_place)
            .collect()
    }

    async fn signal(&self, signal: Signal) -> Result<()> {
        self.client()
            .await?
            .execute(
                "SELECT pg_notify($1, $2)",
                &[&SIGNAL_CHANNEL, &signal.encode()],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    fn signals(&self) -> broadcast::Receiver<Signal> {
        let mut listeners = self.listeners.lock().unwrap();
        if let Some(sender) = &*listeners {
            return sender.subscribe();
        }
        // The first listener exists before the task that serves it starts, or the task could
        // find nobody listening and stop at once.
        let (sender, first) = broadcast::channel(SIGNALS_KEPT);
        tokio::spawn(listen(
            self.config.clone(),
            Arc::clone(&self.listeners),
            sender.clone(),
        ));
        *listeners = Some(sender);
        first
    }

    async fn pending_on_links(&self, instance: &str, now: i64) -> Result<Vec<(HostId, GrantId)>> {
        self.client()
            .await?
            .query(
                "SELECT g.host, g.id FROM grants g JOIN relay_links l ON l.host = g.host
                 WHERE l.instance = $1 AND g.status = 'pending' AND g.expires_at > $2",
                &[&instance, &now],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(|row| {
                Ok((
                    HostId::new(row.get::<_, String>(0)).map_err(failed)?,
                    GrantId::new(row.get::<_, String>(1)).map_err(failed)?,
                ))
            })
            .collect()
    }

    async fn drop_link(&self, host: &HostId, link: &str) -> Result<()> {
        self.client()
            .await?
            .execute(
                "DELETE FROM relay_links WHERE host = $1 AND link = $2",
                &[&host.as_str(), &link],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn take_allowance(
        &self,
        gate: &str,
        key: &TokenHash,
        per_minute: u32,
        now: i64,
    ) -> Result<Allowance> {
        let per_minute = f64::from(per_minute.max(1));
        // As `records::refilled`: every expression of the update reads the row as it was.
        let row = self
            .client()
            .await?
            .query_one(
                "INSERT INTO rate_limits AS r (gate, key, tokens, at, taken)
                 VALUES ($1, $2, $3::float8 - 1, $4, TRUE)
                 ON CONFLICT (gate, key) DO UPDATE SET
                     tokens = LEAST($3::float8, r.tokens + GREATEST(0, $4 - r.at) * $3::float8 / 60000.0::float8)
                         - CASE WHEN LEAST($3::float8, r.tokens + GREATEST(0, $4 - r.at) * $3::float8 / 60000.0::float8)
                                     >= 1 THEN 1 ELSE 0 END,
                     taken = LEAST($3::float8, r.tokens + GREATEST(0, $4 - r.at) * $3::float8 / 60000.0::float8) >= 1,
                     at = GREATEST(r.at, $4)
                 RETURNING taken, tokens",
                &[&gate, &bytes(key), &per_minute, &now],
            )
            .await
            .map_err(failed)?;
        Ok(allowance(row.get(0), row.get(1), per_minute))
    }

    async fn return_allowance(&self, gate: &str, key: &TokenHash, per_minute: u32) -> Result<()> {
        let per_minute = f64::from(per_minute.max(1));
        self.client()
            .await?
            .execute(
                "UPDATE rate_limits SET tokens = LEAST($3::float8, tokens + 1)
                 WHERE gate = $1 AND key = $2",
                &[&gate, &bytes(key), &per_minute],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn sweep_allowances(&self, before: i64) -> Result<()> {
        self.client()
            .await?
            .execute("DELETE FROM rate_limits WHERE at < $1", &[&before])
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn save_push_token(
        &self,
        account: &AccountId,
        device: &DeviceId,
        platform: &str,
        token: &str,
        minor: u16,
        now: i64,
    ) -> Result<bool> {
        let phone = spelled(&DeviceKind::Phone)?;
        let row = self
            .client()
            .await?
            .query_opt(
                "INSERT INTO push_tokens (device, account, platform, token, updated_at, minor)
                 SELECT id, account, $3, $4, $5, $7 FROM devices
                 WHERE id = $1 AND account = $2 AND kind = $6 AND revoked_at IS NULL
                 ON CONFLICT (device) DO UPDATE SET
                     platform = EXCLUDED.platform,
                     token = EXCLUDED.token,
                     updated_at = EXCLUDED.updated_at,
                     minor = EXCLUDED.minor,
                     account = EXCLUDED.account
                 RETURNING device",
                &[
                    &device.as_str(),
                    &account.0,
                    &platform,
                    &token,
                    &now,
                    &phone,
                    &i32::from(minor),
                ],
            )
            .await
            .map_err(failed)?;
        Ok(row.is_some())
    }

    async fn notification_preferences(
        &self,
        account: &AccountId,
    ) -> Result<NotificationPreferences> {
        let row = self
            .client()
            .await?
            .query_opt(
                "SELECT muted, task, review, failure, desktop_update, workflow, agent,
                        agent_finished, new_device
                 FROM notification_preferences WHERE account = $1",
                &[&account.0],
            )
            .await
            .map_err(failed)?;
        Ok(match row {
            Some(row) => NotificationPreferences {
                muted: row.get(0),
                task: row.get(1),
                review: row.get(2),
                failure: row.get(3),
                desktop_update: row.get(4),
                workflow: row.get(5),
                agent: Some(row.get(6)),
                agent_finished: Some(row.get(7)),
                device: Some(row.get(8)),
            },
            None => NotificationPreferences::default(),
        })
    }

    async fn set_notification_preferences(
        &self,
        account: &AccountId,
        preferences: &NotificationPreferences,
    ) -> Result<()> {
        self.client()
            .await?
            .execute(
                "INSERT INTO notification_preferences
                     (account, muted, task, review, failure, desktop_update, workflow, agent,
                      agent_finished, new_device)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, COALESCE($8, TRUE), COALESCE($9, TRUE),
                         COALESCE($10, TRUE))
                 ON CONFLICT (account) DO UPDATE SET
                     muted = EXCLUDED.muted,
                     task = EXCLUDED.task,
                     review = EXCLUDED.review,
                     failure = EXCLUDED.failure,
                     desktop_update = EXCLUDED.desktop_update,
                     workflow = EXCLUDED.workflow,
                     agent = COALESCE($8, notification_preferences.agent),
                     agent_finished = COALESCE($9, notification_preferences.agent_finished),
                     new_device = COALESCE($10, notification_preferences.new_device)",
                &[
                    &account.0,
                    &preferences.muted,
                    &preferences.task,
                    &preferences.review,
                    &preferences.failure,
                    &preferences.desktop_update,
                    &preferences.workflow,
                    &preferences.agent,
                    &preferences.agent_finished,
                    &preferences.device,
                ],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn accept_notice(
        &self,
        account: &AccountId,
        notice: &IncomingNotice,
        now: i64,
    ) -> Result<NoticeRecord> {
        let phone = spelled(&DeviceKind::Phone)?;
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        tx.execute(
            "DELETE FROM mobile_notices WHERE account = $1 AND expires_at <= $2",
            &[&account.0, &now],
        )
        .await
        .map_err(failed)?;
        let open: i64 = tx
            .query_one(
                "SELECT COUNT(*) FROM mobile_notice_deliveries d
                 JOIN mobile_notices n ON n.id = d.notice
                 WHERE n.account = $1 AND d.state IN ('queued', 'sending')",
                &[&account.0],
            )
            .await
            .map_err(failed)?
            .get(0);
        let suppressed = notice.suppressed || open >= OPEN_NOTICE_CAP as i64;
        let inserted = tx
            .query_opt(
                "INSERT INTO mobile_notices
                     (id, account, event_key, category, kind, title, body, created_at, expires_at, suppressed,
                      run_id, step_id, host_id, workspace_id, terminal_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
                 ON CONFLICT (account, event_key) DO NOTHING
                 RETURNING id, suppressed",
                &[
                    &notice.id,
                    &account.0,
                    &notice.event_key,
                    &notice.category,
                    &notice.kind,
                    &notice.title,
                    &notice.body,
                    &now,
                    &notice.expires_at,
                    &suppressed,
                    &notice.run_id,
                    &notice.step_id,
                    &notice.host_id,
                    &notice.workspace_id,
                    &notice.terminal_id,
                ],
            )
            .await
            .map_err(failed)?;
        let Some(row) = inserted else {
            let existing = tx
                .query_one(
                    "SELECT id, suppressed FROM mobile_notices
                     WHERE account = $1 AND event_key = $2",
                    &[&account.0, &notice.event_key],
                )
                .await
                .map_err(failed)?;
            tx.commit().await.map_err(failed)?;
            return Ok(NoticeRecord {
                id: existing.get(0),
                fresh: false,
                suppressed: existing.get(1),
            });
        };
        if !notice.suppressed && open >= OPEN_NOTICE_CAP as i64 {
            tracing::warn!(
                account = %account.0,
                count = open,
                "notice cap dropped a notice"
            );
        }
        if !row.get::<_, bool>(1) {
            tx.execute(
                "INSERT INTO mobile_notice_deliveries (notice, device, state, queued_at, expires_at)
                 SELECT $1, d.id, 'queued', $2, $3 FROM devices d
                 WHERE d.account = $4 AND d.kind = $5 AND d.revoked_at IS NULL
                   AND ($6 = 0 OR EXISTS (SELECT 1 FROM push_tokens t
                                          WHERE t.device = d.id AND t.minor >= $6))",
                &[
                    &notice.id,
                    &now,
                    &notice.expires_at,
                    &account.0,
                    &phone,
                    &i32::from(notice.since),
                ],
            )
            .await
            .map_err(failed)?;
        }
        tx.commit().await.map_err(failed)?;
        Ok(NoticeRecord {
            id: notice.id.clone(),
            fresh: true,
            suppressed,
        })
    }

    async fn prepare_flush(&self, account: &AccountId, now: i64) -> Result<Vec<NoticeToSend>> {
        let prefs = self.notification_preferences(account).await?;
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        tx.execute(
            "UPDATE mobile_notice_deliveries AS d SET state = 'expired'
             FROM mobile_notices n
             WHERE d.notice = n.id AND n.account = $1 AND d.expires_at <= $2
               AND d.state IN ('queued', 'sending')",
            &[&account.0, &now],
        )
        .await
        .map_err(failed)?;
        let stale = now.saturating_sub(CLAIM_LEASE_MS);
        tx.execute(
            "UPDATE mobile_notice_deliveries AS d
             SET state = 'queued', claimed_at = NULL
             FROM mobile_notices n
             WHERE d.notice = n.id AND n.account = $1 AND d.state = 'sending'
               AND (d.claimed_at IS NULL OR d.claimed_at <= $2)",
            &[&account.0, &stale],
        )
        .await
        .map_err(failed)?;
        // Every kind of notice a switch covers, an agent's two among them.
        let refused = refused_notices(&prefs);
        if !refused.is_empty() {
            tx.execute(
                "UPDATE mobile_notice_deliveries AS d SET state = 'dropped'
                 FROM mobile_notices n
                 WHERE d.notice = n.id AND n.account = $1 AND d.state = 'queued'
                   AND n.category || ':' || n.kind = ANY($2)",
                &[&account.0, &refused],
            )
            .await
            .map_err(failed)?;
        }
        let queued = tx
            .query(
                "SELECT d.notice, d.device FROM mobile_notice_deliveries d
                 JOIN mobile_notices n ON n.id = d.notice
                 WHERE n.account = $1 AND d.state = 'queued'
                 ORDER BY d.device, d.queued_at DESC, d.notice DESC",
                &[&account.0],
            )
            .await
            .map_err(failed)?;
        let mut device = String::new();
        let mut kept = 0usize;
        let mut dropped = 0u64;
        for row in &queued {
            let this: String = row.get(1);
            if this != device {
                device = this;
                kept = 0;
            }
            if kept >= FLUSH_CAP {
                let notice: String = row.get(0);
                dropped += tx
                    .execute(
                        "UPDATE mobile_notice_deliveries SET state = 'dropped'
                         WHERE notice = $1 AND device = $2 AND state = 'queued'",
                        &[&notice, &device],
                    )
                    .await
                    .map_err(failed)?;
            } else {
                kept += 1;
            }
        }
        if dropped > 0 {
            tracing::warn!(
                account = %account.0,
                count = dropped,
                "notice flush cap dropped queued notices"
            );
        }
        let rows = tx
            .query(
                "SELECT d.notice, d.device, t.platform, t.token, n.title, n.body, n.category, n.event_key
                 FROM mobile_notice_deliveries d
                 JOIN mobile_notices n ON n.id = d.notice
                 JOIN push_tokens t ON t.device = d.device AND t.account = n.account
                 JOIN devices dev ON dev.id = d.device AND dev.revoked_at IS NULL
                 WHERE n.account = $1 AND d.state = 'queued'
                 ORDER BY d.notice",
                &[&account.0],
            )
            .await
            .map_err(failed)?;
        tx.commit().await.map_err(failed)?;
        let mut ready = Vec::with_capacity(rows.len());
        for row in rows {
            ready.push(NoticeToSend {
                notice_id: row.get(0),
                device: DeviceId::new(row.get::<_, String>(1)).map_err(failed)?,
                platform: row.get(2),
                token: row.get(3),
                title: row.get(4),
                body: row.get(5),
                category: row.get(6),
                event_key: row.get(7),
            });
        }
        Ok(ready)
    }

    async fn claim_delivery(
        &self,
        notice: &str,
        device: &DeviceId,
        now: i64,
    ) -> Result<Option<i64>> {
        let row = self
            .client()
            .await?
            .query_opt(
                "UPDATE mobile_notice_deliveries SET state = 'sending', claimed_at = $3
                 WHERE notice = $1 AND device = $2 AND state = 'queued'
                 RETURNING claimed_at",
                &[&notice, &device.as_str(), &now],
            )
            .await
            .map_err(failed)?;
        Ok(row.map(|row| row.get(0)))
    }

    async fn finish_delivery(
        &self,
        notice: &str,
        device: &DeviceId,
        claimed_at: i64,
        end: DeliveryEnd,
    ) -> Result<()> {
        let state = match end {
            DeliveryEnd::Sent => "sent",
            DeliveryEnd::Again | DeliveryEnd::Gone => "queued",
        };
        let client = self.client().await?;
        let updated = client
            .execute(
                "UPDATE mobile_notice_deliveries SET state = $3,
                     sent_at = CASE WHEN $3 = 'sent' THEN $4 ELSE sent_at END,
                     claimed_at = CASE WHEN $3 = 'queued' THEN NULL ELSE claimed_at END
                 WHERE notice = $1 AND device = $2 AND state = 'sending' AND claimed_at = $5",
                &[
                    &notice,
                    &device.as_str(),
                    &state,
                    &crate::http::now_ms(),
                    &claimed_at,
                ],
            )
            .await
            .map_err(failed)?;
        if end == DeliveryEnd::Gone && updated > 0 {
            client
                .execute(
                    "DELETE FROM push_tokens WHERE device = $1",
                    &[&device.as_str()],
                )
                .await
                .map_err(failed)?;
        }
        Ok(())
    }

    async fn notice_for(&self, account: &AccountId, id: &str) -> Result<Option<NoticePage>> {
        let row = self
            .client()
            .await?
            .query_opt(
                "SELECT id, category, kind, title, body, run_id, step_id, host_id, workspace_id,
                        terminal_id
                 FROM mobile_notices WHERE id = $1 AND account = $2",
                &[&id, &account.0],
            )
            .await
            .map_err(failed)?;
        Ok(row.map(|row| NoticePage {
            id: row.get(0),
            category: row.get(1),
            kind: row.get(2),
            title: row.get(3),
            body: row.get(4),
            run_id: row.get(5),
            step_id: row.get(6),
            host_id: row.get(7),
            workspace_id: row.get(8),
            terminal_id: row.get(9),
        }))
    }

    async fn apply_sync_op(
        &self,
        account: &AccountId,
        host: &HostId,
        op: &SyncOp,
        now: i64,
    ) -> Result<Applied> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        // The account's head row, locked: its ops are applied one at a time, in cursor order.
        tx.execute(
            "INSERT INTO sync_heads (account, head, floor) VALUES ($1, 0, 0)
             ON CONFLICT (account) DO NOTHING",
            &[&account.0],
        )
        .await
        .map_err(failed)?;
        tx.execute(
            "SELECT head FROM sync_heads WHERE account = $1 FOR UPDATE",
            &[&account.0],
        )
        .await
        .map_err(failed)?;
        let nothing = |result| Applied {
            result,
            linked: Vec::new(),
        };
        if let Some(row) = tx
            .query_opt(
                "SELECT revision, cursor FROM sync_ops WHERE account = $1 AND op = $2",
                &[&account.0, &op.op.as_str()],
            )
            .await
            .map_err(failed)?
        {
            tx.commit().await.map_err(failed)?;
            return Ok(nothing(OpResult::Applied {
                op: op.op.clone(),
                revision: row.get::<_, i64>(0) as u64,
                cursor: row.get::<_, i64>(1) as u64,
            }));
        }
        let current = tx
            .query_opt(
                &format!("SELECT {RECORD} FROM sync_records r WHERE r.account = $1 AND r.id = $2"),
                &[&account.0, &op.id.as_str()],
            )
            .await
            .map_err(failed)?
            .map(|row| sync_record(&row))
            .transpose()?;
        let project = tx
            .query_opt(
                "SELECT r.deleted, EXISTS (
                     SELECT 1 FROM sync_links l
                     WHERE l.account = r.account AND l.project = r.id AND l.host = $3
                 )
                 FROM sync_records r
                 WHERE r.account = $1 AND r.id = $2 AND r.kind = 'project'",
                &[&account.0, &op.project.as_str(), &host.as_str()],
            )
            .await
            .map_err(failed)?
            .map_or(ProjectState::Missing, |row| ProjectState::Present {
                deleted: row.get(0),
                linked: row.get(1),
            });
        let write = match decide(op, current.as_ref(), project) {
            Verdict::Refused(error) => {
                return Ok(nothing(OpResult::Refused {
                    op: op.op.clone(),
                    error,
                }))
            }
            Verdict::Conflict(current) => {
                return Ok(nothing(OpResult::Conflict {
                    op: op.op.clone(),
                    current,
                }))
            }
            Verdict::Unchanged { revision, cursor } => {
                remember_op(&tx, account, op, revision, cursor, now).await?;
                tx.commit().await.map_err(failed)?;
                return Ok(nothing(OpResult::Applied {
                    op: op.op.clone(),
                    revision,
                    cursor,
                }));
            }
            Verdict::Write(write) => write,
        };
        let body = write
            .body
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(failed)?;
        let cursor = write_sync_record(
            &tx,
            account,
            &SyncWrite {
                kind: op.kind,
                id: &op.id,
                project: &op.project,
                revision: write.revision,
                schema: write.schema,
                body: body.as_deref(),
                revoked: write.revoked,
                deleted: write.deleted,
                outcome: write.outcome,
            },
            host,
            now,
        )
        .await?;
        remember_op(&tx, account, op, write.revision, cursor, now).await?;
        if op.kind == RecordKind::Project && current.is_none() {
            tx.execute(
                "INSERT INTO sync_links (account, project, host, linked_at) VALUES ($1, $2, $3, $4)
                 ON CONFLICT DO NOTHING",
                &[&account.0, &op.id.as_str(), &host.as_str(), &now],
            )
            .await
            .map_err(failed)?;
        }
        if write.cascade {
            let doomed = tx
                .query(
                    "SELECT id, kind, revision, schema FROM sync_records
                     WHERE account = $1 AND project = $2 AND id <> $2 AND NOT deleted
                     ORDER BY id FOR UPDATE",
                    &[&account.0, &op.project.as_str()],
                )
                .await
                .map_err(failed)?;
            for row in doomed {
                let id = SyncId::new(row.get::<_, String>(0)).map_err(failed)?;
                write_sync_record(
                    &tx,
                    account,
                    &SyncWrite {
                        kind: kind_of(row.get(1)),
                        id: &id,
                        project: &op.project,
                        revision: row.get::<_, i64>(2) as u64 + 1,
                        schema: row.get::<_, i32>(3) as u16,
                        body: None,
                        revoked: false,
                        deleted: true,
                        outcome: "deleted",
                    },
                    host,
                    now,
                )
                .await?;
            }
        }
        let linked = tx
            .query(
                "SELECT l.host FROM sync_links l JOIN hosts h ON h.id = l.host
                 WHERE l.account = $1 AND l.project = $2 AND h.removed_at IS NULL",
                &[&account.0, &op.project.as_str()],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(|row| HostId::new(row.get::<_, String>(0)).map_err(failed))
            .collect::<Result<_>>()?;
        tx.commit().await.map_err(failed)?;
        Ok(Applied {
            result: OpResult::Applied {
                op: op.op.clone(),
                revision: write.revision,
                cursor,
            },
            linked,
        })
    }

    async fn sync_pull(
        &self,
        account: &AccountId,
        host: &HostId,
        after: Cursor,
        limit: usize,
    ) -> Result<Pulled> {
        let mut client = self.client().await?;
        // One snapshot for the floor and the records, so pruning between them cannot hide a change.
        let tx = consistent(&mut client).await?;
        let (head, floor) = tx
            .query_opt(
                "SELECT head, floor FROM sync_heads WHERE account = $1",
                &[&account.0],
            )
            .await
            .map_err(failed)?
            .map_or((0, 0), |row| (row.get::<_, i64>(0), row.get::<_, i64>(1)));
        let Ok(after) = i64::try_from(after) else {
            return Ok(Pulled::Expired);
        };
        if after < floor || after > head {
            return Ok(Pulled::Expired);
        }
        let mut records = tx
            .query(
                &format!(
                    "SELECT {RECORD} FROM sync_records r
                     JOIN sync_links l
                       ON l.account = r.account AND l.project = r.project AND l.host = $2
                     WHERE r.account = $1 AND r.cursor > $3
                     ORDER BY r.cursor LIMIT $4"
                ),
                &[&account.0, &host.as_str(), &after, &(limit as i64 + 1)],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(sync_record)
            .collect::<Result<Vec<_>>>()?;
        let more = records.len() > limit;
        records.truncate(limit);
        Ok(Pulled::Page { records, more })
    }

    async fn sync_snapshot(
        &self,
        account: &AccountId,
        host: &HostId,
        project: Option<&SyncId>,
        after: Option<&SyncId>,
        limit: usize,
    ) -> Result<Option<Snapshot>> {
        let mut client = self.client().await?;
        // One snapshot for the head and the records it is the head of.
        let tx = consistent(&mut client).await?;
        let head = tx
            .query_opt(
                "SELECT head FROM sync_heads WHERE account = $1",
                &[&account.0],
            )
            .await
            .map_err(failed)?
            .map_or(0, |row| row.get::<_, i64>(0));
        let project = project.map(SyncId::as_str);
        if let Some(project) = project {
            let linked: bool = tx
                .query_one(
                    "SELECT EXISTS (
                         SELECT 1 FROM sync_links l JOIN sync_records r
                           ON r.account = l.account AND r.id = l.project AND r.kind = 'project'
                              AND NOT r.pruned
                         WHERE l.account = $1 AND l.project = $2 AND l.host = $3
                     )",
                    &[&account.0, &project, &host.as_str()],
                )
                .await
                .map_err(failed)?
                .get(0);
            if !linked {
                return Ok(None);
            }
        }
        let mut records = tx
            .query(
                &format!(
                    "SELECT {RECORD} FROM sync_records r
                     JOIN sync_links l
                       ON l.account = r.account AND l.project = r.project AND l.host = $2
                     WHERE r.account = $1 AND NOT r.pruned
                       AND ($3::TEXT IS NULL OR r.project = $3)
                       AND ($4::TEXT IS NULL OR r.id > $4)
                     ORDER BY r.id LIMIT $5"
                ),
                &[
                    &account.0,
                    &host.as_str(),
                    &project,
                    &after.map(SyncId::as_str),
                    &(limit as i64 + 1),
                ],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(sync_record)
            .collect::<Result<Vec<_>>>()?;
        let more = records.len() > limit;
        records.truncate(limit);
        Ok(Some(Snapshot {
            records,
            head: head as u64,
            more,
        }))
    }

    async fn sync_projects(&self, account: &AccountId, host: &HostId) -> Result<Vec<SyncProject>> {
        self.client()
            .await?
            .query(
                &format!(
                    "SELECT {RECORD}, EXISTS (
                         SELECT 1 FROM sync_links l
                         WHERE l.account = r.account AND l.project = r.id AND l.host = $2
                     )
                     FROM sync_records r
                     WHERE r.account = $1 AND r.kind = 'project' AND NOT r.deleted
                     ORDER BY r.id"
                ),
                &[&account.0, &host.as_str()],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(|row| {
                Ok(SyncProject {
                    record: sync_record(row)?,
                    linked: row.get(RECORD_COLUMNS),
                })
            })
            .collect()
    }

    async fn sync_link(
        &self,
        account: &AccountId,
        host: &HostId,
        project: &SyncId,
        linked: bool,
        now: i64,
    ) -> Result<bool> {
        let client = self.client().await?;
        let Some(row) = client
            .query_opt(
                "SELECT deleted FROM sync_records
                 WHERE account = $1 AND id = $2 AND kind = 'project' AND NOT pruned",
                &[&account.0, &project.as_str()],
            )
            .await
            .map_err(failed)?
        else {
            return Ok(false);
        };
        if !linked {
            client
                .execute(
                    "DELETE FROM sync_links WHERE account = $1 AND project = $2 AND host = $3",
                    &[&account.0, &project.as_str(), &host.as_str()],
                )
                .await
                .map_err(failed)?;
            return Ok(true);
        }
        if row.get::<_, bool>(0) {
            return Ok(false);
        }
        client
            .execute(
                "INSERT INTO sync_links (account, project, host, linked_at) VALUES ($1, $2, $3, $4)
                 ON CONFLICT DO NOTHING",
                &[&account.0, &project.as_str(), &host.as_str(), &now],
            )
            .await
            .map_err(failed)?;
        Ok(true)
    }

    async fn journal_between(
        &self,
        after: Option<&str>,
        before: &str,
        limit: usize,
    ) -> Result<Vec<journal::Row>> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        Ok(self
            .client()
            .await?
            .query(
                "SELECT key, body FROM journal
                 WHERE ($1::TEXT IS NULL OR key > $1) AND key < $2
                 ORDER BY key LIMIT $3",
                &[&after, &before, &limit],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(|row| journal::Row {
                key: row.get(0),
                body: row.get(1),
            })
            .collect())
    }

    async fn journal_unwritten(&self, limit: usize) -> Result<Vec<journal::Row>> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        Ok(self
            .client()
            .await?
            .query(
                "SELECT key, body FROM journal WHERE NOT written ORDER BY key LIMIT $1",
                &[&limit],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(|row| journal::Row {
                key: row.get(0),
                body: row.get(1),
            })
            .collect())
    }

    async fn journal_written(&self, keys: &[String]) -> Result<()> {
        if keys.is_empty() {
            return Ok(());
        }
        self.client()
            .await?
            .execute(
                "UPDATE journal SET written = TRUE WHERE key = ANY($1)",
                &[&keys],
            )
            .await
            .map_err(failed)?;
        Ok(())
    }

    async fn journal_known(&self, keys: &[String]) -> Result<BTreeSet<String>> {
        if keys.is_empty() {
            return Ok(BTreeSet::new());
        }
        Ok(self
            .client()
            .await?
            .query("SELECT key FROM journal WHERE key = ANY($1)", &[&keys])
            .await
            .map_err(failed)?
            .iter()
            .map(|row| row.get(0))
            .collect())
    }

    async fn journal_latest(&self) -> Result<Option<String>> {
        Ok(self
            .client()
            .await?
            .query_one("SELECT max(key) FROM journal", &[])
            .await
            .map_err(failed)?
            .get(0))
    }

    async fn replay(&self, row: &journal::Row, entry: &Entry, now: i64) -> Result<bool> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(failed)?;
        // Taken first: two replays of one entry take turns, and the second finds it held.
        let taken = tx
            .execute(
                "INSERT INTO journal (key, body, written) VALUES ($1, $2, TRUE)
                 ON CONFLICT (key) DO NOTHING",
                &[&row.key, &row.body],
            )
            .await
            .map_err(failed)?;
        if taken == 0 {
            return Ok(false);
        }
        let changed = match &entry.closed {
            Closed::DevicesRevoked {
                account,
                devices,
                reason,
            } => !revoke_devices(
                &tx,
                &AccountId(account.clone()),
                Some(devices),
                Revoked {
                    at: entry.at,
                    reason: (*reason).into(),
                },
            )
            .await?
            .is_empty(),
            Closed::GrantRevoked { account, grant } => match GrantId::new(grant.as_str()) {
                Ok(grant) => revoke_grant(&tx, &AccountId(account.clone()), &grant, entry.at)
                    .await?
                    .unwrap_or(false),
                Err(_) => false,
            },
            Closed::HostRemoved { account, host } => match HostId::new(host.as_str()) {
                Ok(host) => remove_host(&tx, &AccountId(account.clone()), &host, entry.at).await?,
                Err(_) => false,
            },
            Closed::AccountDeleted { account } => {
                delete_account(&tx, &AccountId(account.clone()), now)
                    .await?
                    .is_some()
            }
        };
        tx.commit().await.map_err(failed)?;
        Ok(changed)
    }

    async fn account_row(&self, account: &AccountId) -> Result<Option<AccountRow>> {
        Ok(self
            .client()
            .await?
            .query_opt(
                "SELECT issuer, subject, created_at FROM accounts WHERE id = $1",
                &[&account.0],
            )
            .await
            .map_err(failed)?
            .map(|row| AccountRow {
                issuer: row.get(0),
                subject: row.get(1),
                created_at: row.get(2),
            }))
    }

    async fn push_routes(&self, account: &AccountId) -> Result<Vec<PushRoute>> {
        self.client()
            .await?
            .query(
                "SELECT device, platform, updated_at FROM push_tokens
                 WHERE account = $1 ORDER BY device",
                &[&account.0],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(|row| {
                Ok(PushRoute {
                    device: DeviceId::new(row.get::<_, String>(0)).map_err(failed)?,
                    platform: row.get(1),
                    updated_at: row.get(2),
                })
            })
            .collect()
    }

    async fn exported_records(
        &self,
        account: &AccountId,
        after: Option<&SyncId>,
        limit: usize,
    ) -> Result<(Vec<SyncRecord>, bool)> {
        let mut records = self
            .client()
            .await?
            .query(
                &format!(
                    "SELECT {RECORD} FROM sync_records r
                     WHERE r.account = $1 AND NOT r.pruned AND NOT r.deleted
                       AND r.body IS NOT NULL AND ($2::TEXT IS NULL OR r.id > $2)
                     ORDER BY r.id LIMIT $3"
                ),
                &[&account.0, &after.map(SyncId::as_str), &(limit as i64 + 1)],
            )
            .await
            .map_err(failed)?
            .iter()
            .map(sync_record)
            .collect::<Result<Vec<_>>>()?;
        let more = records.len() > limit;
        records.truncate(limit);
        Ok((records, more))
    }

    async fn prune_sync(
        &self,
        changes_before: i64,
        ops_before: i64,
        batch: usize,
    ) -> Result<usize> {
        let client = self.client().await?;
        let batch = batch as i64;
        let tombstones: i64 = client
            .query_one(
                "WITH gone AS (
                     UPDATE sync_records SET pruned = TRUE WHERE (account, id) IN (
                         SELECT account, id FROM sync_records
                         WHERE deleted AND NOT pruned AND changed_at < $1 LIMIT $2
                     )
                     RETURNING account, cursor
                 ), raised AS (
                     UPDATE sync_heads h SET floor = GREATEST(h.floor, g.top)
                     FROM (SELECT account, MAX(cursor) AS top FROM gone GROUP BY account) g
                     WHERE h.account = g.account
                 )
                 SELECT COUNT(*) FROM gone",
                &[&changes_before, &batch],
            )
            .await
            .map_err(failed)?
            .get(0);
        let changes = client
            .execute(
                "DELETE FROM sync_changes WHERE (account, cursor) IN (
                     SELECT account, cursor FROM sync_changes WHERE at < $1 LIMIT $2
                 )",
                &[&changes_before, &batch],
            )
            .await
            .map_err(failed)?;
        let ops = client
            .execute(
                "DELETE FROM sync_ops WHERE (account, op) IN (
                     SELECT account, op FROM sync_ops WHERE at < $1 LIMIT $2
                 )",
                &[&ops_before, &batch],
            )
            .await
            .map_err(failed)?;
        let orphans = client
            .execute(
                "DELETE FROM sync_links WHERE (account, project, host) IN (
                     SELECT l.account, l.project, l.host FROM sync_links l
                     WHERE NOT EXISTS (
                         SELECT 1 FROM sync_records r
                         WHERE r.account = l.account AND r.id = l.project AND NOT r.pruned
                     )
                     LIMIT $1
                 )",
                &[&batch],
            )
            .await
            .map_err(failed)?;
        Ok([tombstones as u64, changes, ops, orphans]
            .into_iter()
            .max()
            .unwrap_or_default() as usize)
    }
}

/// A read-only transaction that sees one snapshot throughout.
async fn consistent(client: &mut deadpool_postgres::Object) -> Result<Transaction<'_>> {
    client
        .build_transaction()
        .isolation_level(IsolationLevel::RepeatableRead)
        .read_only(true)
        .start()
        .await
        .map_err(failed)
}

/// Remember that `op` was applied, so a retry is answered as it was.
async fn remember_op(
    tx: &Transaction<'_>,
    account: &AccountId,
    op: &SyncOp,
    revision: Revision,
    cursor: Cursor,
    now: i64,
) -> Result<()> {
    tx.execute(
        "INSERT INTO sync_ops (account, op, revision, cursor, at) VALUES ($1, $2, $3, $4, $5)",
        &[
            &account.0,
            &op.op.as_str(),
            &(revision as i64),
            &(cursor as i64),
            &now,
        ],
    )
    .await
    .map_err(failed)?;
    Ok(())
}

/// A sync record's columns, as every query that returns one selects them.
const RECORD: &str = "r.kind, r.id, r.project, r.revision, r.schema, r.body, r.revoked, \
                      r.deleted, r.host, r.changed_at, r.cursor";
/// How many columns [`RECORD`] is: the first column after it.
const RECORD_COLUMNS: usize = 11;

fn sync_record(row: &Row) -> Result<SyncRecord> {
    let body: Option<String> = row.get(5);
    Ok(SyncRecord {
        kind: kind_of(row.get(0)),
        id: SyncId::new(row.get::<_, String>(1)).map_err(failed)?,
        project: SyncId::new(row.get::<_, String>(2)).map_err(failed)?,
        revision: row.get::<_, i64>(3) as u64,
        schema: row.get::<_, i32>(4) as u16,
        body: body
            .map(|text| serde_json::from_str(&text))
            .transpose()
            .map_err(failed)?,
        revoked: row.get(6),
        deleted: row.get(7),
        host: HostId::new(row.get::<_, String>(8)).map_err(failed)?,
        changed_at: row.get(9),
        cursor: row.get::<_, i64>(10) as u64,
    })
}

/// A record's new revision, as written.
struct SyncWrite<'a> {
    kind: RecordKind,
    id: &'a SyncId,
    project: &'a SyncId,
    revision: u64,
    schema: u16,
    body: Option<&'a str>,
    revoked: bool,
    deleted: bool,
    outcome: &'static str,
}

/// Write `record` at the account's next cursor, and enter it in the change log. The head row is
/// locked already.
async fn write_sync_record(
    tx: &Transaction<'_>,
    account: &AccountId,
    record: &SyncWrite<'_>,
    host: &HostId,
    now: i64,
) -> Result<Cursor> {
    let cursor: i64 = tx
        .query_one(
            "UPDATE sync_heads SET head = head + 1 WHERE account = $1 RETURNING head",
            &[&account.0],
        )
        .await
        .map_err(failed)?
        .get(0);
    let kind = kind_spelled(record.kind);
    let revision = record.revision as i64;
    tx.execute(
        "INSERT INTO sync_records
             (account, id, kind, project, revision, schema, body, revoked, deleted, host,
              changed_at, cursor)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         ON CONFLICT (account, id) DO UPDATE SET
             revision = EXCLUDED.revision, schema = EXCLUDED.schema, body = EXCLUDED.body,
             revoked = EXCLUDED.revoked, deleted = EXCLUDED.deleted, host = EXCLUDED.host,
             changed_at = EXCLUDED.changed_at, cursor = EXCLUDED.cursor",
        &[
            &account.0,
            &record.id.as_str(),
            &kind,
            &record.project.as_str(),
            &revision,
            &i32::from(record.schema),
            &record.body,
            &record.revoked,
            &record.deleted,
            &host.as_str(),
            &now,
            &cursor,
        ],
    )
    .await
    .map_err(failed)?;
    tx.execute(
        "INSERT INTO sync_changes
             (account, cursor, kind, id, project, revision, host, outcome, at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        &[
            &account.0,
            &cursor,
            &kind,
            &record.id.as_str(),
            &record.project.as_str(),
            &revision,
            &host.as_str(),
            &record.outcome,
            &now,
        ],
    )
    .await
    .map_err(failed)?;
    Ok(cursor as u64)
}

fn link_place(row: &Row) -> Result<LinkPlace> {
    Ok(LinkPlace {
        host: HostId::new(row.get::<_, String>(0)).map_err(failed)?,
        instance: row.get(1),
        link: row.get(2),
        seen_at: row.get(3),
    })
}

fn host(row: &Row) -> Result<Host> {
    Ok(Host {
        id: HostId::new(row.get::<_, String>(0)).map_err(failed)?,
        account: AccountId(row.get(1)),
        device: DeviceId::new(row.get::<_, String>(2)).map_err(failed)?,
        name: row.get(3),
        created_at: row.get(4),
        last_seen_at: row.get(5),
        protocol_minor: row
            .get::<_, Option<i32>>(6)
            .and_then(|minor| u16::try_from(minor).ok()),
    })
}

fn grant_view(row: &Row) -> Result<GrantView> {
    let scopes = |at: usize| -> Result<BTreeSet<Scope>> {
        row.get::<_, Vec<String>>(at)
            .into_iter()
            .map(unspelled::<Scope>)
            .filter_map(|scope| match scope {
                Ok(Scope::Unknown) => None,
                other => Some(other),
            })
            .collect::<std::result::Result<_, _>>()
    };
    let projects: Option<String> = row.get(6);
    let status: String = row.get(7);
    Ok(GrantView {
        grant: GrantRecord {
            id: GrantId::new(row.get::<_, String>(0)).map_err(failed)?,
            account: AccountId(row.get(1)),
            host: HostId::new(row.get::<_, String>(2)).map_err(failed)?,
            device: DeviceId::new(row.get::<_, String>(3)).map_err(failed)?,
            requested: scopes(4)?,
            scopes: scopes(5)?,
            projects: projects
                .map(|text| serde_json::from_str::<ProjectGrant>(&text).map_err(failed))
                .transpose()?,
            status: match status.as_str() {
                "pending" => GrantStatus::Pending,
                "approved" => GrantStatus::Approved,
                "denied" => GrantStatus::Denied,
                "revoked" => GrantStatus::Revoked,
                other => return Err(RecordsError(format!("a grant is {other:?}"))),
            },
            created_at: row.get(8),
            expires_at: row.get(9),
            decided_at: row.get(10),
        },
        host_name: row.get(11),
        device_name: row.get(12),
        device_revoked: row.get(13),
        device_kind: unspelled(row.get(14))?,
        host_protocol_minor: row
            .get::<_, Option<i32>>(15)
            .and_then(|minor| u16::try_from(minor).ok()),
    })
}

fn status_spelled(status: GrantStatus) -> &'static str {
    match status {
        GrantStatus::Pending => "pending",
        GrantStatus::Approved => "approved",
        GrantStatus::Denied => "denied",
        GrantStatus::Revoked => "revoked",
    }
}

fn scopes_spelled(scopes: &BTreeSet<Scope>) -> Result<Vec<String>> {
    scopes.iter().map(spelled).collect()
}

fn projects_spelled(projects: Option<&ProjectGrant>) -> Result<Option<String>> {
    projects
        .map(|p| serde_json::to_string(p).map_err(failed))
        .transpose()
}

/// A journal row for this entry, not yet written out, in the transaction of what it records.
async fn write_entry(tx: &Transaction<'_>, entry: &Entry) -> Result<()> {
    let row = journal::Row::of(entry);
    tx.execute(
        "INSERT INTO journal (key, body) VALUES ($1, $2)",
        &[&row.key, &row.body],
    )
    .await
    .map_err(failed)?;
    Ok(())
}

/// Revoke these devices of the account, or every one, unless already revoked, and drop their
/// push routes. The ones it revoked.
async fn revoke_devices(
    tx: &Transaction<'_>,
    account: &AccountId,
    only: Option<&[String]>,
    revoked: Revoked,
) -> Result<Vec<String>> {
    let only: Option<Vec<String>> = only.map(<[String]>::to_vec);
    let newly = tx
        .query(
            "UPDATE devices SET revoked_at = $2, revoked_reason = $3
             WHERE account = $1 AND revoked_at IS NULL
               AND ($4::TEXT[] IS NULL OR id = ANY($4))
             RETURNING id",
            &[
                &account.0,
                &revoked.at,
                &reason_spelled(revoked.reason),
                &only,
            ],
        )
        .await
        .map_err(failed)?
        .iter()
        .map(|row| row.get(0))
        .collect();
    tx.execute(
        "DELETE FROM push_tokens
         WHERE account = $1 AND ($2::TEXT[] IS NULL OR device = ANY($2))",
        &[&account.0, &only],
    )
    .await
    .map_err(failed)?;
    Ok(newly)
}

/// Revoke a grant that is pending or in force. `None` when the account has no such grant;
/// otherwise whether it was still open.
async fn revoke_grant(
    tx: &Transaction<'_>,
    account: &AccountId,
    id: &GrantId,
    now: i64,
) -> Result<Option<bool>> {
    let row = tx
        .query_one(
            "WITH revoked AS (
                 UPDATE grants SET status = 'revoked', decided_at = $3
                 WHERE id = $1 AND account = $2 AND status IN ('pending', 'approved')
                 RETURNING 1
             )
             SELECT (SELECT count(*) FROM grants WHERE id = $1 AND account = $2),
                    (SELECT count(*) FROM revoked)",
            &[&id.as_str(), &account.0, &now],
        )
        .await
        .map_err(failed)?;
    let (found, revoked): (i64, i64) = (row.get(0), row.get(1));
    Ok((found > 0).then_some(revoked > 0))
}

/// [`Records::remove_host`]'s step, without its journal entry.
async fn remove_host(
    tx: &Transaction<'_>,
    account: &AccountId,
    id: &HostId,
    now: i64,
) -> Result<bool> {
    let removed = tx
        .execute(
            "UPDATE hosts SET removed_at = $3
             WHERE id = $1 AND account = $2 AND removed_at IS NULL",
            &[&id.as_str(), &account.0, &now],
        )
        .await
        .map_err(failed)?;
    if removed > 0 {
        tx.execute("DELETE FROM host_offers WHERE host = $1", &[&id.as_str()])
            .await
            .map_err(failed)?;
        tx.execute(
            "UPDATE grants SET status = 'revoked', decided_at = $2
             WHERE host = $1 AND status IN ('pending', 'approved')",
            &[&id.as_str(), &now],
        )
        .await
        .map_err(failed)?;
    }
    Ok(removed > 0)
}

/// [`Records::delete_account`]'s step, without its journal entry.
async fn delete_account(
    tx: &Transaction<'_>,
    account: &AccountId,
    now: i64,
) -> Result<Option<Deleted>> {
    // Locked first: a device enrolling or a host registering on it meanwhile waits, then finds
    // no account.
    let found = tx
        .query_opt(
            "SELECT id FROM accounts WHERE id = $1 FOR UPDATE",
            &[&account.0],
        )
        .await
        .map_err(failed)?;
    if found.is_none() {
        return Ok(None);
    }
    let counts = tx
        .query_one(
            "SELECT (SELECT count(*) FROM devices WHERE account = $1),
                    (SELECT count(*) FROM hosts WHERE account = $1),
                    (SELECT count(*) FROM sync_records WHERE account = $1)",
            &[&account.0],
        )
        .await
        .map_err(failed)?;
    tx.execute(
        "WITH lapsed AS (DELETE FROM deleted_credentials WHERE expires_at <= $2)
         INSERT INTO deleted_credentials (hash, expires_at)
         SELECT c.hash, c.expires_at FROM access_credentials c
             JOIN devices d ON d.id = c.device WHERE d.account = $1
         UNION ALL
         SELECT c.hash, c.expires_at FROM refresh_credentials c
             JOIN devices d ON d.id = c.device WHERE d.account = $1
         ON CONFLICT (hash) DO NOTHING",
        &[&account.0, &now],
    )
    .await
    .map_err(failed)?;
    // Everything else of the account cascades from its row: tests/records.rs checks that every
    // table naming an account, a device or a host does.
    tx.execute("DELETE FROM accounts WHERE id = $1", &[&account.0])
        .await
        .map_err(failed)?;
    let count = |at: usize| usize::try_from(counts.get::<_, i64>(at)).unwrap_or(usize::MAX);
    Ok(Some(Deleted {
        devices: count(0),
        hosts: count(1),
        records: count(2),
    }))
}

async fn issue(tx: &Transaction<'_>, device: &DeviceId, issued: &Issued) -> Result<()> {
    tx.execute(
        "INSERT INTO access_credentials (hash, device, expires_at) VALUES ($1, $2, $3)",
        &[
            &bytes(&issued.access),
            &device.as_str(),
            &issued.access_expires_at,
        ],
    )
    .await
    .map_err(failed)?;
    tx.execute(
        "INSERT INTO refresh_credentials (hash, device, expires_at) VALUES ($1, $2, $3)",
        &[
            &bytes(&issued.refresh),
            &device.as_str(),
            &issued.refresh_expires_at,
        ],
    )
    .await
    .map_err(failed)?;
    Ok(())
}

fn device(row: &Row) -> Result<Device> {
    let revoked_at: Option<i64> = row.get(7);
    let reason: Option<String> = row.get(8);
    Ok(Device {
        id: DeviceId::new(row.get::<_, String>(0)).map_err(failed)?,
        account: AccountId(row.get(1)),
        name: row.get(2),
        kind: unspelled::<DeviceKind>(row.get(3))?,
        platform: unspelled::<Platform>(row.get(4))?,
        created_at: row.get(5),
        last_seen_at: row.get(6),
        revoked: revoked_at.map(|at| Revoked {
            at,
            reason: match reason.as_deref() {
                Some("refreshReused") => RevokeReason::RefreshReused,
                Some("byOperator") => RevokeReason::ByOperator,
                _ => RevokeReason::ByOwner,
            },
        }),
    })
}

fn reason_spelled(reason: RevokeReason) -> &'static str {
    match reason {
        RevokeReason::ByOwner => "byOwner",
        RevokeReason::RefreshReused => "refreshReused",
        RevokeReason::ByOperator => "byOperator",
    }
}

/// A wire enum as the protocol spells it, so the column reads the same as the API.
fn spelled(value: &impl serde::Serialize) -> Result<String> {
    match serde_json::to_value(value).map_err(failed)? {
        serde_json::Value::String(text) => Ok(text),
        other => Err(RecordsError(format!("{other} is not a name"))),
    }
}

/// Back from [`spelled`]. A name a newer server wrote reads as the enum's `Other`.
fn unspelled<T: serde::de::DeserializeOwned>(text: String) -> Result<T> {
    serde_json::from_value(serde_json::Value::String(text)).map_err(failed)
}

fn bytes(hash: &TokenHash) -> &[u8] {
    &hash.0
}

fn hash(row: &Row, at: usize) -> Result<TokenHash> {
    let bytes: &[u8] = row.get(at);
    bytes
        .try_into()
        .map(TokenHash)
        .map_err(|_| RecordsError(format!("a stored hash is {} bytes", bytes.len())))
}

/// The error and its causes: a database error's own `Display` is only "db error".
///
/// What PostgreSQL said is kept to its code and what it was about, never its message or DETAIL,
/// which can quote the values in the row: a device's name, an account's subject. This is logged.
fn failed(error: impl std::error::Error) -> RecordsError {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        if let Some(db) = next.downcast_ref::<tokio_postgres::error::DbError>() {
            text.push_str(&format!(": {} {}", db.severity(), db.code().code()));
            for (what, name) in [
                ("table", db.table()),
                ("column", db.column()),
                ("constraint", db.constraint()),
            ] {
                if let Some(name) = name {
                    text.push_str(&format!(" {what} {name}"));
                }
            }
            break;
        }
        text.push_str(&format!(": {next}"));
        cause = next.source();
    }
    RecordsError(text)
}

fn usage_day(row: &Row) -> UsageDay {
    let n = |v: i64| u64::try_from(v).unwrap_or(0);
    UsageDay {
        account: AccountId(row.get(0)),
        day: row.get(1),
        relay_bytes: n(row.get(2)),
        peak_streams: n(row.get(3)),
        sync_bytes: n(row.get(4)),
        active_devices: n(row.get(5)),
    }
}
