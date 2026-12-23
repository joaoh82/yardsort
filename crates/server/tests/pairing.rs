//! Pairing over HTTP, on each store: a host registers and offers, a phone of the same account
//! redeems the offer and asks, the host's person answers. And everything another account, or the
//! wrong device of the same one, must not be able to do along the way.

mod common;

use common::served::*;
use remote_proto::account::{Credentials, DeviceKind, TokenRequest};
use remote_proto::pairing::{
    GrantPage, GrantState, GrantSummary, HostPage, HostSummary, Offer, MAX_OFFER_MISSES,
    OFFER_TTL_MS,
};
use remote_proto::{ErrorCode, GrantId, ProjectGrant, ProjectId, Scope};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use yardsort_server::http;
use yardsort_server::records::{GrantRecord, GrantStatus, MemoryRecords, Records};

macro_rules! for_each_store {
    ($($name:ident),* $(,)?) => {
        mod memory {
            $(
                #[tokio::test]
                async fn $name() {
                    super::$name(super::MemoryRecords::default()).await;
                }
            )*
        }
        mod postgres {
            $(
                #[tokio::test]
                async fn $name() {
                    if let Some(db) = super::common::pg::database().await {
                        let records = yardsort_server::postgres::PgRecords::connect_with(
                            db.config.clone(),
                        )
                        .await
                        .unwrap();
                        super::$name(records).await;
                        db.drop().await;
                    }
                }
            )*
        }
    };
}

for_each_store!(
    a_phone_pairs_with_a_host_and_the_hosts_person_decides,
    another_account_reaches_none_of_it,
    a_host_signed_out_for_a_reused_sign_in_comes_back_as_itself,
    workflow_scopes_follow_the_host_protocol,
    a_device_asks_a_computer_of_its_account_for_access_with_no_code,
    a_refusal_is_not_undone_by_asking_again,
    a_code_answers_the_request_that_waits_already,
    a_request_nobody_answered_can_be_made_again,
    one_sign_in_is_a_host_and_reaches_others,
);

async fn ok<T: DeserializeOwned>(response: reqwest::Response) -> T {
    let status = response.status();
    assert!(
        status.is_success(),
        "{status}: {}",
        response.text().await.unwrap()
    );
    response.json().await.unwrap()
}

async fn refused(response: reqwest::Response, status: StatusCode, code: ErrorCode) {
    assert_eq!(response.status(), status);
    assert_eq!(error(response).await.code, code);
}

async fn register(s: &Served, host: &Credentials, body: Value) -> reqwest::Response {
    s.post_as(&host.access, "v1/hosts", Some(&body)).await
}

async fn offer(s: &Served, host: &Credentials, id: &HostSummary) -> Offer {
    offer_as(s, host, id, None).await
}

async fn offer_as(s: &Served, host: &Credentials, id: &HostSummary, body: Option<&Value>) -> Offer {
    ok(
        s.post_as(&host.access, &format!("v1/hosts/{}/offers", id.id), body)
            .await,
    )
    .await
}

async fn pair(
    s: &Served,
    device: &Credentials,
    offer: Value,
    scopes: &[&str],
) -> reqwest::Response {
    s.post_as(
        &device.access,
        "v1/pairings",
        Some(&json!({ "offer": offer, "scopes": scopes })),
    )
    .await
}

fn code(offer: &Offer) -> Value {
    // As a person might type it: lower case, no dash.
    let typed = offer.code.expose().replace('-', "").to_lowercase();
    json!({ "kind": "code", "value": typed })
}

fn secret(offer: &Offer) -> Value {
    json!({ "kind": "secret", "value": offer.secret.expose() })
}

async fn host_grants(s: &Served, host: &Credentials, id: &HostSummary) -> Vec<GrantSummary> {
    let page: GrantPage = ok(s
        .get_as(&host.access, &format!("v1/hosts/{}/grants", id.id))
        .await)
    .await;
    page.grants
}

async fn a_phone_pairs_with_a_host_and_the_hosts_person_decides(
    records: impl Records + Clone + 'static,
) {
    let s = Served::start(records).await;
    let host = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;

    let registered: HostSummary =
        ok(register(&s, &host, json!({ "name": "Workstation" })).await).await;
    assert!(registered.current);
    // A phone is not a host.
    refused(
        register(&s, &phone, json!({ "name": "Not a host" })).await,
        StatusCode::FORBIDDEN,
        ErrorCode::Forbidden,
    )
    .await;
    let seen: HostPage = ok(s.get_as(&phone.access, "v1/hosts").await).await;
    assert_eq!(seen.hosts.len(), 1);
    assert_eq!(seen.hosts[0].id, registered.id);
    assert!(!seen.hosts[0].current);
    // Only the host makes offers for itself.
    refused(
        s.post_as(
            &phone.access,
            &format!("v1/hosts/{}/offers", registered.id),
            None,
        )
        .await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    )
    .await;

    let first = offer(&s, &host, &registered).await;
    assert!(first.secret.expose().starts_with("ys1.po."));
    assert_eq!(first.code.expose().len(), 9);
    assert_eq!(first.expires_in_ms, OFFER_TTL_MS as u64);
    // A host cannot pair with itself.
    refused(
        pair(&s, &host, code(&first), &["workspace:read"]).await,
        StatusCode::BAD_REQUEST,
        ErrorCode::InvalidRequest,
    )
    .await;
    let first = offer(&s, &host, &registered).await;

    let asked: GrantSummary = ok(pair(
        &s,
        &phone,
        code(&first),
        &["workspace:read", "terminal:read", "terminal:control"],
    )
    .await)
    .await;
    assert_eq!(asked.state, GrantState::Pending);
    assert_eq!(asked.host_name, "Workstation");
    assert_eq!(asked.device, phone.device);
    assert!(asked.scopes.is_empty() && asked.projects.is_none());
    assert!(asked.expires_in_ms.unwrap() <= OFFER_TTL_MS as u64);
    // The offer is spent, whichever half is presented.
    refused(
        pair(&s, &phone, secret(&first), &["workspace:read"]).await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    )
    .await;

    // Another device of the same account is neither the host nor the device asking: it sees
    // nothing of the request, and cannot take it back.
    let laptop = s.sign_in("alice", "Laptop", DeviceKind::Computer).await;
    refused(
        s.get_as(&laptop.access, &format!("v1/grants/{}", asked.id))
            .await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    )
    .await;
    refused(
        s.post_as(
            &laptop.access,
            &format!("v1/grants/{}/revoke", asked.id),
            None,
        )
        .await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    )
    .await;
    let theirs: GrantPage = ok(s.get_as(&laptop.access, "v1/grants").await).await;
    assert!(theirs.grants.is_empty());

    let waiting = host_grants(&s, &host, &registered).await;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].device_name, "Phone");
    assert_eq!(waiting[0].state, GrantState::Pending);

    let approve = |who: &Credentials, body: Value| {
        let path = format!("v1/grants/{}/approve", asked.id);
        let access = who.access.clone();
        let s = &s;
        async move { s.post_as(&access, &path, Some(&body)).await }
    };
    let project = ProjectId::new("9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d").unwrap();
    let view_only = json!({
        "scopes": ["workspace:read", "terminal:read"],
        "projects": { "kind": "only", "projects": [project] },
    });
    // The phone cannot answer its own request.
    refused(
        approve(&phone, view_only.clone()).await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    )
    .await;
    // Nor can the host give more than was asked for.
    refused(
        approve(
            &host,
            json!({ "scopes": ["workspace:read", "memory:read"], "projects": { "kind": "all" } }),
        )
        .await,
        StatusCode::BAD_REQUEST,
        ErrorCode::InvalidRequest,
    )
    .await;
    let given: GrantSummary = ok(approve(&host, view_only.clone()).await).await;
    assert_eq!(given.state, GrantState::Approved);
    assert_eq!(
        given.scopes,
        [Scope::WorkspaceRead, Scope::TerminalRead].into()
    );
    assert_eq!(given.projects, Some(ProjectGrant::Only([project].into())));
    assert_eq!(given.expires_in_ms, None);
    refused(
        approve(&host, view_only).await,
        StatusCode::BAD_REQUEST,
        ErrorCode::InvalidRequest,
    )
    .await;

    // The phone sees what it was given.
    let mine: GrantSummary = ok(s
        .get_as(&phone.access, &format!("v1/grants/{}", asked.id))
        .await)
    .await;
    assert_eq!(mine, given);
    let all: GrantPage = ok(s.get_as(&phone.access, "v1/grants").await).await;
    assert_eq!(all.grants, vec![given.clone()]);

    // A second request, denied: the grant in force stands, and the denial leaves the host's list.
    let second = offer(&s, &host, &registered).await;
    let again: GrantSummary = ok(pair(&s, &phone, secret(&second), &["memory:read"]).await).await;
    let denied: GrantSummary = ok(s
        .post_as(&host.access, &format!("v1/grants/{}/deny", again.id), None)
        .await)
    .await;
    assert_eq!(denied.state, GrantState::Denied);
    let listed = host_grants(&s, &host, &registered).await;
    assert_eq!(
        listed.iter().map(|g| g.id.clone()).collect::<Vec<_>>(),
        vec![given.id.clone()]
    );

    // The phone gives its grant back; the host no longer lists it.
    let revoked = s
        .post_as(
            &phone.access,
            &format!("v1/grants/{}/revoke", given.id),
            None,
        )
        .await;
    assert_eq!(revoked.status(), StatusCode::NO_CONTENT);
    assert!(host_grants(&s, &host, &registered).await.is_empty());
    let mine: GrantSummary = ok(s
        .get_as(&phone.access, &format!("v1/grants/{}", given.id))
        .await)
    .await;
    assert_eq!(mine.state, GrantState::Revoked);

    // The host signs in again: the same host, now on its new device. The old one is not it.
    let again = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let moved: HostSummary =
        ok(register(&s, &again, json!({ "host": registered.id, "name": "Desk" })).await).await;
    assert_eq!(
        (moved.id.clone(), moved.name.as_str()),
        (registered.id.clone(), "Desk")
    );
    refused(
        s.post_as(
            &host.access,
            &format!("v1/hosts/{}/offers", registered.id),
            None,
        )
        .await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    )
    .await;

    // A grant in force, then the host removed: it is revoked, and the host is gone from the list.
    let third = offer(&s, &again, &moved).await;
    let asked: GrantSummary = ok(pair(&s, &phone, code(&third), &["workspace:read"]).await).await;
    ok::<GrantSummary>(
        s.post_as(
            &again.access,
            &format!("v1/grants/{}/approve", asked.id),
            Some(&json!({ "scopes": ["workspace:read"], "projects": { "kind": "all" } })),
        )
        .await,
    )
    .await;
    let removed = s
        .post_as(
            &again.access,
            &format!("v1/hosts/{}/remove", moved.id),
            None,
        )
        .await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let seen: HostPage = ok(s.get_as(&phone.access, "v1/hosts").await).await;
    assert!(seen.hosts.is_empty());
    let mine: GrantSummary = ok(s
        .get_as(&phone.access, &format!("v1/grants/{}", asked.id))
        .await)
    .await;
    assert_eq!(mine.state, GrantState::Revoked);
}

/// Two copies of the app on one computer present the same refresh credential, and the server signs
/// the device out. Signing in again must be the same host: a new one would leave the old one on the
/// phone for good, and the phone with a pairing to neither.
async fn a_host_signed_out_for_a_reused_sign_in_comes_back_as_itself(
    records: impl Records + Clone + 'static,
) {
    let s = Served::start(records).await;
    let host = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let registered: HostSummary =
        ok(register(&s, &host, json!({ "name": "Workstation" })).await).await;
    let first = offer(&s, &host, &registered).await;
    let asked: GrantSummary = ok(pair(&s, &phone, secret(&first), &["workspace:read"]).await).await;
    let approve = format!("v1/grants/{}/approve", asked.id);
    let body = json!({ "scopes": ["workspace:read"], "projects": { "kind": "all" } });
    let given: GrantSummary = ok(s.post_as(&host.access, &approve, Some(&body)).await).await;
    assert_eq!(given.state, GrantState::Approved);

    // Traded in, then presented again once the moment for a retry has been used up.
    let refresh = TokenRequest::Refresh {
        refresh: host.refresh.clone(),
    };
    for _ in 0..3 {
        s.token(&refresh).await;
    }
    refused(
        s.post_as(
            &host.access,
            &format!("v1/hosts/{}/offers", registered.id),
            None,
        )
        .await,
        StatusCode::UNAUTHORIZED,
        ErrorCode::Unauthenticated,
    )
    .await;

    let again = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let back: HostSummary = ok(register(
        &s,
        &again,
        json!({ "host": registered.id, "name": "Workstation" }),
    )
    .await)
    .await;
    assert_eq!(back.id, registered.id);
    assert!(back.current);

    let seen: HostPage = ok(s.get_as(&phone.access, "v1/hosts").await).await;
    assert_eq!(seen.hosts.len(), 1, "one computer on the phone, not two");
    let grant: GrantSummary = ok(s
        .get_as(&phone.access, &format!("v1/grants/{}", asked.id))
        .await)
    .await;
    assert_eq!(grant.state, GrantState::Approved, "and it is still paired");
    assert_eq!(host_grants(&s, &again, &back).await.len(), 1);
    // Offers are this computer's again.
    offer(&s, &again, &back).await;
}

async fn another_account_reaches_none_of_it(records: impl Records + Clone + 'static) {
    let s = Served::start(records).await;
    let host = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let bob = s.sign_in("bob", "Bob's phone", DeviceKind::Phone).await;
    let bobs_host = s.sign_in("bob", "Bob's host", DeviceKind::Host).await;
    let registered: HostSummary =
        ok(register(&s, &host, json!({ "name": "Workstation" })).await).await;
    let alices = offer(&s, &host, &registered).await;

    // Bob holding Alice's code or secret gets nothing, and spends nothing.
    for key in [code(&alices), secret(&alices)] {
        refused(
            pair(&s, &bob, key, &["workspace:read"]).await,
            StatusCode::NOT_FOUND,
            ErrorCode::NotFound,
        )
        .await;
    }
    let bobs_hosts: HostPage = ok(s.get_as(&bob.access, "v1/hosts").await).await;
    assert!(bobs_hosts.hosts.is_empty());
    // Nor can Bob's host take Alice's host's id.
    refused(
        register(
            &s,
            &bobs_host,
            json!({ "host": registered.id, "name": "Mine" }),
        )
        .await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    )
    .await;
    for path in [
        format!("v1/hosts/{}/offers", registered.id),
        format!("v1/hosts/{}/remove", registered.id),
    ] {
        refused(
            s.post_as(&bobs_host.access, &path, None).await,
            StatusCode::NOT_FOUND,
            ErrorCode::NotFound,
        )
        .await;
    }
    refused(
        s.get_as(
            &bobs_host.access,
            &format!("v1/hosts/{}/grants", registered.id),
        )
        .await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    )
    .await;

    // Alice's own phone still redeems it: Bob's misses were his account's, not hers.
    let asked: GrantSummary = ok(pair(&s, &phone, code(&alices), &["workspace:read"]).await).await;
    refused(
        s.get_as(&bob.access, &format!("v1/grants/{}", asked.id))
            .await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    )
    .await;
    for path in [
        format!("v1/grants/{}/deny", asked.id),
        format!("v1/grants/{}/revoke", asked.id),
    ] {
        refused(
            s.post_as(&bobs_host.access, &path, None).await,
            StatusCode::NOT_FOUND,
            ErrorCode::NotFound,
        )
        .await;
    }
    refused(
        s.post_as(
            &bobs_host.access,
            &format!("v1/grants/{}/approve", asked.id),
            Some(&json!({ "scopes": ["workspace:read"], "projects": { "kind": "all" } })),
        )
        .await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    )
    .await;
    let bobs_grants: GrantPage = ok(s.get_as(&bob.access, "v1/grants").await).await;
    assert!(bobs_grants.grants.is_empty());
    // And Alice's request still waits, untouched.
    let waiting = host_grants(&s, &host, &registered).await;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].state, GrantState::Pending);

    // A device signed out loses its grant: the host stops listing it.
    ok::<GrantSummary>(
        s.post_as(
            &host.access,
            &format!("v1/grants/{}/approve", asked.id),
            Some(&json!({ "scopes": ["workspace:read"], "projects": { "kind": "all" } })),
        )
        .await,
    )
    .await;
    let signed_out = s
        .post_as(
            &host.access,
            &format!("v1/devices/{}/revoke", phone.device),
            None,
        )
        .await;
    assert_eq!(signed_out.status(), StatusCode::NO_CONTENT);
    assert!(host_grants(&s, &host, &registered).await.is_empty());
}

#[tokio::test]
async fn wrong_codes_spend_the_accounts_open_offer() {
    let s = Served::start(MemoryRecords::default()).await;
    let host = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let registered: HostSummary =
        ok(register(&s, &host, json!({ "name": "Workstation" })).await).await;
    let open = offer(&s, &host, &registered).await;
    let wrong = if open.code.expose() == "0000-0000" {
        "1111-1111"
    } else {
        "0000-0000"
    };
    for _ in 0..MAX_OFFER_MISSES {
        refused(
            pair(
                &s,
                &phone,
                json!({ "kind": "code", "value": wrong }),
                &["workspace:read"],
            )
            .await,
            StatusCode::NOT_FOUND,
            ErrorCode::NotFound,
        )
        .await;
    }
    refused(
        pair(&s, &phone, code(&open), &["workspace:read"]).await,
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
    )
    .await;
    // A new offer works.
    let fresh = offer(&s, &host, &registered).await;
    ok::<GrantSummary>(pair(&s, &phone, code(&fresh), &["workspace:read"]).await).await;
}

#[tokio::test]
async fn malformed_pairings_are_refused_before_anything_is_spent() {
    let s = Served::start(MemoryRecords::default()).await;
    let host = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let registered: HostSummary =
        ok(register(&s, &host, json!({ "name": "Workstation" })).await).await;
    let open = offer(&s, &host, &registered).await;
    for (offer, scopes) in [
        (code(&open), vec![]),
        (
            json!({ "kind": "code", "value": "ABC-123" }),
            vec!["workspace:read"],
        ),
        (
            json!({ "kind": "secret", "value": "" }),
            vec!["workspace:read"],
        ),
    ] {
        refused(
            pair(&s, &phone, offer, &scopes).await,
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidRequest,
        )
        .await;
    }
    refused(
        s.post_as(
            &phone.access,
            "v1/pairings",
            Some(&json!({ "nonsense": true })),
        )
        .await,
        StatusCode::BAD_REQUEST,
        ErrorCode::InvalidRequest,
    )
    .await;
    refused(
        s.client
            .post(s.url("v1/pairings"))
            .json(&json!({ "offer": code(&open), "scopes": ["workspace:read"] }))
            .send()
            .await
            .unwrap(),
        StatusCode::UNAUTHORIZED,
        ErrorCode::Unauthenticated,
    )
    .await;
    refused(
        register(&s, &host, json!({ "name": "two\nlines" })).await,
        StatusCode::BAD_REQUEST,
        ErrorCode::InvalidRequest,
    )
    .await;
    // None of that spent the offer.
    ok::<GrantSummary>(pair(&s, &phone, code(&open), &["workspace:read"]).await).await;
}

/// A desktop from before workflow scopes cannot read those names. The server drops
/// them from every summary of a host that has not stated minor 7, and does not
/// store them as granted. A host that states minor 7 still sees them.
async fn workflow_scopes_follow_the_host_protocol(records: impl Records + Clone + 'static) {
    let s = Served::start(records).await;
    let host = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let registered: HostSummary =
        ok(register(&s, &host, json!({ "name": "Workstation" })).await).await;
    let asked = ["workspace:read", "workflow:read", "workflow:decide"];

    let silent = offer(&s, &host, &registered).await;
    let pending: GrantSummary = ok(pair(&s, &phone, code(&silent), &asked).await).await;
    let listed = grant_text(&s, &host, &registered).await;
    let own = grant_one(&s, &phone, &pending.id).await;
    assert!(
        !listed.contains("workflow:") && !own.contains("workflow:"),
        "a host that stated no minor is not shown workflow scopes"
    );

    let older = offer_as(
        &s,
        &host,
        &registered,
        Some(&json!({ "protocol": { "major": 1, "minor": 6 } })),
    )
    .await;
    let pending: GrantSummary = ok(pair(&s, &phone, code(&older), &asked).await).await;
    let shown = grant_one(&s, &host, &pending.id).await;
    assert!(!shown.contains("workflow:"), "minor 6 is not shown them");
    refused(
        s.post_as(
            &host.access,
            &format!("v1/grants/{}/approve", pending.id),
            Some(&json!({
                "scopes": ["workflow:read", "workflow:decide"],
                "projects": { "kind": "all" },
            })),
        )
        .await,
        StatusCode::BAD_REQUEST,
        ErrorCode::InvalidRequest,
    )
    .await;
    let given: GrantSummary = ok(s
        .post_as(
            &host.access,
            &format!("v1/grants/{}/approve", pending.id),
            Some(&json!({
                "scopes": ["workspace:read", "workflow:read", "workflow:decide"],
                "projects": { "kind": "all" },
            })),
        )
        .await)
    .await;
    assert_eq!(given.scopes, [Scope::WorkspaceRead].into());
    assert!(!grant_one(&s, &host, &given.id).await.contains("workflow:"));

    // Stating minor 7 later does not put those scopes onto a grant that was given without them.
    s.post_as(
        &host.access,
        "v1/relay/tickets",
        Some(&json!({
            "role": "host",
            "host": registered.id,
            "protocol": { "major": 1, "minor": 7 },
        })),
    )
    .await
    .error_for_status()
    .unwrap();
    let later: GrantSummary = ok(s
        .get_as(&host.access, &format!("v1/grants/{}", given.id))
        .await)
    .await;
    assert!(!later.scopes.contains(&Scope::WorkflowRead));
    assert!(!later.scopes.contains(&Scope::WorkflowDecide));
    assert!(later.requested.contains(&Scope::WorkflowRead));

    let current = offer_as(
        &s,
        &host,
        &registered,
        Some(&json!({ "protocol": { "major": 1, "minor": 7 } })),
    )
    .await;
    let visible: GrantSummary = ok(pair(&s, &phone, code(&current), &asked).await).await;
    let text = grant_one(&s, &host, &visible.id).await;
    assert!(text.contains("workflow:read") && text.contains("workflow:decide"));
    assert!(visible.requested.contains(&Scope::WorkflowRead));
    assert!(visible.requested.contains(&Scope::WorkflowDecide));
}

async fn grant_text(s: &Served, host: &Credentials, id: &HostSummary) -> String {
    s.get_as(&host.access, &format!("v1/hosts/{}/grants", id.id))
        .await
        .text()
        .await
        .unwrap()
}

async fn grant_one(s: &Served, who: &Credentials, id: &remote_proto::GrantId) -> String {
    s.get_as(&who.access, &format!("v1/grants/{id}"))
        .await
        .text()
        .await
        .unwrap()
}

#[tokio::test]
async fn one_address_may_try_only_so_many_pairings_and_offers() {
    let s = Served::start_with(
        MemoryRecords::default(),
        http::Options {
            offers_per_minute: 2,
            pairings_per_minute: 2,
            ..http::Options::default()
        },
    )
    .await;
    let host = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let registered: HostSummary =
        ok(register(&s, &host, json!({ "name": "Workstation" })).await).await;
    offer(&s, &host, &registered).await;
    let last = offer(&s, &host, &registered).await;
    refused(
        s.post_as(
            &host.access,
            &format!("v1/hosts/{}/offers", registered.id),
            None,
        )
        .await,
        StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::RateLimited,
    )
    .await;
    let wrong = json!({ "kind": "code", "value": "ZZZZ-ZZZZ" });
    pair(&s, &phone, wrong.clone(), &["workspace:read"]).await;
    pair(&s, &phone, wrong, &["workspace:read"]).await;
    refused(
        pair(&s, &phone, code(&last), &["workspace:read"]).await,
        StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::RateLimited,
    )
    .await;
}

const EVERYTHING: &[&str] = &["workspace:read", "terminal:read", "terminal:control"];

async fn ask(s: &Served, device: &Credentials, host: &HostSummary) -> reqwest::Response {
    s.post_as(
        &device.access,
        &format!("v1/hosts/{}/access", host.id),
        Some(&json!({ "scopes": EVERYTHING })),
    )
    .await
}

async fn approve(s: &Served, host: &Credentials, grant: &GrantSummary) -> GrantSummary {
    ok(s.post_as(
        &host.access,
        &format!("v1/grants/{}/approve", grant.id),
        Some(&json!({ "scopes": EVERYTHING, "projects": { "kind": "all" } })),
    )
    .await)
    .await
}

async fn act(s: &Served, who: &Credentials, grant: &GrantSummary, action: &str) {
    let done = s
        .post_as(
            &who.access,
            &format!("v1/grants/{}/{action}", grant.id),
            None,
        )
        .await;
    assert!(done.status().is_success(), "{action}: {}", done.status());
}

async fn ticket(s: &Served, device: &Credentials, host: &HostSummary) -> reqwest::Response {
    s.post_as(
        &device.access,
        "v1/relay/tickets",
        Some(&json!({ "role": "device", "host": host.id })),
    )
    .await
}

async fn a_device_asks_a_computer_of_its_account_for_access_with_no_code(
    records: impl Records + Clone + 'static,
) {
    let s = Served::start(records).await;
    let host = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let registered: HostSummary =
        ok(register(&s, &host, json!({ "name": "Workstation" })).await).await;

    // Asking gives nothing by itself: the host is asked, as by a pairing.
    let asked: GrantSummary = ok(ask(&s, &phone, &registered).await).await;
    assert_eq!(asked.state, GrantState::Pending);
    assert!(asked.scopes.is_empty());
    refused(
        ticket(&s, &phone, &registered).await,
        StatusCode::FORBIDDEN,
        ErrorCode::Forbidden,
    )
    .await;
    let waiting = host_grants(&s, &host, &registered).await;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].id, asked.id);
    assert_eq!(waiting[0].device_kind, Some(DeviceKind::Phone));

    // Asked again while it waits, it is the same request.
    let again: GrantSummary = ok(ask(&s, &phone, &registered).await).await;
    assert_eq!(again.id, asked.id);
    assert_eq!(host_grants(&s, &host, &registered).await.len(), 1);

    // The host answers, and the device gets in. Asking then says what it has.
    approve(&s, &host, &asked).await;
    let has: GrantSummary = ok(ask(&s, &phone, &registered).await).await;
    assert_eq!((has.id, has.state), (asked.id, GrantState::Approved));
    assert!(ticket(&s, &phone, &registered).await.status().is_success());

    // Nothing to ask for, and nobody to ask.
    refused(
        s.post_as(
            &phone.access,
            &format!("v1/hosts/{}/access", registered.id),
            Some(&json!({ "scopes": [] })),
        )
        .await,
        StatusCode::BAD_REQUEST,
        ErrorCode::InvalidRequest,
    )
    .await;
    refused(
        ask(&s, &host, &registered).await,
        StatusCode::BAD_REQUEST,
        ErrorCode::InvalidRequest,
    )
    .await;
}

async fn a_refusal_is_not_undone_by_asking_again(records: impl Records + Clone + 'static) {
    let s = Served::start(records).await;
    let host = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let registered: HostSummary =
        ok(register(&s, &host, json!({ "name": "Workstation" })).await).await;

    let asked: GrantSummary = ok(ask(&s, &phone, &registered).await).await;
    act(&s, &host, &asked, "deny").await;
    refused(
        ask(&s, &phone, &registered).await,
        StatusCode::FORBIDDEN,
        ErrorCode::Forbidden,
    )
    .await;
    assert!(host_grants(&s, &host, &registered).await.is_empty());

    // A code from that computer is its person's yes.
    let shown = offer(&s, &host, &registered).await;
    let paired: GrantSummary = ok(pair(&s, &phone, code(&shown), EVERYTHING).await).await;
    approve(&s, &host, &paired).await;
    assert!(ticket(&s, &phone, &registered).await.status().is_success());

    // Taken back is a no as well.
    act(&s, &host, &paired, "revoke").await;
    refused(
        ask(&s, &phone, &registered).await,
        StatusCode::FORBIDDEN,
        ErrorCode::Forbidden,
    )
    .await;
}

async fn a_code_answers_the_request_that_waits_already(records: impl Records + Clone + 'static) {
    let s = Served::start(records).await;
    let host = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let laptop = s.sign_in("alice", "Laptop", DeviceKind::Computer).await;
    let registered: HostSummary =
        ok(register(&s, &host, json!({ "name": "Workstation" })).await).await;

    // It asked by itself, and then its person typed the code all the same.
    let asked: GrantSummary = ok(ask(&s, &laptop, &registered).await).await;
    let shown = offer(&s, &host, &registered).await;
    let paired: GrantSummary = ok(pair(&s, &laptop, code(&shown), EVERYTHING).await).await;
    assert_eq!(paired.id, asked.id);
    assert_eq!(host_grants(&s, &host, &registered).await.len(), 1);

    // So taking it back leaves nothing waiting behind it.
    approve(&s, &host, &paired).await;
    act(&s, &host, &paired, "revoke").await;
    assert!(host_grants(&s, &host, &registered).await.is_empty());
    refused(
        ask(&s, &laptop, &registered).await,
        StatusCode::FORBIDDEN,
        ErrorCode::Forbidden,
    )
    .await;
}

async fn a_request_nobody_answered_can_be_made_again(records: impl Records + Clone + 'static) {
    let s = Served::start(records.clone()).await;
    let host = s.sign_in("alice", "Workstation", DeviceKind::Host).await;
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    let registered: HostSummary =
        ok(register(&s, &host, json!({ "name": "Workstation" })).await).await;
    // Asked an hour ago, and lapsed since.
    let earlier = http::now_ms() - 60 * 60_000;
    let account = records
        .find_account(&s.idp.issuer(), "alice")
        .await
        .unwrap()
        .unwrap();
    let lapsed = GrantRecord {
        id: GrantId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
        account,
        host: registered.id.clone(),
        device: phone.device.clone(),
        requested: [Scope::WorkspaceRead].into(),
        scopes: Default::default(),
        projects: None,
        status: GrantStatus::Pending,
        created_at: earlier,
        expires_at: earlier + OFFER_TTL_MS,
        decided_at: None,
    };
    records.add_grant(lapsed.clone()).await.unwrap();

    let asked: GrantSummary = ok(ask(&s, &phone, &registered).await).await;
    assert_eq!(asked.state, GrantState::Pending);
    assert_ne!(asked.id, lapsed.id);
}

async fn one_sign_in_is_a_host_and_reaches_others(records: impl Records + Clone + 'static) {
    let s = Served::start(records).await;
    // One signed in as a host first, the other to reach others first: both do both.
    let desk = s.sign_in("alice", "Desk", DeviceKind::Host).await;
    let laptop = s.sign_in("alice", "Laptop", DeviceKind::Computer).await;
    let desk_host: HostSummary = ok(register(&s, &desk, json!({ "name": "Desk" })).await).await;
    let laptop_host: HostSummary =
        ok(register(&s, &laptop, json!({ "name": "Laptop" })).await).await;

    for (from, to, there) in [(&desk, &laptop, &laptop_host), (&laptop, &desk, &desk_host)] {
        let asked: GrantSummary = ok(ask(&s, from, there).await).await;
        approve(&s, to, &asked).await;
        assert!(ticket(&s, from, there).await.status().is_success());
        // Each is a host in its own right: its link, syncing, and notices.
        let link = s
            .post_as(
                &to.access,
                "v1/relay/tickets",
                Some(&json!({ "role": "host", "host": there.id })),
            )
            .await;
        assert!(link.status().is_success(), "{}", link.status());
        let pulled = s.get_as(&to.access, "v1/sync/pull?after=0").await;
        assert!(pulled.status().is_success(), "{}", pulled.status());
        let notice = s
            .post_as(
                &to.access,
                "v1/notices",
                Some(&json!({
                    "eventKey": format!("agent:{}:finished:1", there.id),
                    "category": "agent",
                    "kind": "finished",
                })),
            )
            .await;
        assert!(notice.status().is_success(), "{}", notice.status());
    }

    // A phone reaches, and is no host.
    let phone = s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    refused(
        register(&s, &phone, json!({ "name": "Phone" })).await,
        StatusCode::FORBIDDEN,
        ErrorCode::Forbidden,
    )
    .await;
}
