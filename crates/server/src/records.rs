//! What the control service keeps: accounts, devices, their credentials' hashes, sign-ins in
//! progress, and the hosts of each account with the grants their people gave other devices.
//!
//! [`Records`] is what the service asks of a store. Each method is one step that must happen
//! whole: taking a one-time value removes it in the same step that reads it, and rotating a
//! refresh credential checks and replaces it in one step, so two requests racing with the same
//! value cannot both succeed. [`MemoryRecords`] keeps everything in one process, for tests;
//! [`crate::postgres::PgRecords`] is the store a server runs on. Both pass the same tests
//! (`tests/records.rs`).
//!
//! Nothing here is a secret except two values the next hop needs as themselves. Credentials and
//! one-time values are kept as [`TokenHash`]es. The identity provider's PKCE verifier for a
//! sign-in in progress has to be sent to the provider as it is, and lives for at most
//! [`crate::LOGIN_TTL_MS`]. A phone's push token has to be handed to APNs or FCM as it is. It is
//! never returned by an API and never written to a log.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use remote_proto::account::{DeviceKind, Secret};
use remote_proto::export::PushRoute;
use remote_proto::notify::NotificationPreferences;
use remote_proto::pairing::MAX_OFFER_MISSES;
use remote_proto::sync::{
    Cursor, OpId, OpResult, RecordKind, Revision, SyncId, SyncOp, SyncProject, SyncRecord,
};
use remote_proto::{DeviceId, GrantId, HostId, Platform, ProjectGrant, Scope};
use tokio::sync::broadcast;

use crate::journal::{self, Closed, Entry};
use crate::sync::{decide, Applied, ProjectState, Pulled, Snapshot, Verdict};
use crate::tokens::{self, TokenHash};
use crate::usage::{UsageDay, UsageDelta};

/// An account on this server: one identity provider subject. Never an email address, and never
/// linked to another account by one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AccountId(pub String);

/// An account's own row, for its export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub issuer: String,
    pub subject: String,
    pub created_at: i64,
}

/// A sign-in between the device starting it and the identity provider answering.
#[derive(Debug, Clone)]
pub struct PendingLogin {
    /// Hash of the `state` sent to the provider, which comes back with its answer.
    pub state: TokenHash,
    /// Hash of the `nonce` the provider must put in its ID token.
    pub nonce: TokenHash,
    /// The PKCE verifier for the provider's code, sent with the code exchange.
    pub provider_verifier: Secret,
    /// The device's own PKCE challenge, which its redemption must answer.
    pub device_challenge: String,
    /// Where the device asked to be sent back, already checked against the allowed redirects.
    pub device_redirect: String,
    /// The person was asked to sign in again, to confirm deleting the account: its handoff
    /// confirms, and enrolls nothing.
    pub confirm: bool,
    pub expires_at: i64,
}

/// A signed-in person's one-time code, sent to the device's redirect, before the device redeems it.
#[derive(Debug, Clone)]
pub struct Handoff {
    pub code: TokenHash,
    pub account: AccountId,
    pub device_challenge: String,
    /// From a sign-in that confirms deleting the account. Such a handoff is good for that alone,
    /// and lapses [`remote_proto::delete::FRESH_SIGN_IN_MS`] after the person signed in.
    pub confirm: bool,
    pub expires_at: i64,
    /// Who signed in, as the provider said, for the device redeeming this to show; kept with
    /// the handoff and nowhere else. Never set on a confirming one.
    pub email: Option<String>,
}

/// What deleting an account took with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deleted {
    pub devices: usize,
    pub hosts: usize,
    /// Synced records of every kind, tombstones included.
    pub records: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: DeviceId,
    pub account: AccountId,
    pub name: String,
    pub kind: DeviceKind,
    pub platform: Platform,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked: Option<Revoked>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Revoked {
    pub at: i64,
    pub reason: RevokeReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevokeReason {
    /// Its person revoked it, from it or another of their devices.
    ByOwner,
    /// A refresh credential it had already traded in was presented again: a copy of it exists.
    RefreshReused,
    /// The server's operator revoked every device of its account (`yardsort-server
    /// revoke-account`).
    ByOperator,
}

/// A device's credentials as kept: hashes and when they lapse.
#[derive(Debug, Clone, Copy)]
pub struct Issued {
    pub access: TokenHash,
    pub access_expires_at: i64,
    pub refresh: TokenHash,
    pub refresh_expires_at: i64,
}

/// What became of a refresh credential presented for rotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rotation {
    /// It was current: it is now spent, and the new credentials are in its place.
    Rotated(Device),
    /// It was traded in less than [`crate::REFRESH_RETRY_MS`] ago, not presented again since,
    /// and neither credential issued in its place has been used: the device never had them. They
    /// are dropped, and the new credentials are in their place.
    Retried(Device),
    /// It had already been traded in, and this is not such a retry. The device, of this account,
    /// is revoked in the same step.
    Reused(AccountId),
    /// It lapsed unused.
    Expired,
    /// Its device was revoked.
    Revoked,
    /// No such credential.
    Unknown,
}

/// A machine that runs agents, registered on an account by the device it signs in as. Removed
/// hosts are never returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub id: HostId,
    pub account: AccountId,
    /// The device it is signed in as now. Signing in again moves it to the new one.
    pub device: DeviceId,
    pub name: String,
    pub created_at: i64,
    /// Its device's.
    pub last_seen_at: Option<i64>,
    /// The protocol minor it last stated, on an offer or its relay link. None when this
    /// sign-in has not stated one. Signing in again clears it until this process states one.
    pub protocol_minor: Option<u16>,
}

/// What a host showed to let one device in, as kept: two hashes, either of which redeems it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostOffer {
    pub host: HostId,
    pub account: AccountId,
    /// Of the QR code's secret.
    pub secret: TokenHash,
    /// Of the short code, normalized.
    pub code: TokenHash,
    pub expires_at: i64,
}

/// What became of a presented offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Redemption {
    /// It was open: it is spent now.
    Taken(HostOffer),
    /// No open offer of the account matched. The miss is counted against all of them.
    Missed,
}

/// A grant's state as kept. "Expired" is not kept: it is a pending grant whose `expires_at` has
/// passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantStatus {
    Pending,
    Approved,
    Denied,
    Revoked,
}

/// One device's grant on one host, from when it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantRecord {
    pub id: GrantId,
    pub account: AccountId,
    pub host: HostId,
    /// The device it is for.
    pub device: DeviceId,
    pub requested: BTreeSet<Scope>,
    /// Empty unless approved.
    pub scopes: BTreeSet<Scope>,
    /// `None` unless approved.
    pub projects: Option<ProjectGrant>,
    pub status: GrantStatus,
    pub created_at: i64,
    /// When a pending grant stops waiting for its host's answer.
    pub expires_at: i64,
    pub decided_at: Option<i64>,
}

/// A grant as listed: with its host's and device's names, and whether that device is signed out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantView {
    pub grant: GrantRecord,
    pub host_name: String,
    pub device_name: String,
    pub device_revoked: bool,
    /// The signed-in device's kind, when this record still has that device.
    pub device_kind: Option<DeviceKind>,
    /// The host's stated protocol minor. None when it has not stated one.
    pub host_protocol_minor: Option<u16>,
}

/// Which grants to list. Always within one account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantFilter {
    One(GrantId),
    OfHost(HostId),
    ForDevice(DeviceId),
    /// Every grant of the account, for its export.
    All,
}

/// The host's person's answer to a pending grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Approve {
        scopes: BTreeSet<Scope>,
        projects: ProjectGrant,
    },
    Deny,
}

#[derive(Debug, thiserror::Error)]
#[error("the records could not be read or written: {0}")]
pub struct RecordsError(pub String);

pub type Result<T> = std::result::Result<T, RecordsError>;

/// How stale a device's `last_seen_at` may be: a use within this long of the last one noted is
/// not written again, so a busy device does not write on every request.
pub const SEEN_RESOLUTION_MS: i64 = 60_000;

/// Where a host's relay link is held: which instance of the server, and which of its links, so
/// that a device reaching another instance can be sent there. Its instance notes it again every
/// few seconds while the link stays; a place not noted for a while is from an instance that went
/// away, and is not believed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkPlace {
    pub host: HostId,
    pub instance: String,
    /// Tells this link from a later one of the same host, on any instance.
    pub link: String,
    /// When its instance last said it still holds it.
    pub seen_at: i64,
}

/// What is left of a rate limit for one address: taken, or how long until one is free.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Allowance {
    Taken,
    Wait(Duration),
}

/// A bucket of `per_minute`, holding `tokens` at `at`, refilled until `now`: `per_minute` at most,
/// and full again a minute after it was empty. A clock behind `at` refills nothing.
pub fn refilled(tokens: f64, at: i64, per_minute: f64, now: i64) -> f64 {
    let elapsed = (now - at).max(0) as f64;
    (tokens + elapsed * per_minute / 60_000.0).min(per_minute)
}

/// What a bucket of `per_minute` left with `tokens` says, one having been taken or not.
pub fn allowance(taken: bool, tokens: f64, per_minute: f64) -> Allowance {
    if taken {
        Allowance::Taken
    } else {
        Allowance::Wait(Duration::from_secs_f64(
            (1.0 - tokens).max(0.0) * 60.0 / per_minute,
        ))
    }
}

/// How long a bucket goes untouched before it is full again, and is swept.
pub const ALLOWANCE_REFILLS_MS: i64 = 60_000;

/// What one instance of the server tells every instance sharing the records, itself included, so
/// that each acts at once on what the others did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signal {
    /// Something of this account was revoked or replaced: check its live sockets now.
    Recheck(AccountId),
    /// Check every live socket: every account may have changed, or signals may have been missed.
    RecheckAll,
    /// A device asks this host to pair, through this grant.
    Pairing(HostId, GrantId),
    /// This host's link was just noted ([`LinkPlace`]): an instance holding an earlier one closes
    /// it, once the records say a later one took its place.
    Linked(HostId),
    /// A project this host syncs changed: tell it on its link, to pull.
    Synced(HostId),
    /// A device signed in to this account, or was signed out of it: tell its hosts.
    Devices(AccountId),
    /// The records were reconciled with the journal (`crate::journal`): ask it again now
    /// whether they are behind.
    Journal,
}

impl Signal {
    /// As it travels between instances: a few words, ids only. Ids never hold a space.
    pub fn encode(&self) -> String {
        match self {
            Self::Recheck(account) => format!("recheck {}", account.0),
            Self::RecheckAll => "recheck-all".into(),
            Self::Pairing(host, grant) => format!("pairing {host} {grant}"),
            Self::Linked(host) => format!("linked {host}"),
            Self::Synced(host) => format!("synced {host}"),
            Self::Devices(account) => format!("devices {}", account.0),
            Self::Journal => "journal".into(),
        }
    }

    /// `None` for anything else, such as a newer server's signal.
    pub fn decode(text: &str) -> Option<Self> {
        let words: Vec<&str> = text.split(' ').collect();
        match words.as_slice() {
            ["recheck", account] if !account.is_empty() => {
                Some(Self::Recheck(AccountId((*account).to_owned())))
            }
            ["recheck-all"] => Some(Self::RecheckAll),
            ["journal"] => Some(Self::Journal),
            ["pairing", host, grant] => Some(Self::Pairing(
                HostId::new(*host).ok()?,
                GrantId::new(*grant).ok()?,
            )),
            ["linked", host] => Some(Self::Linked(HostId::new(*host).ok()?)),
            ["synced", host] => Some(Self::Synced(HostId::new(*host).ok()?)),
            ["devices", account] if !account.is_empty() => {
                Some(Self::Devices(AccountId((*account).to_owned())))
            }
            _ => None,
        }
    }
}

/// What the control service needs of a store. See the module documentation for what "one step"
/// means for each method.
pub trait Records: Send + Sync {
    /// The account for this provider subject, created the first time it signs in.
    fn account(
        &self,
        issuer: &str,
        subject: &str,
        now: i64,
    ) -> impl Future<Output = Result<AccountId>> + Send;

    /// The account for this provider subject, if it has one. None is made.
    fn find_account(
        &self,
        issuer: &str,
        subject: &str,
    ) -> impl Future<Output = Result<Option<AccountId>>> + Send;

    /// Delete the account and everything of it, in one step: its devices and their credentials,
    /// hosts, offers, grants, relay link places, handoffs, push routes, preferences, notices and
    /// synced records. The hashes of its devices' credentials are kept, with when each would have
    /// lapsed and nothing else, so that [`Records::deleted_credential`] can say why one stopped
    /// working. `None` when there is no such account.
    fn delete_account(
        &self,
        account: &AccountId,
        now: i64,
    ) -> impl Future<Output = Result<Option<Deleted>>> + Send;

    /// Whether this credential belonged to a device of an account since deleted, and would not
    /// have lapsed by `now`.
    fn deleted_credential(
        &self,
        credential: &TokenHash,
        now: i64,
    ) -> impl Future<Output = Result<bool>> + Send;

    /// Add what an instance counted (`crate::usage`), in one step: bytes added, the peak kept
    /// if higher, each device counted once a day. An account deleted since adds nothing.
    /// Devices counted before yesterday, and days past their retention, may be dropped.
    fn add_usage(&self, deltas: &[UsageDelta], now: i64)
        -> impl Future<Output = Result<()>> + Send;

    /// Every account's days from `from` to `to`, both included, by day then account.
    fn usage(&self, from: i64, to: i64) -> impl Future<Output = Result<Vec<UsageDay>>> + Send;

    /// One account's days, oldest first, for its export.
    fn account_usage(
        &self,
        account: &AccountId,
    ) -> impl Future<Output = Result<Vec<UsageDay>>> + Send;

    /// The bytes of synced bodies the account's records hold now.
    fn sync_bytes(&self, account: &AccountId) -> impl Future<Output = Result<u64>> + Send;

    /// Keep a sign-in in progress. Ones that lapsed by `now` may be dropped.
    fn put_login(&self, login: PendingLogin, now: i64) -> impl Future<Output = Result<()>> + Send;
    /// The sign-in this `state` belongs to, removed in the same step, expired or not.
    fn take_login(
        &self,
        state: &TokenHash,
    ) -> impl Future<Output = Result<Option<PendingLogin>>> + Send;

    /// Keep a handoff. Ones that lapsed by `now` may be dropped.
    fn put_handoff(&self, handoff: Handoff, now: i64) -> impl Future<Output = Result<()>> + Send;
    /// The handoff this code belongs to, removed in the same step, expired or not.
    fn take_handoff(
        &self,
        code: &TokenHash,
    ) -> impl Future<Output = Result<Option<Handoff>>> + Send;

    /// Enroll a device with its first credentials.
    fn add_device(&self, device: Device, issued: Issued)
        -> impl Future<Output = Result<()>> + Send;

    /// The device an access credential belongs to, and when that credential lapses. Revoked
    /// devices are returned as they are: the caller decides.
    ///
    /// The credential is used from then on, so the refresh credential traded in for it can no
    /// longer be retried ([`Rotation::Retried`]). Marking it and a retry's check of it must
    /// exclude each other: a credential this returns is never one a retry drops.
    fn access(
        &self,
        access: &TokenHash,
    ) -> impl Future<Output = Result<Option<(Device, i64)>>> + Send;

    /// Trade `refresh` for `issued`, if it is current. See [`Rotation`].
    ///
    /// A spent refresh credential must be kept until its own expiry: one presented again has to
    /// come back [`Rotation::Reused`], which revokes the device, and not [`Rotation::Unknown`],
    /// which leaves the copy's holder signed in. A store may drop it once it has lapsed. It keeps
    /// what was issued in its place, to tell a [`Rotation::Retried`] from a copy; with that gone,
    /// presenting it is reuse.
    fn rotate(
        &self,
        refresh: &TokenHash,
        issued: Issued,
        now: i64,
    ) -> impl Future<Output = Result<Rotation>> + Send;

    /// Note that a device used its access, unless one was noted less than
    /// [`SEEN_RESOLUTION_MS`] ago.
    fn seen(&self, device: &DeviceId, now: i64) -> impl Future<Output = Result<()>> + Send;

    /// The account's devices, revoked ones included.
    fn devices(&self, account: &AccountId) -> impl Future<Output = Result<Vec<Device>>> + Send;

    /// How many of the account's devices are signed in at `now`: not revoked, and holding a
    /// refresh credential that is neither spent nor lapsed.
    fn signed_in_devices(
        &self,
        account: &AccountId,
        now: i64,
    ) -> impl Future<Output = Result<usize>> + Send;

    /// Revoke one of the account's devices. `false` when the account has no such device, which
    /// includes another account's: the two are not told apart.
    fn revoke(
        &self,
        account: &AccountId,
        device: &DeviceId,
        revoked: Revoked,
    ) -> impl Future<Output = Result<bool>> + Send;

    /// Revoke every device of the account for this provider subject that is not revoked yet, in
    /// one step, and say how many that was. `None` when there is no such account; none is made.
    fn revoke_account(
        &self,
        issuer: &str,
        subject: &str,
        revoked: Revoked,
    ) -> impl Future<Output = Result<Option<usize>>> + Send;

    /// Register a new host.
    fn add_host(&self, host: Host) -> impl Future<Output = Result<()>> + Send;

    /// The account's host `id`, now signed in as `device` and called `name`. `None` when the
    /// account has no such host (another account's included), in which case nothing changes.
    fn rebind_host(
        &self,
        account: &AccountId,
        id: &HostId,
        device: &DeviceId,
        name: &str,
    ) -> impl Future<Output = Result<Option<Host>>> + Send;

    /// The account's host `id`, unless it was removed.
    fn host(
        &self,
        account: &AccountId,
        id: &HostId,
    ) -> impl Future<Output = Result<Option<Host>>> + Send;

    /// The account's hosts, removed ones left out.
    fn hosts(&self, account: &AccountId) -> impl Future<Output = Result<Vec<Host>>> + Send;

    /// Record the protocol minor this host just stated, or clear it when this request
    /// stated none. A removed host is left as it was.
    fn note_host_protocol(
        &self,
        account: &AccountId,
        id: &HostId,
        minor: Option<u16>,
    ) -> impl Future<Output = Result<()>> + Send;

    /// Keep an offer, in place of any other its host still had open. Lapsed offers may be
    /// dropped.
    fn put_offer(&self, offer: HostOffer, now: i64) -> impl Future<Output = Result<()>> + Send;

    /// The account's open offer whose secret or code hashes to `key`, removed in the same step.
    /// An offer is open until it lapses or the account has missed [`MAX_OFFER_MISSES`] times
    /// while it was. A miss is counted against every open offer of the account in the same step.
    fn redeem_offer(
        &self,
        account: &AccountId,
        key: &TokenHash,
        now: i64,
    ) -> impl Future<Output = Result<Redemption>> + Send;

    /// Keep a new grant.
    fn add_grant(&self, grant: GrantRecord) -> impl Future<Output = Result<()>> + Send;

    /// The account's grants that match, newest first, with their names.
    fn grants(
        &self,
        account: &AccountId,
        filter: GrantFilter,
    ) -> impl Future<Output = Result<Vec<GrantView>>> + Send;

    /// Answer a grant that is still pending at `now`, in one step. Approving revokes any other
    /// grant in force for the same device on the same host, so one device holds one grant per
    /// host. `None` when the account has no such grant or it is not pending any more.
    fn decide(
        &self,
        account: &AccountId,
        id: &GrantId,
        decision: Decision,
        now: i64,
    ) -> impl Future<Output = Result<Option<GrantRecord>>> + Send;

    /// Revoke a grant that is pending or in force. `false` when the account has no such grant;
    /// one already decided otherwise is left as it was, and still `true`.
    fn revoke_grant(
        &self,
        account: &AccountId,
        id: &GrantId,
        now: i64,
    ) -> impl Future<Output = Result<bool>> + Send;

    /// Remove a host in one step: its open offers go, and every grant on it that is pending or
    /// in force is revoked. `false` when the account has no such host.
    fn remove_host(
        &self,
        account: &AccountId,
        id: &HostId,
        now: i64,
    ) -> impl Future<Output = Result<bool>> + Send;

    /// Note where `place.host`'s relay link is now, in place of wherever it was.
    fn put_link(&self, place: LinkPlace) -> impl Future<Output = Result<()>> + Send;

    /// Where `host`'s relay link was last noted, believed or not.
    fn link_place(&self, host: &HostId) -> impl Future<Output = Result<Option<LinkPlace>>> + Send;

    /// `instance` still holds its links: note each of its places as seen at `now`, and return
    /// them. A link it holds that is not among them was taken by a later one, on another
    /// instance.
    fn keep_links(
        &self,
        instance: &str,
        now: i64,
    ) -> impl Future<Output = Result<Vec<LinkPlace>>> + Send;

    /// `link` of `host` closed: forget its place, unless a later link has taken it.
    fn drop_link(&self, host: &HostId, link: &str) -> impl Future<Output = Result<()>> + Send;

    /// Tell every instance sharing these records, this one included, of `signal`. Best effort:
    /// what a signal hastens, the relay's rounds of checks do anyway.
    fn signal(&self, signal: Signal) -> impl Future<Output = Result<()>> + Send;

    /// The signals every instance sends from here on, as they arrive. A [`Signal::RecheckAll`]
    /// comes once listening starts, and again after any break in which some may have been
    /// missed. Needs a Tokio runtime.
    fn signals(&self) -> broadcast::Receiver<Signal>;

    /// The grants still waiting for an answer at `now`, of the hosts whose links `instance`
    /// holds: what their hosts are to be told of.
    fn pending_on_links(
        &self,
        instance: &str,
        now: i64,
    ) -> impl Future<Output = Result<Vec<(HostId, GrantId)>>> + Send;

    /// Take one for `key` from `gate`'s rate limit, which every instance sharing these records
    /// shares: a bucket holding `per_minute` ([`refilled`]). One step, so racing requests never
    /// take more than there is.
    fn take_allowance(
        &self,
        gate: &str,
        key: &TokenHash,
        per_minute: u32,
        now: i64,
    ) -> impl Future<Output = Result<Allowance>> + Send;

    /// Give back one taken from `key`'s bucket at `gate`: the request it was taken for was sent on to
    /// another instance, which counts it there.
    fn return_allowance(
        &self,
        gate: &str,
        key: &TokenHash,
        per_minute: u32,
    ) -> impl Future<Output = Result<()>> + Send;

    /// Forget the buckets untouched since `before`, which are full again if `before` is at least
    /// [`ALLOWANCE_REFILLS_MS`] ago.
    fn sweep_allowances(&self, before: i64) -> impl Future<Output = Result<()>> + Send;

    /// Keep this phone's push token, with the protocol minor its app speaks (0 when it did not
    /// say). False when `device` is not a live phone of `account`.
    fn save_push_token(
        &self,
        account: &AccountId,
        device: &DeviceId,
        platform: &str,
        token: &str,
        minor: u16,
        now: i64,
    ) -> impl Future<Output = Result<bool>> + Send;

    fn notification_preferences(
        &self,
        account: &AccountId,
    ) -> impl Future<Output = Result<NotificationPreferences>> + Send;

    fn set_notification_preferences(
        &self,
        account: &AccountId,
        preferences: &NotificationPreferences,
    ) -> impl Future<Output = Result<()>> + Send;

    /// Record a notice once per account and event key. A repeat is the same id and is not fresh.
    /// When it is fresh and not suppressed, one queued delivery is opened for each live phone,
    /// or for each whose app is new enough for it ([`IncomingNotice::since`]).
    fn accept_notice(
        &self,
        account: &AccountId,
        notice: &IncomingNotice,
        now: i64,
    ) -> impl Future<Output = Result<NoticeRecord>> + Send;

    /// Expire what has lapsed, take back claims older than [`CLAIM_LEASE_MS`], drop what the
    /// preferences now refuse, keep the newest [`crate::FLUSH_CAP`] queued deliveries per phone,
    /// and return those that have a token on a phone that is still signed in.
    fn prepare_flush(
        &self,
        account: &AccountId,
        now: i64,
    ) -> impl Future<Output = Result<Vec<NoticeToSend>>> + Send;

    /// Claim a queued delivery so a second flush does not send it too. The claim time, when this
    /// caller took it. `None` when it was not queued.
    fn claim_delivery(
        &self,
        notice: &str,
        device: &DeviceId,
        now: i64,
    ) -> impl Future<Output = Result<Option<i64>>> + Send;

    /// Finish a delivery this caller still holds. A row claimed again after the lease is left
    /// for whoever holds it now.
    fn finish_delivery(
        &self,
        notice: &str,
        device: &DeviceId,
        claimed_at: i64,
        end: DeliveryEnd,
    ) -> impl Future<Output = Result<()>> + Send;

    /// The notice, when it belongs to `account`.
    fn notice_for(
        &self,
        account: &AccountId,
        id: &str,
    ) -> impl Future<Output = Result<Option<NoticePage>>> + Send;

    /// Apply one sync op from `host`, in one step: an op applied before is answered as it was;
    /// otherwise [`crate::sync::decide`] says what it comes to, and a write takes the account's
    /// next cursor, is entered in the change log, and remembers the op. Creating a project links
    /// `host` to it; deleting one deletes every record of it, each with a cursor of its own.
    fn apply_sync_op(
        &self,
        account: &AccountId,
        host: &HostId,
        op: &SyncOp,
        now: i64,
    ) -> impl Future<Output = Result<Applied>> + Send;

    /// At most `limit` records of the projects `host` is linked to, changed after `after`,
    /// oldest change first. Expired when `after` is below the account's floor or past its head.
    fn sync_pull(
        &self,
        account: &AccountId,
        host: &HostId,
        after: Cursor,
        limit: usize,
    ) -> impl Future<Output = Result<Pulled>> + Send;

    /// At most `limit` records of `project`, or of every project `host` is linked to, with ids
    /// after `after`, by id, tombstones included. The head is read first. `None` when `project`
    /// is named and `host` is not linked to it.
    fn sync_snapshot(
        &self,
        account: &AccountId,
        host: &HostId,
        project: Option<&SyncId>,
        after: Option<&SyncId>,
        limit: usize,
    ) -> impl Future<Output = Result<Option<Snapshot>>> + Send;

    /// The account's projects that are not deleted, by id, and whether `host` is linked to each.
    fn sync_projects(
        &self,
        account: &AccountId,
        host: &HostId,
    ) -> impl Future<Output = Result<Vec<SyncProject>>> + Send;

    /// Link `host` to `project`, or unlink it. False when there is no such project, or, to link,
    /// when it is deleted.
    fn sync_link(
        &self,
        account: &AccountId,
        host: &HostId,
        project: &SyncId,
        linked: bool,
        now: i64,
    ) -> impl Future<Output = Result<bool>> + Send;

    /// Up to `limit` rows of the journal not yet written out (`crate::journal`), oldest first.
    fn journal_unwritten(
        &self,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<journal::Row>>> + Send;

    /// Up to `limit` rows of the journal, written out or not, whose keys sort after `after` (or
    /// from the first) and before `before`, oldest first. For an operator's service reading what
    /// was closed ([`crate::service::ControlService::operator_deleted`]).
    fn journal_between(
        &self,
        after: Option<&str>,
        before: &str,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<journal::Row>>> + Send;

    /// Note that these rows are written out. Unknown keys are passed over.
    fn journal_written(&self, keys: &[String]) -> impl Future<Output = Result<()>> + Send;

    /// Which of these keys the records hold, written out or not.
    fn journal_known(
        &self,
        keys: &[String],
    ) -> impl Future<Output = Result<BTreeSet<String>>> + Send;

    /// The greatest key the records hold.
    fn journal_latest(&self) -> impl Future<Output = Result<Option<String>>> + Send;

    /// Close what an entry of the journal closed, and note its key as held and written out, in
    /// one step. Nothing is done, and `false` is the answer, when the records hold the key
    /// already; otherwise whether anything was still open. Writes no entry of its own.
    fn replay(
        &self,
        row: &journal::Row,
        entry: &Entry,
        now: i64,
    ) -> impl Future<Output = Result<bool>> + Send;

    /// The account's own row. `None` when there is no such account.
    fn account_row(
        &self,
        account: &AccountId,
    ) -> impl Future<Output = Result<Option<AccountRow>>> + Send;

    /// The account's phones that have a push route, by device: never the token.
    fn push_routes(
        &self,
        account: &AccountId,
    ) -> impl Future<Output = Result<Vec<PushRoute>>> + Send;

    /// At most `limit` of the account's synced records that have a body, of every project, with
    /// ids after `after`, by id: no tombstones and no pruned markers. With whether more follow.
    fn exported_records(
        &self,
        account: &AccountId,
        after: Option<&SyncId>,
        limit: usize,
    ) -> impl Future<Output = Result<(Vec<SyncRecord>, bool)>> + Send;

    /// Delete at most `batch` of each: tombstones and changes older than `changes_before`
    /// (raising each account's floor past the tombstones), ops older than `ops_before`, and links
    /// to projects whose record is gone. The most any one of them deleted.
    fn prune_sync(
        &self,
        changes_before: i64,
        ops_before: i64,
        batch: usize,
    ) -> impl Future<Output = Result<usize>> + Send;
}

/// Records kept in this process. A restart forgets every account, device and credential: for
/// tests and trying the server out, not for running one. A clone shares them, and their signals,
/// as instances of a server share a database.
#[derive(Clone)]
pub struct MemoryRecords {
    state: Arc<Mutex<State>>,
    signals: broadcast::Sender<Signal>,
}

/// Signals waiting for a slow listener before it is told it missed some.
pub const SIGNALS_KEPT: usize = 256;

impl Default for MemoryRecords {
    fn default() -> Self {
        Self {
            state: Arc::default(),
            signals: broadcast::channel(SIGNALS_KEPT).0,
        }
    }
}

/// How many notices one account may still have waiting to be delivered. Already sent notices
/// do not count. Past this, a new one is remembered for deduplication and is not sent.
pub const OPEN_NOTICE_CAP: usize = 100;

/// How long a flush may hold a delivery before another flush may take it. Two minutes.
pub const CLAIM_LEASE_MS: i64 = 2 * 60 * 1000;

/// What a host asked the server to tell the phone. The words are already the server's own.
#[derive(Debug, Clone)]
pub struct IncomingNotice {
    pub id: String,
    pub event_key: String,
    pub category: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub expires_at: i64,
    /// Preferences refused it. Kept so a later change does not send it after the fact.
    pub suppressed: bool,
    /// A workflow notice's run. Absent otherwise, and dropped when it is not an id.
    pub run_id: Option<String>,
    pub step_id: Option<String>,
    /// An agent notice's workspace and terminal. Absent otherwise, and dropped when not ids.
    pub workspace_id: Option<String>,
    pub terminal_id: Option<String>,
    /// The host row of the computer that submitted it. The client does not choose this.
    pub host_id: Option<String>,
    /// Only phones that registered a push token saying their app speaks this protocol minor are
    /// told. 0 for every phone.
    pub since: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeRecord {
    pub id: String,
    pub fresh: bool,
    pub suppressed: bool,
}

#[derive(Debug, Clone)]
pub struct NoticeToSend {
    pub notice_id: String,
    pub device: DeviceId,
    pub platform: String,
    pub token: String,
    pub title: String,
    pub body: String,
    pub category: String,
    pub event_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticePage {
    pub id: String,
    pub category: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub run_id: Option<String>,
    pub step_id: Option<String>,
    pub workspace_id: Option<String>,
    pub terminal_id: Option<String>,
    pub host_id: Option<String>,
}

/// What a delivery attempt came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryEnd {
    /// The provider accepted it.
    Sent,
    /// The phone or the provider could not be reached. Try again later.
    Again,
    /// The provider says the token is gone. Forget it and try again when a new one is registered.
    Gone,
}

#[derive(Clone)]
struct PushTokenRow {
    account: String,
    platform: String,
    token: String,
    /// The protocol minor its app speaks, 0 when it did not say.
    minor: u16,
    updated_at: i64,
}

#[derive(Clone)]
struct NoticeRow {
    id: String,
    account: String,
    event_key: String,
    category: String,
    kind: String,
    title: String,
    body: String,
    expires_at: i64,
    suppressed: bool,
    run_id: Option<String>,
    step_id: Option<String>,
    workspace_id: Option<String>,
    terminal_id: Option<String>,
    host_id: Option<String>,
}

#[derive(Clone)]
struct DeliveryRow {
    notice: String,
    device: String,
    state: &'static str,
    queued_at: i64,
    expires_at: i64,
    claimed_at: Option<i64>,
}

fn undelivered(state: &State, account: &str) -> usize {
    state
        .deliveries
        .iter()
        .filter(|delivery| matches!(delivery.state, "queued" | "sending"))
        .filter(|delivery| {
            state
                .notices
                .iter()
                .any(|notice| notice.id == delivery.notice && notice.account == account)
        })
        .count()
}

fn claim_expired(claimed_at: Option<i64>, now: i64) -> bool {
    claimed_at.is_none_or(|at| now.saturating_sub(at) >= CLAIM_LEASE_MS)
}

/// Whether a notice of `category` (the wire name) and `kind` is one `preferences` still
/// delivers.
pub(crate) fn notice_allowed(
    preferences: &NotificationPreferences,
    category: &str,
    kind: &str,
) -> bool {
    crate::notices::category_of(category).is_some_and(|category| preferences.allows(category, kind))
}

/// Every notice `preferences` refuses now, as `category:kind` by the wire names: what a queue
/// is cleared of when a switch was turned off after its notices were queued.
pub(crate) fn refused_notices(preferences: &NotificationPreferences) -> Vec<String> {
    remote_proto::notify::NOTICES
        .iter()
        .filter(|(category, kind)| !preferences.allows(*category, kind))
        .map(|(category, kind)| format!("{}:{kind}", crate::notices::wire_name(*category)))
        .collect()
}

#[derive(Default, Clone)]
struct State {
    /// Each with when it was made.
    accounts: HashMap<(String, String), (AccountId, i64)>,
    logins: Vec<PendingLogin>,
    handoffs: Vec<Handoff>,
    devices: Vec<Device>,
    access: HashMap<TokenHash, Access>,
    refresh: HashMap<TokenHash, Refresh>,
    /// With when each was removed.
    hosts: Vec<(Host, Option<i64>)>,
    /// With the misses counted against each.
    offers: Vec<(HostOffer, i32)>,
    grants: Vec<GrantRecord>,
    links: HashMap<HostId, LinkPlace>,
    /// Each gate's and key's bucket: what it held, and when.
    allowances: HashMap<(String, TokenHash), (f64, i64)>,
    push_tokens: HashMap<String, PushTokenRow>,
    preferences: HashMap<String, NotificationPreferences>,
    notices: Vec<NoticeRow>,
    deliveries: Vec<DeliveryRow>,
    sync: HashMap<String, AccountSync>,
    /// The credentials of deleted accounts' devices, with when each would have lapsed.
    deleted: HashMap<TokenHash, i64>,
    usage: HashMap<(AccountId, i64), UsageDay>,
    usage_devices: HashMap<(AccountId, i64), BTreeSet<DeviceId>>,
    /// The journal's rows by key: each entry, and whether it is written out.
    journal: BTreeMap<String, (String, bool)>,
}

/// One account's synced records.
#[derive(Default, Clone)]
struct AccountSync {
    head: Cursor,
    floor: Cursor,
    records: BTreeMap<SyncId, SyncRecord>,
    /// The change log: each change's cursor and when it was made.
    changes: Vec<(Cursor, i64)>,
    /// Ops applied: the revision and cursor each made, and when.
    ops: HashMap<OpId, (Revision, Cursor, i64)>,
    links: BTreeSet<(SyncId, HostId)>,
    /// Tombstones past retention, kept as markers that pulls and snapshots no longer return.
    pruned: BTreeSet<SyncId>,
}

impl AccountSync {
    fn linked(&self, project: &SyncId, host: &HostId) -> bool {
        self.links.contains(&(project.clone(), host.clone()))
    }

    fn project(&self, id: &SyncId) -> Option<&SyncRecord> {
        self.records
            .get(id)
            .filter(|record| record.kind == RecordKind::Project)
    }

    /// Write `record` at the next cursor.
    fn write(&mut self, mut record: SyncRecord, now: i64) -> Cursor {
        self.head += 1;
        record.cursor = self.head;
        self.changes.push((self.head, now));
        self.records.insert(record.id.clone(), record);
        self.head
    }
}

#[derive(Debug, Clone)]
struct Access {
    device: DeviceId,
    expires_at: i64,
    used: bool,
}

#[derive(Debug, Clone)]
struct Refresh {
    device: DeviceId,
    expires_at: i64,
    /// When it was traded in. Kept so that presenting it again is recognised as reuse, or as a
    /// retry.
    spent_at: Option<i64>,
    /// What was issued in its place: refresh, then access.
    successor: Option<(TokenHash, TokenHash)>,
    /// Presented once more as a retry already.
    retried: bool,
}

impl MemoryRecords {
    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> Result<T> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| RecordsError("a writer panicked".into()))?;
        Ok(f(&mut state))
    }

    /// A copy of everything as it is now, sharing nothing with it from then on: for a test, the
    /// backup a database restored from would be.
    pub fn backup(&self) -> Result<Self> {
        Ok(Self {
            state: Arc::new(Mutex::new(self.with(|s| s.clone())?)),
            signals: broadcast::channel(SIGNALS_KEPT).0,
        })
    }

    /// How many accounts exist, for a test to check that a refused sign-in created none.
    pub fn account_count(&self) -> usize {
        self.with(|s| s.accounts.len()).unwrap_or_default()
    }
}

impl State {
    /// [`Records::delete_account`]'s step, without its journal entry.
    fn delete_account(&mut self, account: &AccountId, now: i64) -> Option<Deleted> {
        let s = self;
        let before = s.accounts.len();
        s.accounts.retain(|_, (id, _)| id != account);
        if s.accounts.len() == before {
            return None;
        }
        let devices: BTreeSet<String> = s
            .devices
            .iter()
            .filter(|d| d.account == *account)
            .map(|d| d.id.as_str().to_owned())
            .collect();
        let hosts: BTreeSet<HostId> = s
            .hosts
            .iter()
            .filter(|(h, _)| h.account == *account)
            .map(|(h, _)| h.id.clone())
            .collect();
        s.deleted.retain(|_, until| *until > now);
        let ours = |device: &DeviceId| devices.contains(device.as_str());
        for (hash, access) in s.access.iter().filter(|(_, a)| ours(&a.device)) {
            s.deleted.insert(*hash, access.expires_at);
        }
        for (hash, refresh) in s.refresh.iter().filter(|(_, r)| ours(&r.device)) {
            s.deleted.insert(*hash, refresh.expires_at);
        }
        s.access.retain(|_, a| !ours(&a.device));
        s.refresh.retain(|_, r| !ours(&r.device));
        s.devices.retain(|d| d.account != *account);
        s.hosts.retain(|(h, _)| h.account != *account);
        s.offers.retain(|(o, _)| o.account != *account);
        s.grants.retain(|g| g.account != *account);
        s.links.retain(|host, _| !hosts.contains(host));
        s.handoffs.retain(|h| h.account != *account);
        s.push_tokens.retain(|_, row| row.account != account.0);
        s.preferences.remove(&account.0);
        s.usage.retain(|(a, _), _| a != account);
        s.usage_devices.retain(|(a, _), _| a != account);
        let notices: BTreeSet<String> = s
            .notices
            .iter()
            .filter(|n| n.account == account.0)
            .map(|n| n.id.clone())
            .collect();
        s.notices.retain(|n| n.account != account.0);
        s.deliveries
            .retain(|d| !notices.contains(&d.notice) && !devices.contains(&d.device));
        let records = s
            .sync
            .remove(&account.0)
            .map_or(0, |sync| sync.records.len());
        Some(Deleted {
            devices: devices.len(),
            hosts: hosts.len(),
            records,
        })
    }

    /// A journal row for this entry, not yet written out.
    fn write(&mut self, entry: &Entry) {
        let row = journal::Row::of(entry);
        self.journal.insert(row.key, (row.body, false));
    }

    /// Revoke these devices of the account, or every one, unless already revoked. The ones it
    /// revoked.
    fn revoke_devices(
        &mut self,
        account: &AccountId,
        only: Option<&[String]>,
        revoked: Revoked,
    ) -> Vec<String> {
        let mut newly = Vec::new();
        let mut gone = Vec::new();
        for device in &mut self.devices {
            if device.account != *account
                || only.is_some_and(|ids| !ids.iter().any(|id| id == device.id.as_str()))
            {
                continue;
            }
            gone.push(device.id.as_str().to_owned());
            if device.revoked.is_none() {
                device.revoked = Some(revoked);
                newly.push(device.id.as_str().to_owned());
            }
        }
        for id in gone {
            self.push_tokens.remove(&id);
        }
        newly
    }

    /// Revoke a grant that is pending or in force. `None` when the account has no such grant;
    /// otherwise whether it was still open.
    fn revoke_grant(&mut self, account: &AccountId, id: &GrantId, now: i64) -> Option<bool> {
        let grant = self
            .grants
            .iter_mut()
            .find(|g| g.id == *id && g.account == *account)?;
        let open = matches!(grant.status, GrantStatus::Pending | GrantStatus::Approved);
        if open {
            grant.status = GrantStatus::Revoked;
            grant.decided_at = Some(now);
        }
        Some(open)
    }

    /// [`Records::remove_host`]'s step, without its journal entry.
    fn remove_host(&mut self, account: &AccountId, id: &HostId, now: i64) -> bool {
        let Some((_, removed)) = self
            .hosts
            .iter_mut()
            .find(|(h, removed)| h.id == *id && h.account == *account && removed.is_none())
        else {
            return false;
        };
        *removed = Some(now);
        self.offers.retain(|(o, _)| o.host != *id);
        for grant in &mut self.grants {
            if grant.host == *id
                && matches!(grant.status, GrantStatus::Pending | GrantStatus::Approved)
            {
                grant.status = GrantStatus::Revoked;
                grant.decided_at = Some(now);
            }
        }
        true
    }

    fn issue(&mut self, device: &DeviceId, issued: Issued) {
        self.access.insert(
            issued.access,
            Access {
                device: device.clone(),
                expires_at: issued.access_expires_at,
                used: false,
            },
        );
        self.refresh.insert(
            issued.refresh,
            Refresh {
                device: device.clone(),
                expires_at: issued.refresh_expires_at,
                spent_at: None,
                successor: None,
                retried: false,
            },
        );
    }

    fn device_mut(&mut self, id: &DeviceId) -> Option<&mut Device> {
        self.devices.iter_mut().find(|d| d.id == *id)
    }

    fn host(&self, account: &AccountId, id: &HostId) -> Option<Host> {
        let (host, _) = self
            .hosts
            .iter()
            .find(|(h, removed)| h.id == *id && h.account == *account && removed.is_none())?;
        let mut host = host.clone();
        host.last_seen_at = self
            .devices
            .iter()
            .find(|d| d.id == host.device)
            .and_then(|d| d.last_seen_at);
        Some(host)
    }

    fn view(&self, grant: &GrantRecord) -> GrantView {
        let device = self.devices.iter().find(|d| d.id == grant.device);
        GrantView {
            host_name: self
                .hosts
                .iter()
                .find(|(h, _)| h.id == grant.host)
                .map(|(h, _)| h.name.clone())
                .unwrap_or_default(),
            device_name: device.map(|d| d.name.clone()).unwrap_or_default(),
            device_revoked: device.is_none_or(|d| d.revoked.is_some()),
            device_kind: device.map(|d| d.kind),
            host_protocol_minor: self
                .hosts
                .iter()
                .find(|(host, _)| host.id == grant.host)
                .and_then(|(host, _)| host.protocol_minor),
            grant: grant.clone(),
        }
    }
}

impl Records for MemoryRecords {
    async fn account(&self, issuer: &str, subject: &str, now: i64) -> Result<AccountId> {
        self.with(|s| {
            s.accounts
                .entry((issuer.to_owned(), subject.to_owned()))
                .or_insert_with(|| (AccountId(uuid::Uuid::new_v4().to_string()), now))
                .0
                .clone()
        })
    }

    async fn find_account(&self, issuer: &str, subject: &str) -> Result<Option<AccountId>> {
        self.with(|s| {
            s.accounts
                .get(&(issuer.to_owned(), subject.to_owned()))
                .map(|(id, _)| id.clone())
        })
    }

    async fn delete_account(&self, account: &AccountId, now: i64) -> Result<Option<Deleted>> {
        self.with(|s| {
            let deleted = s.delete_account(account, now)?;
            s.write(&Entry::new(
                now,
                Closed::AccountDeleted {
                    account: account.0.clone(),
                },
            ));
            Some(deleted)
        })
    }

    async fn deleted_credential(&self, credential: &TokenHash, now: i64) -> Result<bool> {
        self.with(|s| s.deleted.get(credential).is_some_and(|until| *until > now))
    }

    async fn add_usage(&self, deltas: &[UsageDelta], now: i64) -> Result<()> {
        self.with(|s| {
            for delta in deltas {
                let known = s.accounts.values().any(|(id, _)| *id == delta.account);
                if !known {
                    continue;
                }
                let theirs: BTreeSet<&DeviceId> = s
                    .devices
                    .iter()
                    .filter(|d| d.account == delta.account)
                    .map(|d| &d.id)
                    .collect();
                let seen = s
                    .usage_devices
                    .entry((delta.account.clone(), delta.day))
                    .or_default();
                seen.extend(delta.devices.iter().filter(|d| theirs.contains(d)).cloned());
                let active = seen.len() as u64;
                let day = s
                    .usage
                    .entry((delta.account.clone(), delta.day))
                    .or_insert_with(|| UsageDay {
                        account: delta.account.clone(),
                        day: delta.day,
                        relay_bytes: 0,
                        peak_streams: 0,
                        sync_bytes: 0,
                        active_devices: 0,
                    });
                day.relay_bytes = day.relay_bytes.saturating_add(delta.relay_bytes);
                day.peak_streams = day.peak_streams.max(delta.peak_streams);
                day.sync_bytes = day.sync_bytes.saturating_add(delta.sync_bytes);
                day.active_devices = active;
            }
            let today = crate::usage::day_of(now);
            s.usage_devices.retain(|(_, day), _| *day >= today - 1);
            s.usage
                .retain(|(_, day), _| *day >= today - crate::usage::USAGE_RETENTION_DAYS);
        })
    }

    async fn usage(&self, from: i64, to: i64) -> Result<Vec<UsageDay>> {
        self.with(|s| {
            let mut days: Vec<UsageDay> = s
                .usage
                .values()
                .filter(|u| (from..=to).contains(&u.day))
                .cloned()
                .collect();
            days.sort_by(|a, b| (a.day, &a.account.0).cmp(&(b.day, &b.account.0)));
            days
        })
    }

    async fn account_usage(&self, account: &AccountId) -> Result<Vec<UsageDay>> {
        self.with(|s| {
            let mut days: Vec<UsageDay> = s
                .usage
                .values()
                .filter(|u| u.account == *account)
                .cloned()
                .collect();
            days.sort_by_key(|u| u.day);
            days
        })
    }

    async fn sync_bytes(&self, account: &AccountId) -> Result<u64> {
        self.with(|s| {
            s.sync.get(&account.0).map_or(0, |sync| {
                sync.records
                    .values()
                    .filter_map(|r| r.body.as_ref())
                    .map(|body| body.to_string().len() as u64)
                    .sum()
            })
        })
    }

    async fn put_login(&self, login: PendingLogin, now: i64) -> Result<()> {
        self.with(|s| {
            s.logins.retain(|l| l.expires_at > now);
            s.logins.push(login);
        })
    }

    async fn take_login(&self, state: &TokenHash) -> Result<Option<PendingLogin>> {
        self.with(|s| {
            let at = s
                .logins
                .iter()
                .position(|l| tokens::same(&l.state, state))?;
            Some(s.logins.swap_remove(at))
        })
    }

    async fn put_handoff(&self, handoff: Handoff, now: i64) -> Result<()> {
        self.with(|s| {
            s.handoffs.retain(|h| h.expires_at > now);
            s.handoffs.push(handoff);
        })
    }

    async fn take_handoff(&self, code: &TokenHash) -> Result<Option<Handoff>> {
        self.with(|s| {
            let at = s
                .handoffs
                .iter()
                .position(|h| tokens::same(&h.code, code))?;
            Some(s.handoffs.swap_remove(at))
        })
    }

    async fn add_device(&self, device: Device, issued: Issued) -> Result<()> {
        self.with(|s| {
            s.issue(&device.id, issued);
            s.devices.push(device);
        })
    }

    async fn access(&self, access: &TokenHash) -> Result<Option<(Device, i64)>> {
        self.with(|s| {
            let access = s.access.get_mut(access)?;
            access.used = true;
            let (owner, expires_at) = (access.device.clone(), access.expires_at);
            let device = s.devices.iter().find(|d| d.id == owner)?.clone();
            Some((device, expires_at))
        })
    }

    async fn rotate(&self, refresh: &TokenHash, issued: Issued, now: i64) -> Result<Rotation> {
        self.with(|s| {
            let Some(old) = s.refresh.get(refresh).cloned() else {
                return Rotation::Unknown;
            };
            let Some(device) = s.devices.iter().find(|d| d.id == old.device).cloned() else {
                return Rotation::Unknown;
            };
            if device.revoked.is_some() {
                return Rotation::Revoked;
            }
            if let Some(spent_at) = old.spent_at {
                // A retry: soon after, once, and with nothing issued in its place used.
                let unused = old.successor.as_ref().is_some_and(|(refresh, access)| {
                    s.refresh.get(refresh).is_some_and(|r| r.spent_at.is_none())
                        && s.access.get(access).is_some_and(|a| !a.used)
                });
                if !old.retried && now - spent_at < crate::REFRESH_RETRY_MS && unused {
                    if let Some((refresh, access)) = &old.successor {
                        s.refresh.remove(refresh);
                        s.access.remove(access);
                    }
                    if let Some(retried) = s.refresh.get_mut(refresh) {
                        retried.retried = true;
                        retried.successor = Some((issued.refresh, issued.access));
                    }
                    s.issue(&device.id, issued);
                    return Rotation::Retried(device);
                }
                if let Some(device) = s.device_mut(&old.device) {
                    device.revoked = Some(Revoked {
                        at: now,
                        reason: RevokeReason::RefreshReused,
                    });
                }
                s.write(&Entry::new(
                    now,
                    Closed::DevicesRevoked {
                        account: device.account.0.clone(),
                        devices: vec![device.id.as_str().to_owned()],
                        reason: journal::Reason::RefreshReused,
                    },
                ));
                return Rotation::Reused(device.account.clone());
            }
            if old.expires_at <= now {
                return Rotation::Expired;
            }
            if let Some(spent) = s.refresh.get_mut(refresh) {
                spent.spent_at = Some(now);
                spent.successor = Some((issued.refresh, issued.access));
            }
            s.issue(&device.id, issued);
            Rotation::Rotated(device)
        })
    }

    async fn seen(&self, device: &DeviceId, now: i64) -> Result<()> {
        self.with(|s| {
            if let Some(device) = s.device_mut(device) {
                if device
                    .last_seen_at
                    .is_none_or(|at| at <= now - SEEN_RESOLUTION_MS)
                {
                    device.last_seen_at = Some(now);
                }
            }
        })
    }

    async fn devices(&self, account: &AccountId) -> Result<Vec<Device>> {
        self.with(|s| {
            s.devices
                .iter()
                .filter(|d| d.account == *account)
                .cloned()
                .collect()
        })
    }

    async fn signed_in_devices(&self, account: &AccountId, now: i64) -> Result<usize> {
        self.with(|s| {
            s.devices
                .iter()
                .filter(|d| d.account == *account && d.revoked.is_none())
                .filter(|d| {
                    s.refresh
                        .values()
                        .any(|r| r.device == d.id && r.spent_at.is_none() && r.expires_at > now)
                })
                .count()
        })
    }

    async fn revoke(
        &self,
        account: &AccountId,
        device: &DeviceId,
        revoked: Revoked,
    ) -> Result<bool> {
        self.with(|s| {
            if !s
                .devices
                .iter()
                .any(|d| d.id == *device && d.account == *account)
            {
                return false;
            }
            let newly = s.revoke_devices(account, Some(&[device.as_str().to_owned()]), revoked);
            if !newly.is_empty() {
                s.write(&Entry::new(
                    revoked.at,
                    Closed::DevicesRevoked {
                        account: account.0.clone(),
                        devices: newly,
                        reason: revoked.reason.into(),
                    },
                ));
            }
            true
        })
    }

    async fn revoke_account(
        &self,
        issuer: &str,
        subject: &str,
        revoked: Revoked,
    ) -> Result<Option<usize>> {
        self.with(|s| {
            let account = s
                .accounts
                .get(&(issuer.to_owned(), subject.to_owned()))?
                .0
                .clone();
            let newly = s.revoke_devices(&account, None, revoked);
            let count = newly.len();
            if !newly.is_empty() {
                s.write(&Entry::new(
                    revoked.at,
                    Closed::DevicesRevoked {
                        account: account.0.clone(),
                        devices: newly,
                        reason: revoked.reason.into(),
                    },
                ));
            }
            Some(count)
        })
    }

    async fn add_host(&self, host: Host) -> Result<()> {
        self.with(|s| s.hosts.push((host, None)))
    }

    async fn rebind_host(
        &self,
        account: &AccountId,
        id: &HostId,
        device: &DeviceId,
        name: &str,
    ) -> Result<Option<Host>> {
        self.with(|s| {
            let (host, _) = s
                .hosts
                .iter_mut()
                .find(|(h, removed)| h.id == *id && h.account == *account && removed.is_none())?;
            host.device = device.clone();
            host.name = name.to_owned();
            // This process has not stated a protocol yet. The next offer or relay link does.
            host.protocol_minor = None;
            s.host(account, id)
        })
    }

    async fn host(&self, account: &AccountId, id: &HostId) -> Result<Option<Host>> {
        self.with(|s| s.host(account, id))
    }

    async fn note_host_protocol(
        &self,
        account: &AccountId,
        id: &HostId,
        minor: Option<u16>,
    ) -> Result<()> {
        self.with(|s| {
            if let Some((host, _)) = s.hosts.iter_mut().find(|(host, removed)| {
                host.id == *id && host.account == *account && removed.is_none()
            }) {
                host.protocol_minor = minor;
            }
        })
    }

    async fn hosts(&self, account: &AccountId) -> Result<Vec<Host>> {
        self.with(|s| {
            let ids: Vec<HostId> = s.hosts.iter().map(|(h, _)| h.id.clone()).collect();
            ids.iter().filter_map(|id| s.host(account, id)).collect()
        })
    }

    async fn put_offer(&self, offer: HostOffer, now: i64) -> Result<()> {
        self.with(|s| {
            s.offers
                .retain(|(o, _)| o.expires_at > now && o.host != offer.host);
            s.offers.push((offer, 0));
        })
    }

    async fn redeem_offer(
        &self,
        account: &AccountId,
        key: &TokenHash,
        now: i64,
    ) -> Result<Redemption> {
        self.with(|s| {
            let open = |o: &HostOffer, misses: i32| {
                o.account == *account && o.expires_at > now && misses < MAX_OFFER_MISSES
            };
            let found = s.offers.iter().position(|(o, misses)| {
                open(o, *misses) && (tokens::same(&o.secret, key) || tokens::same(&o.code, key))
            });
            match found {
                Some(at) => Redemption::Taken(s.offers.swap_remove(at).0),
                None => {
                    for (o, misses) in &mut s.offers {
                        if open(o, *misses) {
                            *misses += 1;
                        }
                    }
                    Redemption::Missed
                }
            }
        })
    }

    async fn add_grant(&self, grant: GrantRecord) -> Result<()> {
        self.with(|s| s.grants.push(grant))
    }

    async fn grants(&self, account: &AccountId, filter: GrantFilter) -> Result<Vec<GrantView>> {
        self.with(|s| {
            let mut views: Vec<GrantView> = s
                .grants
                .iter()
                .filter(|g| g.account == *account)
                .filter(|g| match &filter {
                    GrantFilter::One(id) => g.id == *id,
                    GrantFilter::OfHost(host) => g.host == *host,
                    GrantFilter::ForDevice(device) => g.device == *device,
                    GrantFilter::All => true,
                })
                .map(|g| s.view(g))
                .collect();
            views.sort_by_key(|v| std::cmp::Reverse(v.grant.created_at));
            views
        })
    }

    async fn decide(
        &self,
        account: &AccountId,
        id: &GrantId,
        decision: Decision,
        now: i64,
    ) -> Result<Option<GrantRecord>> {
        self.with(|s| {
            let at = s.grants.iter().position(|g| {
                g.id == *id
                    && g.account == *account
                    && g.status == GrantStatus::Pending
                    && g.expires_at > now
            })?;
            let (host, device) = (s.grants[at].host.clone(), s.grants[at].device.clone());
            if let Decision::Approve { .. } = decision {
                for other in &mut s.grants {
                    if other.host == host
                        && other.device == device
                        && other.status == GrantStatus::Approved
                    {
                        other.status = GrantStatus::Revoked;
                        other.decided_at = Some(now);
                    }
                }
            }
            let grant = &mut s.grants[at];
            match decision {
                Decision::Approve { scopes, projects } => {
                    grant.status = GrantStatus::Approved;
                    grant.scopes = scopes;
                    grant.projects = Some(projects);
                }
                Decision::Deny => grant.status = GrantStatus::Denied,
            }
            grant.decided_at = Some(now);
            Some(grant.clone())
        })
    }

    async fn revoke_grant(&self, account: &AccountId, id: &GrantId, now: i64) -> Result<bool> {
        self.with(|s| match s.revoke_grant(account, id, now) {
            None => false,
            Some(open) => {
                if open {
                    s.write(&Entry::new(
                        now,
                        Closed::GrantRevoked {
                            account: account.0.clone(),
                            grant: id.as_str().to_owned(),
                        },
                    ));
                }
                true
            }
        })
    }

    async fn remove_host(&self, account: &AccountId, id: &HostId, now: i64) -> Result<bool> {
        self.with(|s| {
            let removed = s.remove_host(account, id, now);
            if removed {
                s.write(&Entry::new(
                    now,
                    Closed::HostRemoved {
                        account: account.0.clone(),
                        host: id.as_str().to_owned(),
                    },
                ));
            }
            removed
        })
    }

    async fn put_link(&self, place: LinkPlace) -> Result<()> {
        self.with(|s| {
            s.links.insert(place.host.clone(), place);
        })
    }

    async fn link_place(&self, host: &HostId) -> Result<Option<LinkPlace>> {
        self.with(|s| s.links.get(host).cloned())
    }

    async fn keep_links(&self, instance: &str, now: i64) -> Result<Vec<LinkPlace>> {
        self.with(|s| {
            s.links
                .values_mut()
                .filter(|place| place.instance == instance)
                .map(|place| {
                    place.seen_at = now;
                    place.clone()
                })
                .collect()
        })
    }

    async fn drop_link(&self, host: &HostId, link: &str) -> Result<()> {
        self.with(|s| {
            if s.links.get(host).is_some_and(|place| place.link == link) {
                s.links.remove(host);
            }
        })
    }

    async fn signal(&self, signal: Signal) -> Result<()> {
        // Nobody listening is not a failure: there is nothing to hasten.
        let _ = self.signals.send(signal);
        Ok(())
    }

    fn signals(&self) -> broadcast::Receiver<Signal> {
        let listening = self.signals.subscribe();
        let _ = self.signals.send(Signal::RecheckAll);
        listening
    }

    async fn pending_on_links(&self, instance: &str, now: i64) -> Result<Vec<(HostId, GrantId)>> {
        self.with(|s| {
            s.grants
                .iter()
                .filter(|g| g.status == GrantStatus::Pending && g.expires_at > now)
                .filter(|g| {
                    s.links
                        .get(&g.host)
                        .is_some_and(|place| place.instance == instance)
                })
                .map(|g| (g.host.clone(), g.id.clone()))
                .collect()
        })
    }

    async fn take_allowance(
        &self,
        gate: &str,
        key: &TokenHash,
        per_minute: u32,
        now: i64,
    ) -> Result<Allowance> {
        let per_minute = f64::from(per_minute.max(1));
        self.with(|s| {
            let bucket = s
                .allowances
                .entry((gate.to_owned(), *key))
                .or_insert((per_minute, now));
            let tokens = refilled(bucket.0, bucket.1, per_minute, now);
            let taken = tokens >= 1.0;
            let left = if taken { tokens - 1.0 } else { tokens };
            *bucket = (left, bucket.1.max(now));
            allowance(taken, left, per_minute)
        })
    }

    async fn return_allowance(&self, gate: &str, key: &TokenHash, per_minute: u32) -> Result<()> {
        let per_minute = f64::from(per_minute.max(1));
        self.with(|s| {
            if let Some(bucket) = s.allowances.get_mut(&(gate.to_owned(), *key)) {
                bucket.0 = (bucket.0 + 1.0).min(per_minute);
            }
        })
    }

    async fn sweep_allowances(&self, before: i64) -> Result<()> {
        self.with(|s| s.allowances.retain(|_, (_, at)| *at >= before))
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
        self.with(|s| {
            let live = s.devices.iter().any(|d| {
                d.id == *device
                    && d.account == *account
                    && d.kind == DeviceKind::Phone
                    && d.revoked.is_none()
            });
            if !live {
                return false;
            }
            s.push_tokens.insert(
                device.as_str().to_owned(),
                PushTokenRow {
                    account: account.0.clone(),
                    platform: platform.to_owned(),
                    token: token.to_owned(),
                    minor,
                    updated_at: now,
                },
            );
            true
        })
    }

    async fn notification_preferences(
        &self,
        account: &AccountId,
    ) -> Result<NotificationPreferences> {
        self.with(|s| s.preferences.get(&account.0).cloned().unwrap_or_default())
    }

    async fn set_notification_preferences(
        &self,
        account: &AccountId,
        preferences: &NotificationPreferences,
    ) -> Result<()> {
        self.with(|s| {
            let mut kept = preferences.clone();
            let before = s.preferences.get(&account.0);
            if kept.agent.is_none() {
                kept.agent = before.and_then(|p| p.agent);
            }
            if kept.agent_finished.is_none() {
                kept.agent_finished = before.and_then(|p| p.agent_finished);
            }
            if kept.device.is_none() {
                kept.device = before.and_then(|p| p.device);
            }
            s.preferences.insert(account.0.clone(), kept);
        })
    }

    async fn accept_notice(
        &self,
        account: &AccountId,
        notice: &IncomingNotice,
        now: i64,
    ) -> Result<NoticeRecord> {
        self.with(|s| {
            let gone: Vec<String> = s
                .notices
                .iter()
                .filter(|n| n.account == account.0 && n.expires_at <= now)
                .map(|n| n.id.clone())
                .collect();
            s.notices
                .retain(|n| n.account != account.0 || n.expires_at > now);
            s.deliveries.retain(|d| !gone.contains(&d.notice));
            if let Some(existing) = s
                .notices
                .iter()
                .find(|n| n.account == account.0 && n.event_key == notice.event_key)
            {
                return NoticeRecord {
                    id: existing.id.clone(),
                    fresh: false,
                    suppressed: existing.suppressed,
                };
            }
            let open = undelivered(s, &account.0);
            let suppressed = notice.suppressed || open >= OPEN_NOTICE_CAP;
            if !notice.suppressed && open >= OPEN_NOTICE_CAP {
                tracing::warn!(
                    account = %account.0,
                    count = open,
                    "notice cap dropped a notice"
                );
            }
            s.notices.push(NoticeRow {
                id: notice.id.clone(),
                account: account.0.clone(),
                event_key: notice.event_key.clone(),
                category: notice.category.clone(),
                kind: notice.kind.clone(),
                title: notice.title.clone(),
                body: notice.body.clone(),
                expires_at: notice.expires_at,
                suppressed,
                run_id: notice.run_id.clone(),
                step_id: notice.step_id.clone(),
                workspace_id: notice.workspace_id.clone(),
                terminal_id: notice.terminal_id.clone(),
                host_id: notice.host_id.clone(),
            });
            if !suppressed {
                let new_enough = |device: &str| {
                    let minor = s.push_tokens.get(device).map(|row| row.minor);
                    notice.since == 0 || minor.is_some_and(|minor| minor >= notice.since)
                };
                for device in s.devices.iter().filter(|d| {
                    d.account == *account
                        && d.kind == DeviceKind::Phone
                        && d.revoked.is_none()
                        && new_enough(d.id.as_str())
                }) {
                    s.deliveries.push(DeliveryRow {
                        notice: notice.id.clone(),
                        device: device.id.as_str().to_owned(),
                        state: "queued",
                        queued_at: now,
                        expires_at: notice.expires_at,
                        claimed_at: None,
                    });
                }
            }
            NoticeRecord {
                id: notice.id.clone(),
                fresh: true,
                suppressed,
            }
        })
    }

    async fn prepare_flush(&self, account: &AccountId, now: i64) -> Result<Vec<NoticeToSend>> {
        self.with(|s| s.prepare_flush(account, now))
    }

    async fn claim_delivery(
        &self,
        notice: &str,
        device: &DeviceId,
        now: i64,
    ) -> Result<Option<i64>> {
        self.with(|s| {
            let row = s.deliveries.iter_mut().find(|d| {
                d.notice == notice && d.device == device.as_str() && d.state == "queued"
            })?;
            row.state = "sending";
            row.claimed_at = Some(now);
            Some(now)
        })
    }

    async fn finish_delivery(
        &self,
        notice: &str,
        device: &DeviceId,
        claimed_at: i64,
        end: DeliveryEnd,
    ) -> Result<()> {
        self.with(|s| {
            let found = s.deliveries.iter().position(|d| {
                d.notice == notice
                    && d.device == device.as_str()
                    && d.state == "sending"
                    && d.claimed_at == Some(claimed_at)
            });
            let Some(index) = found else {
                return;
            };
            match end {
                DeliveryEnd::Sent => s.deliveries[index].state = "sent",
                DeliveryEnd::Again | DeliveryEnd::Gone => {
                    s.deliveries[index].state = "queued";
                    s.deliveries[index].claimed_at = None;
                }
            }
            if end == DeliveryEnd::Gone {
                s.push_tokens.remove(device.as_str());
            }
        })
    }

    async fn notice_for(&self, account: &AccountId, id: &str) -> Result<Option<NoticePage>> {
        self.with(|s| {
            s.notices
                .iter()
                .find(|n| n.id == id && n.account == account.0)
                .map(|n| NoticePage {
                    id: n.id.clone(),
                    category: n.category.clone(),
                    kind: n.kind.clone(),
                    title: n.title.clone(),
                    body: n.body.clone(),
                    run_id: n.run_id.clone(),
                    step_id: n.step_id.clone(),
                    workspace_id: n.workspace_id.clone(),
                    terminal_id: n.terminal_id.clone(),
                    host_id: n.host_id.clone(),
                })
        })
    }

    async fn apply_sync_op(
        &self,
        account: &AccountId,
        host: &HostId,
        op: &SyncOp,
        now: i64,
    ) -> Result<Applied> {
        self.with(|s| {
            let live: BTreeSet<HostId> = s
                .hosts
                .iter()
                .filter(|(h, removed)| removed.is_none() && h.account == *account)
                .map(|(h, _)| h.id.clone())
                .collect();
            let sync = s.sync.entry(account.0.clone()).or_default();
            let nothing = |result| Applied {
                result,
                linked: Vec::new(),
            };
            if let Some(&(revision, cursor, _)) = sync.ops.get(&op.op) {
                return nothing(OpResult::Applied {
                    op: op.op.clone(),
                    revision,
                    cursor,
                });
            }
            let current = sync.records.get(&op.id).cloned();
            let project = match sync.project(&op.project) {
                None => ProjectState::Missing,
                Some(record) => ProjectState::Present {
                    deleted: record.deleted,
                    linked: sync.linked(&op.project, host),
                },
            };
            let write = match decide(op, current.as_ref(), project) {
                Verdict::Refused(error) => {
                    return nothing(OpResult::Refused {
                        op: op.op.clone(),
                        error,
                    })
                }
                Verdict::Conflict(current) => {
                    return nothing(OpResult::Conflict {
                        op: op.op.clone(),
                        current,
                    })
                }
                Verdict::Unchanged { revision, cursor } => {
                    sync.ops.insert(op.op.clone(), (revision, cursor, now));
                    return nothing(OpResult::Applied {
                        op: op.op.clone(),
                        revision,
                        cursor,
                    });
                }
                Verdict::Write(write) => write,
            };
            let cursor = sync.write(
                SyncRecord {
                    kind: op.kind,
                    id: op.id.clone(),
                    project: op.project.clone(),
                    revision: write.revision,
                    schema: write.schema,
                    body: write.body,
                    revoked: write.revoked,
                    deleted: write.deleted,
                    host: host.clone(),
                    changed_at: now,
                    cursor: 0,
                },
                now,
            );
            sync.ops
                .insert(op.op.clone(), (write.revision, cursor, now));
            if op.kind == RecordKind::Project && current.is_none() {
                sync.links.insert((op.id.clone(), host.clone()));
            }
            if write.cascade {
                let doomed: Vec<SyncRecord> = sync
                    .records
                    .values()
                    .filter(|r| r.project == op.project && r.id != op.project && !r.deleted)
                    .cloned()
                    .collect();
                for record in doomed {
                    sync.write(
                        SyncRecord {
                            revision: record.revision + 1,
                            body: None,
                            revoked: false,
                            deleted: true,
                            host: host.clone(),
                            changed_at: now,
                            ..record
                        },
                        now,
                    );
                }
            }
            let linked = sync
                .links
                .iter()
                .filter(|(project, linked)| *project == op.project && live.contains(linked))
                .map(|(_, linked)| linked.clone())
                .collect();
            Applied {
                result: OpResult::Applied {
                    op: op.op.clone(),
                    revision: write.revision,
                    cursor,
                },
                linked,
            }
        })
    }

    async fn sync_pull(
        &self,
        account: &AccountId,
        host: &HostId,
        after: Cursor,
        limit: usize,
    ) -> Result<Pulled> {
        self.with(|s| {
            let Some(sync) = s.sync.get(&account.0) else {
                return if after == 0 {
                    Pulled::Page {
                        records: Vec::new(),
                        more: false,
                    }
                } else {
                    Pulled::Expired
                };
            };
            if after < sync.floor || after > sync.head {
                return Pulled::Expired;
            }
            let mut records: Vec<SyncRecord> = sync
                .records
                .values()
                .filter(|r| r.cursor > after && sync.linked(&r.project, host))
                .cloned()
                .collect();
            records.sort_by_key(|r| r.cursor);
            let more = records.len() > limit;
            records.truncate(limit);
            Pulled::Page { records, more }
        })
    }

    async fn sync_snapshot(
        &self,
        account: &AccountId,
        host: &HostId,
        project: Option<&SyncId>,
        after: Option<&SyncId>,
        limit: usize,
    ) -> Result<Option<Snapshot>> {
        self.with(|s| {
            let empty = AccountSync::default();
            let sync = s.sync.get(&account.0).unwrap_or(&empty);
            if let Some(project) = project {
                if sync.project(project).is_none()
                    || sync.pruned.contains(project)
                    || !sync.linked(project, host)
                {
                    return None;
                }
            }
            let mut records: Vec<SyncRecord> = sync
                .records
                .values()
                .filter(|r| !sync.pruned.contains(&r.id))
                .filter(|r| project.is_none_or(|p| r.project == *p))
                .filter(|r| sync.linked(&r.project, host))
                .filter(|r| after.is_none_or(|after| r.id > *after))
                .take(limit + 1)
                .cloned()
                .collect();
            let more = records.len() > limit;
            records.truncate(limit);
            Some(Snapshot {
                records,
                head: sync.head,
                more,
            })
        })
    }

    async fn sync_projects(&self, account: &AccountId, host: &HostId) -> Result<Vec<SyncProject>> {
        self.with(|s| {
            let Some(sync) = s.sync.get(&account.0) else {
                return Vec::new();
            };
            sync.records
                .values()
                .filter(|r| r.kind == RecordKind::Project && !r.deleted)
                .map(|r| SyncProject {
                    record: r.clone(),
                    linked: sync.linked(&r.id, host),
                })
                .collect()
        })
    }

    async fn sync_link(
        &self,
        account: &AccountId,
        host: &HostId,
        project: &SyncId,
        linked: bool,
        _now: i64,
    ) -> Result<bool> {
        self.with(|s| {
            let Some(sync) = s.sync.get_mut(&account.0) else {
                return false;
            };
            let Some(record) = sync
                .project(project)
                .filter(|_| !sync.pruned.contains(project))
            else {
                return false;
            };
            let key = (project.clone(), host.clone());
            if !linked {
                sync.links.remove(&key);
                return true;
            }
            if record.deleted {
                return false;
            }
            sync.links.insert(key);
            true
        })
    }

    async fn journal_unwritten(&self, limit: usize) -> Result<Vec<journal::Row>> {
        self.with(|s| {
            s.journal
                .iter()
                .filter(|(_, (_, written))| !written)
                .take(limit)
                .map(|(key, (body, _))| journal::Row {
                    key: key.clone(),
                    body: body.clone(),
                })
                .collect()
        })
    }

    async fn journal_between(
        &self,
        after: Option<&str>,
        before: &str,
        limit: usize,
    ) -> Result<Vec<journal::Row>> {
        use std::ops::Bound;
        let after = after.map_or(Bound::Unbounded, |key| Bound::Excluded(key.to_owned()));
        let before = Bound::Excluded(before.to_owned());
        if matches!((&after, &before), (Bound::Excluded(a), Bound::Excluded(b)) if a >= b) {
            return Ok(Vec::new());
        }
        self.with(|s| {
            s.journal
                .range((after, before))
                .take(limit)
                .map(|(key, (body, _))| journal::Row {
                    key: key.clone(),
                    body: body.clone(),
                })
                .collect()
        })
    }

    async fn journal_written(&self, keys: &[String]) -> Result<()> {
        self.with(|s| {
            for key in keys {
                if let Some((_, written)) = s.journal.get_mut(key) {
                    *written = true;
                }
            }
        })
    }

    async fn journal_known(&self, keys: &[String]) -> Result<BTreeSet<String>> {
        self.with(|s| {
            keys.iter()
                .filter(|k| s.journal.contains_key(*k))
                .cloned()
                .collect()
        })
    }

    async fn journal_latest(&self) -> Result<Option<String>> {
        self.with(|s| s.journal.keys().next_back().cloned())
    }

    async fn replay(&self, row: &journal::Row, entry: &Entry, now: i64) -> Result<bool> {
        self.with(|s| {
            if s.journal.contains_key(&row.key) {
                return false;
            }
            let changed = match &entry.closed {
                Closed::DevicesRevoked {
                    account,
                    devices,
                    reason,
                } => !s
                    .revoke_devices(
                        &AccountId(account.clone()),
                        Some(devices),
                        Revoked {
                            at: entry.at,
                            reason: (*reason).into(),
                        },
                    )
                    .is_empty(),
                Closed::GrantRevoked { account, grant } => match GrantId::new(grant.as_str()) {
                    Ok(grant) => s
                        .revoke_grant(&AccountId(account.clone()), &grant, entry.at)
                        .unwrap_or(false),
                    Err(_) => false,
                },
                Closed::HostRemoved { account, host } => match HostId::new(host.as_str()) {
                    Ok(host) => s.remove_host(&AccountId(account.clone()), &host, entry.at),
                    Err(_) => false,
                },
                Closed::AccountDeleted { account } => {
                    s.delete_account(&AccountId(account.clone()), now).is_some()
                }
            };
            s.journal.insert(row.key.clone(), (row.body.clone(), true));
            changed
        })
    }

    async fn account_row(&self, account: &AccountId) -> Result<Option<AccountRow>> {
        self.with(|s| {
            s.accounts.iter().find(|(_, (id, _))| id == account).map(
                |((issuer, subject), (_, created_at))| AccountRow {
                    issuer: issuer.clone(),
                    subject: subject.clone(),
                    created_at: *created_at,
                },
            )
        })
    }

    async fn push_routes(&self, account: &AccountId) -> Result<Vec<PushRoute>> {
        self.with(|s| {
            let mut routes: Vec<PushRoute> = s
                .push_tokens
                .iter()
                .filter(|(_, row)| row.account == account.0)
                .filter_map(|(device, row)| {
                    Some(PushRoute {
                        device: DeviceId::new(device.clone()).ok()?,
                        platform: row.platform.clone(),
                        updated_at: row.updated_at,
                    })
                })
                .collect();
            routes.sort_by(|a, b| a.device.as_str().cmp(b.device.as_str()));
            routes
        })
    }

    async fn exported_records(
        &self,
        account: &AccountId,
        after: Option<&SyncId>,
        limit: usize,
    ) -> Result<(Vec<SyncRecord>, bool)> {
        self.with(|s| {
            let Some(sync) = s.sync.get(&account.0) else {
                return (Vec::new(), false);
            };
            let mut records: Vec<SyncRecord> = sync
                .records
                .values()
                .filter(|r| !r.deleted && r.body.is_some() && !sync.pruned.contains(&r.id))
                .filter(|r| after.is_none_or(|after| r.id > *after))
                .take(limit + 1)
                .cloned()
                .collect();
            let more = records.len() > limit;
            records.truncate(limit);
            (records, more)
        })
    }

    async fn prune_sync(
        &self,
        changes_before: i64,
        ops_before: i64,
        batch: usize,
    ) -> Result<usize> {
        self.with(|s| {
            let mut most = 0;
            for sync in s.sync.values_mut() {
                let tombstones: Vec<(SyncId, Cursor)> = sync
                    .records
                    .values()
                    .filter(|r| {
                        r.deleted && r.changed_at < changes_before && !sync.pruned.contains(&r.id)
                    })
                    .take(batch)
                    .map(|r| (r.id.clone(), r.cursor))
                    .collect();
                for (id, cursor) in &tombstones {
                    sync.pruned.insert(id.clone());
                    sync.floor = sync.floor.max(*cursor);
                }
                let changes = sync.changes.len();
                let mut left = batch;
                sync.changes.retain(|(_, at)| {
                    let keep = *at >= changes_before || left == 0;
                    if !keep {
                        left -= 1;
                    }
                    keep
                });
                let changes = changes - sync.changes.len();
                let old: Vec<OpId> = sync
                    .ops
                    .iter()
                    .filter(|(_, (_, _, at))| *at < ops_before)
                    .take(batch)
                    .map(|(op, _)| op.clone())
                    .collect();
                for op in &old {
                    sync.ops.remove(op);
                }
                let orphans: Vec<(SyncId, HostId)> = sync
                    .links
                    .iter()
                    .filter(|(project, _)| {
                        !sync.records.contains_key(project) || sync.pruned.contains(project)
                    })
                    .take(batch)
                    .cloned()
                    .collect();
                for link in &orphans {
                    sync.links.remove(link);
                }
                most = most
                    .max(tombstones.len())
                    .max(changes)
                    .max(old.len())
                    .max(orphans.len());
            }
            most
        })
    }
}

impl State {
    fn prepare_flush(&mut self, account: &AccountId, now: i64) -> Vec<NoticeToSend> {
        let prefs = self
            .preferences
            .get(&account.0)
            .cloned()
            .unwrap_or_default();
        for delivery in &mut self.deliveries {
            if notice_of(&self.notices, &delivery.notice)
                .is_none_or(|notice| notice.account != account.0)
            {
                continue;
            }
            if delivery.expires_at <= now && matches!(delivery.state, "queued" | "sending") {
                delivery.state = "expired";
            } else if delivery.state == "sending" && claim_expired(delivery.claimed_at, now) {
                delivery.state = "queued";
                delivery.claimed_at = None;
            }
        }
        fn notice_of<'a>(rows: &'a [NoticeRow], id: &str) -> Option<&'a NoticeRow> {
            rows.iter().find(|row| row.id == id)
        }
        let mut drop_ids = Vec::new();
        for delivery in &self.deliveries {
            if delivery.state != "queued" {
                continue;
            }
            let Some(notice) = notice_of(&self.notices, &delivery.notice) else {
                continue;
            };
            if notice.account != account.0 {
                continue;
            }
            if !notice_allowed(&prefs, &notice.category, &notice.kind) {
                drop_ids.push((delivery.notice.clone(), delivery.device.clone()));
            }
        }
        for (notice, device) in &drop_ids {
            if let Some(row) = self
                .deliveries
                .iter_mut()
                .find(|d| d.notice == *notice && d.device == *device)
            {
                row.state = "dropped";
            }
        }
        let mut by_device: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, delivery) in self.deliveries.iter().enumerate() {
            let Some(notice) = notice_of(&self.notices, &delivery.notice) else {
                continue;
            };
            if notice.account == account.0 && delivery.state == "queued" {
                by_device
                    .entry(delivery.device.clone())
                    .or_default()
                    .push(index);
            }
        }
        let mut dropped = 0usize;
        for indexes in by_device.values_mut() {
            indexes.sort_by(|a, b| {
                self.deliveries[*b]
                    .queued_at
                    .cmp(&self.deliveries[*a].queued_at)
                    .then(self.deliveries[*b].notice.cmp(&self.deliveries[*a].notice))
            });
            for index in indexes.iter().skip(remote_proto::notify::FLUSH_CAP) {
                self.deliveries[*index].state = "dropped";
                dropped += 1;
            }
        }
        if dropped > 0 {
            tracing::warn!(
                account = %account.0,
                count = dropped,
                "notice flush cap dropped queued notices"
            );
        }
        let mut ready = Vec::new();
        for delivery in &self.deliveries {
            if delivery.state != "queued" {
                continue;
            }
            let Some(notice) = notice_of(&self.notices, &delivery.notice) else {
                continue;
            };
            if notice.account != account.0 {
                continue;
            }
            let Some(token) = self.push_tokens.get(&delivery.device) else {
                continue;
            };
            if token.account != account.0 {
                continue;
            }
            let revoked = self
                .devices
                .iter()
                .any(|device| device.id.as_str() == delivery.device && device.revoked.is_some());
            if revoked {
                continue;
            }
            let Ok(device) = DeviceId::new(delivery.device.clone()) else {
                continue;
            };
            ready.push(NoticeToSend {
                notice_id: notice.id.clone(),
                device,
                platform: token.platform.clone(),
                token: token.token.clone(),
                title: notice.title.clone(),
                body: notice.body.clone(),
                category: notice.category.clone(),
                event_key: notice.event_key.clone(),
            });
        }
        ready.sort_by(|a, b| a.notice_id.cmp(&b.notice_id));
        ready
    }
}
