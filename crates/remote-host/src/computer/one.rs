//! One sign-in per computer (docs/design/51-one-sign-in.md §9). It is kept as a host while the
//! account's other devices may use this computer ([`crate::account`]), and as a computer that only
//! reaches while they may not; [`share`] and [`unshare`] move it, with its session, between the two.
//!
//! **Versions before kept two**, one of each, which could even be in different accounts. [`settle`]
//! makes one of them: in one account, the host's stays and the other is signed out. In two, nothing
//! changes until the person says which to keep ([`keep`]). A server that cannot take one sign-in
//! for both leaves both as they were.
//!
//! **A session is never in two places.** Its refresh credential works once, so a move copies it
//! under its new name while the session is held, changes the record in one step, and only then
//! forgets the old name: whichever side of the change a crash falls on, the record names a
//! credential that is there and not spent.

use std::sync::Arc;

use remote_client::{Client, SignIn};
use remote_proto::account::{DeviceKind, ServerDescription};
use remote_proto::delete::AccountDeleted;
use remote_proto::export::AccountExport;
use remote_proto::pairing::HostRegistration;
use remote_proto::{DeviceId, ErrorCode, HostId, ACCESS_MINOR};
use yardsort_core::store::{RemoteComputerRow, RemoteHostRow, RemoteOpened};

use super::{lock, stop, store_failed, ComputerHome, Known};
use crate::account::{self, failed, now_ms, refused_here, Failure, Result};

/// Why this computer still has two sign-ins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Two {
    /// Its server has to be updated before one can do for both.
    OldServer,
    /// They are in different accounts, or at different servers: the person says which stays.
    Accounts,
}

/// Which of two sign-ins stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// The one others reach this computer by.
    Host,
    /// The one this computer reaches others by.
    Computer,
}

/// A device on this computer's account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountDevice {
    pub id: String,
    /// What it is called: a computer others may use, by the name it is a host as.
    pub name: String,
    /// It can run agents; a phone cannot.
    pub computer: bool,
    /// It is this one.
    pub current: bool,
    pub last_seen_at: Option<i64>,
    /// The host it is, when the account's devices may use it.
    pub host: Option<String>,
    /// Whether it is connected now; `None` for one that is no host, or when the server does not
    /// say.
    pub online: Option<bool>,
}

/// Why there are two sign-ins here, when there are.
pub fn two(home: &impl ComputerHome) -> Option<Two> {
    *home
        .computer()
        .two
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn set_two(home: &impl ComputerHome, to: Option<Two>) {
    let mut two = home
        .computer()
        .two
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if *two != to {
        *two = to;
        drop(two);
        home.changed();
    }
}

/// Bring what an earlier version left to one sign-in, and to letting the account's devices in.
/// Does nothing once that is done, and is tried again at the next listing until it is.
pub(super) async fn settle(home: &Arc<impl ComputerHome>) -> Result<()> {
    let _moving = home.computer().moving.lock().await;
    let host = home.store().remote_host().map_err(store_failed)?;
    let computer = home.store().remote_computer().map_err(store_failed)?;
    if let (Some(host), Some(computer)) = (&host, &computer) {
        let two = standing(home.as_ref(), host, computer).await?;
        set_two(home.as_ref(), two);
        if two.is_some() {
            return Ok(());
        }
        drop_reaching(home.as_ref(), host, computer).await?;
    }
    set_two(home.as_ref(), None);
    open(home.as_ref()).await
}

/// Why both have to stay for now; `None` when the host's can do for both.
async fn standing(
    home: &impl ComputerHome,
    host: &RemoteHostRow,
    computer: &RemoteComputerRow,
) -> Result<Option<Two>> {
    if host.server_id == computer.server_id {
        let (client, access) = account::client(home, host).await?;
        if !takes_one(&client.describe().await.map_err(failed)?) {
            return Ok(Some(Two::OldServer));
        }
        let devices = client.devices(&access).await.map_err(refused_here)?.devices;
        if devices.iter().any(|d| d.id.as_str() == computer.device_id) {
            return Ok(None);
        }
    }
    // One that is signed out is no use to anyone, whichever account it was in.
    let mut slot = home.computer().session.lock().await;
    let alive = match super::ensure(home, &mut slot, computer).await {
        Ok(session) => super::access(home, session).await.map(|_| ()),
        Err(error) => Err(error),
    };
    match alive {
        Ok(()) => Ok(Some(Two::Accounts)),
        Err(error) if error.is_signed_out() => Ok(None),
        Err(error) => Err(error),
    }
}

fn takes_one(server: &ServerDescription) -> bool {
    server.protocol.minor >= ACCESS_MINOR
}

fn too_old() -> Failure {
    Failure::new(
        "remote_server_old",
        "The server has to be updated first: it cannot take one sign-in for both reaching other \
         computers and being reached. Its operator updates it.",
    )
}

/// Sign the reaching device out: the host's sign-in reaches from now on.
async fn drop_reaching(
    home: &impl ComputerHome,
    host: &RemoteHostRow,
    computer: &RemoteComputerRow,
) -> Result<()> {
    let mut slot = home.computer().session.lock().await;
    if host.server_id == computer.server_id {
        let (client, access) = account::client(home, host).await?;
        let device = DeviceId::new(computer.device_id.clone()).map_err(store_failed)?;
        if let Err(error) = client.revoke_device(&access, &device).await {
            // Refused, there is nothing there to sign out. Not reached, it is tried again.
            if error.code().is_none() {
                return Err(failed(error));
            }
        }
    }
    home.store()
        .forget_remote_computer()
        .map_err(store_failed)?;
    *slot = None;
    let _ = super::forget_refresh(home, &computer.device_id);
    drop(slot);
    // Its links are that device's. The listing that follows opens this one's own.
    *lock(home.computer()) = Known::default();
    home.changed();
    Ok(())
}

/// Move a computer that was signed in from before to letting its account's devices in, once, and
/// have its person told. Never one whose settings could not be read, or where it was chosen.
async fn open(home: &impl ComputerHome) -> Result<()> {
    let store = home.store();
    if store.remote_opened().map_err(store_failed)? != RemoteOpened::SignedInBefore {
        return Ok(());
    }
    if home.settings().problem().is_some() {
        return Ok(());
    }
    if home.settings().get().remote.ask_first.is_some() {
        return store
            .set_remote_opened(RemoteOpened::Settled)
            .map_err(store_failed);
    }
    let (client, _) = account::client(home, &account::enabled(home)?).await?;
    if !takes_one(&client.describe().await.map_err(failed)?) {
        return Ok(());
    }
    // To be told before it is so: the other way round, a crash between leaves it untold.
    store
        .set_remote_opened(RemoteOpened::ToTell)
        .map_err(store_failed)?;
    if let Err(error) = home.settings().update(|s| s.remote.ask_first = Some(false)) {
        let _ = store.set_remote_opened(RemoteOpened::SignedInBefore);
        return Err(Failure::new(
            "remote_settings",
            format!("Could not be saved: {error}"),
        ));
    }
    home.changed();
    account::set_ask_first(home, false).await
}

/// Let the account's other devices use this computer, which until now only reached them: it
/// becomes a host with the sign-in it has. The link to the relay is the caller's to start
/// ([`account::connect`]).
pub async fn share<H: ComputerHome>(home: &Arc<H>) -> Result<RemoteHostRow> {
    let _moving = home.computer().moving.lock().await;
    let store = home.store();
    if store.remote_host().map_err(store_failed)?.is_some() {
        return account::enabled(home.as_ref());
    }
    let mut slot = home.computer().session.lock().await;
    let row = store
        .remote_computer()
        .map_err(store_failed)?
        .ok_or_else(|| Failure::new("remote_not_signed_in", "This computer is not signed in."))?;
    let session = super::ensure(home.as_ref(), &mut slot, &row).await?;
    let access = super::access(home.as_ref(), session).await?;
    let client = session.client.clone();
    if !takes_one(&client.describe().await.map_err(failed)?) {
        return Err(too_old());
    }
    let registered = client
        .register_host(
            &access,
            &HostRegistration {
                host: None,
                name: row.name.clone(),
            },
        )
        .await
        .map_err(refused_here)?;
    let host = RemoteHostRow {
        server_url: row.server_url.clone(),
        server_id: row.server_id.clone(),
        host_id: registered.id.to_string(),
        device_id: row.device_id.clone(),
        name: registered.name,
        enabled_at: now_ms(),
        email: row.email.clone(),
    };
    account::keep_refresh(home.as_ref(), &row.device_id, session.refresh_credential())
        .map_err(|e| Failure::new("remote_credentials", e))?;
    // As for a new sign-in: the account's devices get in, unless asking was chosen here.
    let _ = home.settings().update(|s| {
        s.remote.server_url = Some(host.server_url.clone());
        s.remote.name = Some(host.name.clone());
        s.remote.left_host = None;
        s.remote.ask_first = s.remote.ask_first.or(Some(false));
    });
    store
        .remote_computer_becomes_host(&host)
        .map_err(store_failed)?;
    *home.remote().session.lock().await = slot.take();
    let _ = super::forget_refresh(home.as_ref(), &row.device_id);
    drop(slot);
    home.changed();
    Ok(host)
}

/// Let no other device use this computer, which goes on reaching them: it stops being a host, and
/// stays signed in. The server has to be told, so nothing changes when it cannot be.
pub async fn unshare<H: ComputerHome>(home: &Arc<H>) -> Result<()> {
    let _moving = home.computer().moving.lock().await;
    let store = home.store();
    let Some(row) = store.remote_host().map_err(store_failed)? else {
        return Ok(());
    };
    if store.remote_computer().map_err(store_failed)?.is_some() {
        return Err(Failure::new(
            "remote_two",
            "This computer still has two sign-ins. That is settled first.",
        ));
    }
    // Every device is let go of first: nothing comes through while it stops being a host.
    account::disconnect(home.as_ref()).await;
    let moved = async {
        let mut reaching = home.computer().session.lock().await;
        let mut slot = home.remote().session.lock().await;
        let session = account::ensure(home.as_ref(), &mut slot, &row).await?;
        let access = account::access(home.as_ref(), session).await?;
        let host = HostId::new(row.host_id.clone()).map_err(store_failed)?;
        let client = session.client.clone();
        if !takes_one(&client.describe().await.map_err(failed)?) {
            return Err(too_old());
        }
        super::keep_refresh(home.as_ref(), &row.device_id, session.refresh_credential())
            .map_err(|e| Failure::new("remote_credentials", e))?;
        match client.remove_host(&access, &host).await {
            Err(error) if error.code() != Some(ErrorCode::NotFound) => {
                let _ = super::forget_refresh(home.as_ref(), &row.device_id);
                return Err(refused_here(error));
            }
            _ => {}
        }
        store
            .remote_host_becomes_computer(&RemoteComputerRow {
                server_url: row.server_url.clone(),
                server_id: row.server_id.clone(),
                device_id: row.device_id.clone(),
                name: row.name.clone(),
                signed_in_at: now_ms(),
                email: row.email.clone(),
            })
            .map_err(store_failed)?;
        *reaching = slot.take();
        account::forget_refresh(home.as_ref(), &row.device_id)
            .map_err(|e| Failure::new("remote_credentials", e))
    }
    .await;
    if store.remote_host().map_err(store_failed)?.is_some() {
        account::connect(home);
    }
    home.changed();
    moved
}

/// The person said which of two sign-ins stays. The other is signed out, and this computer is
/// reached and reaches by the one that stays. Needs a Tokio runtime.
pub async fn keep<H: ComputerHome>(home: &Arc<H>, keep: Keep) -> Result<()> {
    let done = match keep {
        Keep::Host => super::sign_out(home.as_ref()).await,
        Keep::Computer => {
            // Off here whether or not its server could be told, which the error then says.
            let told = account::disable(home.as_ref()).await;
            let shared = share(home).await.map(|_| account::connect(home));
            told.and(shared)
        }
    };
    set_two(home.as_ref(), None);
    super::start(home);
    done
}

/// Sign this computer out: at the server, and here even when the server cannot be told, which the
/// error then says. What an earlier version signed in beside it goes too.
pub async fn sign_out(home: &impl ComputerHome) -> Result<()> {
    let _moving = home.computer().moving.lock().await;
    let reaching = super::sign_out(home).await;
    let host = account::disable(home).await;
    stop(home);
    set_two(home, None);
    home.changed();
    host.and(match reaching {
        // Signed out already, there was nothing to tell.
        Err(error) if error.is_signed_out() => Ok(()),
        other => other,
    })
}

/// Everything the server keeps of this computer's account, whichever way it is signed in.
pub async fn export(home: &impl ComputerHome) -> Result<AccountExport> {
    let (client, access) = super::signed_in(home).await?;
    crate::export::read(&client, &access).await
}

/// Start the sign-in again that confirms deleting this computer's account ([`crate::delete`]).
pub async fn begin_delete(home: &impl ComputerHome) -> Result<(Client, SignIn)> {
    let store = home.store();
    let server_url = match store.remote_computer().map_err(store_failed)? {
        Some(row) => row.server_url,
        None => account::enabled(home)?.server_url,
    };
    crate::delete::begin_at(&server_url).await
}

/// The browser came back with `code`: delete the account, then forget it here.
pub async fn finish_delete(
    home: &impl ComputerHome,
    sign_in: SignIn,
    code: String,
) -> Result<AccountDeleted> {
    let _moving = home.computer().moving.lock().await;
    let store = home.store();
    let deleted = match store.remote_computer().map_err(store_failed)? {
        Some(row) => {
            let (client, access) = super::signed_in(home).await?;
            let deleted = crate::delete::confirmed(&client, &access, sign_in, code).await?;
            super::forget(home, &row).await?;
            deleted
        }
        None => crate::delete::finish(home, sign_in, code).await?,
    };
    stop(home);
    set_two(home, None);
    home.changed();
    Ok(deleted)
}

/// Every device signed in to this computer's account: this one, then the computers, then phones.
pub async fn devices(home: &impl ComputerHome) -> Result<Vec<AccountDevice>> {
    let (client, access) = super::signed_in(home).await?;
    let devices = client.devices(&access).await.map_err(refused_here)?.devices;
    let hosts = client.hosts(&access).await.map_err(refused_here)?.hosts;
    let mut listed: Vec<AccountDevice> = devices
        .into_iter()
        .filter(|d| d.revoked_at.is_none())
        .map(|device| {
            let host = hosts.iter().find(|h| h.device.as_ref() == Some(&device.id));
            AccountDevice {
                id: device.id.to_string(),
                name: host.map_or(device.name, |h| h.name.clone()),
                computer: matches!(device.kind, DeviceKind::Host | DeviceKind::Computer),
                current: device.current,
                last_seen_at: device.last_seen_at,
                host: host.map(|h| h.id.to_string()),
                online: host.and_then(|h| h.online),
            }
        })
        .collect();
    listed.sort_by(|a, b| {
        (!a.current, !a.computer, &a.name, &a.id).cmp(&(!b.current, !b.computer, &b.name, &b.id))
    });
    Ok(listed)
}

/// Sign another device out of the account: it reaches nothing, and is reached by nothing, until
/// it signs in again. What runs on it goes on.
pub async fn remove<H: ComputerHome>(home: &Arc<H>, device: &str) -> Result<()> {
    let id = DeviceId::new(device.to_owned())
        .map_err(|_| Failure::new("remote_refused", "No such device."))?;
    if super::device(home.as_ref()).as_ref() == Some(&id) {
        return Err(Failure::new(
            "remote_refused",
            "That is this computer. Sign out instead.",
        ));
    }
    let (client, access) = super::signed_in(home.as_ref()).await?;
    match client.revoke_device(&access, &id).await {
        // Gone already, which is what was asked for.
        Err(error) if error.code() != Some(ErrorCode::NotFound) => return Err(refused_here(error)),
        _ => {}
    }
    // The server tells hosts, this one too; its channel here closes now all the same.
    if account::enabled(home.as_ref()).is_ok() {
        account::requests(home.as_ref()).await?;
        account::recheck(home.as_ref());
    }
    super::refresh(home).await
}
