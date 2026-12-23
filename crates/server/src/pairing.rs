//! Hosts, the offers they show, and the grants their people give: see [`remote_proto::pairing`].
//!
//! Every check here is the caller's account first. Another account's host, offer or grant is
//! `not_found`, exactly as one that does not exist. Within the account, a host's offers and
//! answers come from the device the host is signed in as now, and nobody else; a grant is seen
//! by its host and by the device it is for.

use std::collections::BTreeSet;

use remote_proto::pairing::{
    normalize_code, AccessRequest, GrantDecision, GrantPage, GrantState, GrantSummary, HostPage,
    HostRegistration, HostSummary, Offer, OfferKey, PairingRequest, OFFER_TTL_MS,
};
use remote_proto::{ErrorCode, GrantId, HostId, RemoteError, Scope, WORKFLOW_SCOPES_MINOR};

use crate::records::{
    Decision, GrantFilter, GrantRecord, GrantStatus, GrantView, Host, HostOffer, Records,
    Redemption, Signal,
};
use crate::service::unreadable;
use crate::tokens::{self, Kind};
use crate::{Caller, ControlService};

/// The most grants one list returns, newest first.
pub const MAX_LISTED_GRANTS: usize = 100;

impl<R: Records> ControlService<R> {
    /// `POST /v1/hosts`: a host signs in and registers, or registers again under the id this
    /// server gave it before.
    pub async fn register_host(
        &self,
        caller: &Caller,
        registration: &HostRegistration,
        now: i64,
    ) -> Result<HostSummary, RemoteError> {
        registration.validate()?;
        if !caller.kind.is_computer() {
            return Err(RemoteError::new(
                ErrorCode::Forbidden,
                "Only a computer can register as a host.",
            ));
        }
        let name = registration.name.trim();
        let host = match &registration.host {
            Some(id) => self
                .records
                .rebind_host(&caller.account, id, &caller.device, name)
                .await
                .map_err(unreadable)?
                .ok_or_else(RemoteError::not_found)?,
            None => {
                let host = Host {
                    id: HostId::new(uuid::Uuid::new_v4().to_string()).map_err(unreadable)?,
                    account: caller.account.clone(),
                    device: caller.device.clone(),
                    name: name.to_owned(),
                    created_at: now,
                    last_seen_at: None,
                    protocol_minor: None,
                };
                self.records
                    .add_host(host.clone())
                    .await
                    .map_err(unreadable)?;
                host
            }
        };
        Ok(host_summary(host, caller, None))
    }

    /// `GET /v1/hosts`: the account's hosts, newest first.
    pub async fn hosts(&self, caller: &Caller) -> Result<HostPage, RemoteError> {
        let mut hosts = self
            .records
            .hosts(&caller.account)
            .await
            .map_err(unreadable)?;
        let signed_out: Vec<_> = self
            .devices(caller)
            .await?
            .devices
            .into_iter()
            .filter(|d| d.revoked_at.is_some())
            .map(|d| d.id)
            .collect();
        hosts.retain(|h| !signed_out.contains(&h.device));
        hosts.sort_by_key(|h| std::cmp::Reverse(h.created_at));
        let mut listed = Vec::with_capacity(hosts.len());
        for host in hosts {
            let online = self.is_linked(&host.id).await?;
            listed.push(host_summary(host, caller, Some(online)));
        }
        Ok(HostPage { hosts: listed })
    }

    /// `POST /v1/hosts/{host}/offers`: a new offer, in place of any the host still had open.
    pub async fn offer(
        &self,
        caller: &Caller,
        host: &HostId,
        stated: Option<u16>,
        now: i64,
    ) -> Result<Offer, RemoteError> {
        let host = self.own_host(caller, host).await?;
        self.records
            .note_host_protocol(&caller.account, &host.id, stated)
            .await
            .map_err(unreadable)?;
        let secret = tokens::mint(Kind::Offer);
        let code = tokens::short_code();
        self.records
            .put_offer(
                HostOffer {
                    host: host.id,
                    account: caller.account.clone(),
                    secret: secret.hash,
                    code: code.hash,
                    expires_at: now + OFFER_TTL_MS,
                },
                now,
            )
            .await
            .map_err(unreadable)?;
        Ok(Offer {
            secret: secret.secret,
            code: code.secret,
            expires_in_ms: OFFER_TTL_MS as u64,
        })
    }

    /// `POST /v1/pairings`: the caller redeems an offer of its own account and asks its host
    /// for a grant. This asks; nothing is given until the host's person approves.
    pub async fn pair(
        &self,
        caller: &Caller,
        request: &PairingRequest,
        now: i64,
    ) -> Result<GrantSummary, RemoteError> {
        request.validate()?;
        let wrong = || {
            RemoteError::new(
                ErrorCode::NotFound,
                "That pairing code is wrong or has expired. Ask the host for a new one.",
            )
        };
        let key = match &request.offer {
            OfferKey::Secret(secret) => {
                tokens::presented(Kind::Offer, secret.expose()).ok_or_else(wrong)?
            }
            OfferKey::Code(code) => {
                tokens::code_hash(&normalize_code(code.expose()).ok_or_else(wrong)?)
            }
        };
        let offer = match self
            .records
            .redeem_offer(&caller.account, &key, now)
            .await
            .map_err(unreadable)?
        {
            Redemption::Taken(offer) => offer,
            Redemption::Missed => return Err(wrong()),
        };
        let host = self
            .records
            .host(&caller.account, &offer.host)
            .await
            .map_err(unreadable)?
            .ok_or_else(wrong)?;
        if host.device == caller.device {
            return Err(RemoteError::new(
                ErrorCode::InvalidRequest,
                "A host cannot pair with itself. Use the code on another device.",
            ));
        }
        // One that waits already, as a computer that asked by itself has, is the one answered: a
        // second beside it would still wait once the first is answered, or taken back.
        if let Some(waiting) = self
            .grants_on(caller, &host.id, now)
            .await?
            .into_iter()
            .find(|g| g.state == GrantState::Pending && request.scopes.is_subset(&g.requested))
        {
            return Ok(waiting);
        }
        self.ask(caller, host.id, &request.scopes, now).await
    }

    /// The caller's own grants on `host`, newest first.
    async fn grants_on(
        &self,
        caller: &Caller,
        host: &HostId,
        now: i64,
    ) -> Result<Vec<GrantSummary>, RemoteError> {
        Ok(self
            .records
            .grants(
                &caller.account,
                GrantFilter::ForDevice(caller.device.clone()),
            )
            .await
            .map_err(unreadable)?
            .into_iter()
            .filter(|v| v.grant.host == *host)
            .map(|v| grant_summary(v, now))
            .collect())
    }

    /// `POST /v1/hosts/{host}/access`: the caller asks a host of its own account for access,
    /// with no code. This asks, as [`Self::pair`] does; the host answers.
    ///
    /// What the device already has there is the answer when it has something: a grant in force,
    /// or a request that still waits. One the host refused, or access it took back, is not asked
    /// about again this way, or a host that lets its account's devices in would undo its
    /// person's no by itself. Its person shows a code to let that device in again.
    pub async fn ask_access(
        &self,
        caller: &Caller,
        host: &HostId,
        request: &AccessRequest,
        now: i64,
    ) -> Result<GrantSummary, RemoteError> {
        request.validate()?;
        let host = self
            .records
            .host(&caller.account, host)
            .await
            .map_err(unreadable)?
            .ok_or_else(RemoteError::not_found)?;
        if host.device == caller.device {
            return Err(RemoteError::new(
                ErrorCode::InvalidRequest,
                "A computer does not ask itself for access.",
            ));
        }
        let had = self.grants_on(caller, &host.id, now).await?;
        if let Some(grant) = had.iter().find(|g| g.state == GrantState::Approved) {
            return Ok(grant.clone());
        }
        // What was asked last stands: an older request still waiting does not undo a later no.
        match had.first() {
            Some(last) if last.state == GrantState::Pending => return Ok(last.clone()),
            Some(last) if matches!(last.state, GrantState::Denied | GrantState::Revoked) => {
                return Err(RemoteError::new(
                    ErrorCode::Forbidden,
                    "This device's access to that computer was refused or taken back. To let it \
                     in again, pair it with a code from that computer.",
                ));
            }
            _ => {}
        }
        self.ask(caller, host.id, &request.scopes, now).await
    }

    /// Keep a request for a grant on `host`, and tell the host of it.
    async fn ask(
        &self,
        caller: &Caller,
        host: HostId,
        scopes: &BTreeSet<Scope>,
        now: i64,
    ) -> Result<GrantSummary, RemoteError> {
        let grant = GrantRecord {
            id: GrantId::new(uuid::Uuid::new_v4().to_string()).map_err(unreadable)?,
            account: caller.account.clone(),
            host,
            device: caller.device.clone(),
            requested: scopes.clone(),
            scopes: Default::default(),
            projects: None,
            status: GrantStatus::Pending,
            created_at: now,
            expires_at: now + OFFER_TTL_MS,
            decided_at: None,
        };
        self.records
            .add_grant(grant.clone())
            .await
            .map_err(unreadable)?;
        // At once if its link is here, and through the signal wherever it is. The instance
        // holding it also finds the request at its next round, should the signal not go.
        self.relay.tell_pairing(&grant.host, &grant.id);
        if let Err(error) = self
            .records
            .signal(Signal::Pairing(grant.host.clone(), grant.id.clone()))
            .await
        {
            tracing::error!("relay: records: {error}");
        }
        self.visible_grant(caller, &grant.id, now).await
    }

    /// `GET /v1/hosts/{host}/grants`: for the host, the grants waiting for its person and the
    /// ones in force. Anything else is no longer the host's concern.
    pub async fn host_grants(
        &self,
        caller: &Caller,
        host: &HostId,
        now: i64,
    ) -> Result<GrantPage, RemoteError> {
        let host = self.own_host(caller, host).await?;
        let views = self
            .records
            .grants(&caller.account, GrantFilter::OfHost(host.id))
            .await
            .map_err(unreadable)?;
        Ok(GrantPage {
            grants: views
                .into_iter()
                .map(|v| grant_summary(v, now))
                .filter(|g| matches!(g.state, GrantState::Pending | GrantState::Approved))
                .take(MAX_LISTED_GRANTS)
                .collect(),
        })
    }

    /// `GET /v1/grants`: the caller's own grants and requests, newest first.
    pub async fn device_grants(&self, caller: &Caller, now: i64) -> Result<GrantPage, RemoteError> {
        let views = self
            .records
            .grants(
                &caller.account,
                GrantFilter::ForDevice(caller.device.clone()),
            )
            .await
            .map_err(unreadable)?;
        Ok(GrantPage {
            grants: views
                .into_iter()
                .take(MAX_LISTED_GRANTS)
                .map(|v| grant_summary(v, now))
                .collect(),
        })
    }

    /// `GET /v1/grants/{grant}`: for the device it is for, and for its host.
    pub async fn grant(
        &self,
        caller: &Caller,
        id: &GrantId,
        now: i64,
    ) -> Result<GrantSummary, RemoteError> {
        self.visible_grant(caller, id, now).await
    }

    /// `POST /v1/grants/{grant}/approve` with a decision, or `…/deny` without one. Only the host
    /// answers, and only while the grant waits.
    pub async fn decide(
        &self,
        caller: &Caller,
        id: &GrantId,
        decision: Option<&GrantDecision>,
        now: i64,
    ) -> Result<GrantSummary, RemoteError> {
        let view = self.grant_view(caller, id).await?;
        let host = self.own_host(caller, &view.grant.host).await?;
        let not_waiting = || {
            RemoteError::new(
                ErrorCode::InvalidRequest,
                "This request is no longer waiting for an answer.",
            )
        };
        if grant_summary(view.clone(), now).state != GrantState::Pending {
            return Err(not_waiting());
        }
        let decision = match decision {
            Some(decision) => {
                decision.validate(&view.grant.requested)?;
                let mut scopes = decision.scopes.clone();
                if !speaks_workflows(host.protocol_minor) {
                    scopes.retain(|scope| !workflow_scope(*scope));
                }
                if scopes.is_empty() {
                    return Err(RemoteError::new(
                        ErrorCode::InvalidRequest,
                        "An approval gives at least one scope.",
                    ));
                }
                Decision::Approve {
                    scopes,
                    projects: decision.projects.clone(),
                }
            }
            None => Decision::Deny,
        };
        self.records
            .decide(&caller.account, id, decision, now)
            .await
            .map_err(unreadable)?
            .ok_or_else(not_waiting)?;
        // An approval revokes the device's earlier grant on this host.
        self.revoked(&caller.account).await;
        self.visible_grant(caller, id, now).await
    }

    /// `POST /v1/grants/{grant}/revoke`: by its host or by the device it is for.
    pub async fn revoke_grant(
        &self,
        caller: &Caller,
        id: &GrantId,
        now: i64,
    ) -> Result<(), RemoteError> {
        self.grant_view(caller, id).await?;
        self.records
            .revoke_grant(&caller.account, id, now)
            .await
            .map_err(unreadable)?;
        self.revoked(&caller.account).await;
        Ok(())
    }

    /// `POST /v1/hosts/{host}/remove`: the host stops being one. Its offers go and its grants are
    /// revoked. Only the host itself does this; another device signs it out instead.
    pub async fn remove_host(
        &self,
        caller: &Caller,
        host: &HostId,
        now: i64,
    ) -> Result<(), RemoteError> {
        let host = self.own_host(caller, host).await?;
        self.records
            .remove_host(&caller.account, &host.id, now)
            .await
            .map_err(unreadable)?;
        self.revoked(&caller.account).await;
        Ok(())
    }

    /// The account's host, if the caller is the device it is signed in as now.
    async fn own_host(&self, caller: &Caller, id: &HostId) -> Result<Host, RemoteError> {
        self.records
            .host(&caller.account, id)
            .await
            .map_err(unreadable)?
            .filter(|h| h.device == caller.device)
            .ok_or_else(RemoteError::not_found)
    }

    /// A grant the caller may see: its own, or one on a host it is.
    async fn grant_view(&self, caller: &Caller, id: &GrantId) -> Result<GrantView, RemoteError> {
        let view = self
            .records
            .grants(&caller.account, GrantFilter::One(id.clone()))
            .await
            .map_err(unreadable)?
            .into_iter()
            .next()
            .ok_or_else(RemoteError::not_found)?;
        if view.grant.device == caller.device {
            return Ok(view);
        }
        let host = self
            .records
            .host(&caller.account, &view.grant.host)
            .await
            .map_err(unreadable)?;
        match host {
            Some(host) if host.device == caller.device => Ok(view),
            _ => Err(RemoteError::not_found()),
        }
    }

    async fn visible_grant(
        &self,
        caller: &Caller,
        id: &GrantId,
        now: i64,
    ) -> Result<GrantSummary, RemoteError> {
        Ok(grant_summary(self.grant_view(caller, id).await?, now))
    }
}

/// The minor a host stated, when it is this protocol's major. Anything else is
/// a host that has not stated a minor this server can trust.
pub(crate) fn stated_minor(protocol: Option<remote_proto::ProtocolVersion>) -> Option<u16> {
    protocol
        .filter(|version| version.major == remote_proto::PROTOCOL_MAJOR)
        .map(|version| version.minor)
}

fn speaks_workflows(minor: Option<u16>) -> bool {
    minor.is_some_and(|minor| minor >= WORKFLOW_SCOPES_MINOR)
}

fn workflow_scope(scope: remote_proto::Scope) -> bool {
    matches!(
        scope,
        remote_proto::Scope::WorkflowRead | remote_proto::Scope::WorkflowDecide
    )
}

pub(crate) fn host_summary(host: Host, caller: &Caller, online: Option<bool>) -> HostSummary {
    HostSummary {
        current: host.device == caller.device,
        device: Some(host.device),
        online,
        id: host.id,
        name: host.name,
        created_at: host.created_at,
        last_seen_at: host.last_seen_at,
    }
}

/// A grant as the wire shows it. "Expired" and "revoked by signing its device out" are worked
/// out here, at `now`, rather than kept.
pub(crate) fn grant_summary(view: GrantView, now: i64) -> GrantSummary {
    let grant = view.grant;
    let state = match grant.status {
        GrantStatus::Pending | GrantStatus::Approved if view.device_revoked => GrantState::Revoked,
        GrantStatus::Pending if grant.expires_at <= now => GrantState::Expired,
        GrantStatus::Pending => GrantState::Pending,
        GrantStatus::Approved => GrantState::Approved,
        GrantStatus::Denied => GrantState::Denied,
        GrantStatus::Revoked => GrantState::Revoked,
    };
    let mut requested = grant.requested;
    let mut scopes = grant.scopes;
    if !speaks_workflows(view.host_protocol_minor) {
        requested.retain(|scope| !workflow_scope(*scope));
        scopes.retain(|scope| !workflow_scope(*scope));
    }
    GrantSummary {
        id: grant.id,
        host: grant.host,
        host_name: view.host_name,
        device: grant.device,
        device_name: view.device_name,
        device_kind: view.device_kind,
        state,
        requested,
        scopes,
        projects: grant.projects,
        created_at: grant.created_at,
        decided_at: grant.decided_at,
        expires_in_ms: (state == GrantState::Pending)
            .then(|| u64::try_from(grant.expires_at - now).unwrap_or_default()),
    }
}
