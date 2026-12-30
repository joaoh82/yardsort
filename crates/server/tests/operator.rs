//! The operator's account look-up (`POST /v1/operator/account`, `docs/design/46-remote-r7.md`
//! §11): a billing service names a person by their login and gets the very account id the
//! entitlements service is asked about. Nothing is made unless asked, so a deleted account stays
//! deleted. And the deleted accounts, read from the journal (`GET /v1/operator/deleted`), so
//! billing can end a subscription. Off without a token, refused with a wrong one, limited apart from signing in. Over
//! HTTP, on each store.

mod common;

use common::idp::now_ms;
use common::plans::Plans;
use common::served::*;
use remote_proto::account::{DeviceKind, Secret, TokenRequest};
use serde_json::{json, Value};
use yardsort_server::records::{AccountId, MemoryRecords, Records};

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
    the_account_named_is_the_one_entitlements_is_asked_about,
    a_person_who_never_signed_in_gets_one_account_for_good,
    a_deleted_account_is_not_made_again_by_a_look_up,
    without_the_token_nothing_is_answered,
    a_burst_of_look_ups_is_not_held_to_the_sign_in_limit,
    deleted_accounts_are_told_once_settled_and_once_only,
    the_deleted_list_needs_the_token_and_a_real_cursor,
);

const OPERATOR: &str = "the-operator-token";

async fn look_up(s: &Served, token: Option<&str>, body: Value) -> reqwest::Response {
    let mut request = s.client.post(s.url("v1/operator/account")).json(&body);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    request.send().await.unwrap()
}

async fn account_of(s: &Served, subject: &str) -> String {
    found(s, subject, false).await
}

async fn found(s: &Served, subject: &str, create: bool) -> String {
    let response = look_up(
        s,
        Some(OPERATOR),
        json!({ "subject": subject, "create": create }),
    )
    .await;
    assert_eq!(response.status(), 200, "{}", response.text().await.unwrap());
    let body: Value = response.json().await.unwrap();
    body["account"].as_str().unwrap().to_owned()
}

async fn the_account_named_is_the_one_entitlements_is_asked_about(
    records: impl Records + Clone + 'static,
) {
    let plans = Plans::start().await;
    let s = Served::start_operated(records, plans.entitlements(), OPERATOR).await;
    s.sign_in("alice", "Laptop", DeviceKind::Computer).await;
    s.sign_in("alice", "Phone", DeviceKind::Phone).await;
    s.sign_in("bob", "Desktop", DeviceKind::Computer).await;
    // An answer is kept a minute per account, so Alice's second device asks nothing new.
    let asked: Vec<String> = plans
        .asked()
        .iter()
        .map(|(_, q)| q["account"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(asked.len(), 2, "one question per account");

    let alice = account_of(&s, "alice").await;
    let bob = account_of(&s, "bob").await;
    assert_eq!(asked, [alice.clone(), bob.clone()]);
    assert_ne!(alice, bob);
}

async fn a_person_who_never_signed_in_gets_one_account_for_good(
    records: impl Records + Clone + 'static,
) {
    let plans = Plans::start().await;
    let s = Served::start_operated(records, plans.entitlements(), OPERATOR).await;
    // Without `create`, nobody is made.
    let unknown = look_up(&s, Some(OPERATOR), json!({ "subject": "carol" })).await;
    assert_eq!(unknown.status(), 404);

    let first = found(&s, "carol", true).await;
    assert_eq!(
        found(&s, " carol ", true).await,
        first,
        "the same person, asked again"
    );
    assert_eq!(account_of(&s, "carol").await, first);

    // Signing in later lands in that same account.
    s.sign_in("carol", "Laptop", DeviceKind::Computer).await;
    let asked = plans.asked();
    assert_eq!(asked.last().unwrap().1["account"], first.as_str());

    let blank = look_up(&s, Some(OPERATOR), json!({ "subject": "  " })).await;
    assert_eq!(blank.status(), 400);
    let unknown_field = look_up(
        &s,
        Some(OPERATOR),
        json!({ "subject": "carol", "issuer": "x" }),
    )
    .await;
    assert_eq!(unknown_field.status(), 400);
}

async fn a_deleted_account_is_not_made_again_by_a_look_up(records: impl Records + Clone + 'static) {
    let plans = Plans::start().await;
    let s = Served::start_operated(records.clone(), plans.entitlements(), OPERATOR).await;
    s.sign_in("frank", "Laptop", DeviceKind::Computer).await;
    let frank = account_of(&s, "frank").await;
    records
        .delete_account(&AccountId(frank), now_ms())
        .await
        .unwrap()
        .expect("deleted");

    // A webhook arriving after the deletion asks without `create`: nothing comes back.
    let after = look_up(&s, Some(OPERATOR), json!({ "subject": "frank" })).await;
    assert_eq!(after.status(), 404);
    let issuer = s.idp.issuer();
    assert_eq!(records.find_account(&issuer, "frank").await.unwrap(), None);
}

async fn without_the_token_nothing_is_answered(records: impl Records + Clone + 'static) {
    let plans = Plans::start().await;
    let operated = Served::start_operated(records.clone(), plans.entitlements(), OPERATOR).await;
    for token in [None, Some("wrong"), Some("the-operator-token-and-more")] {
        let refused = look_up(&operated, token, json!({ "subject": "dave" })).await;
        assert_eq!(refused.status(), 401, "{token:?}");
        assert_eq!(refused.headers()["www-authenticate"], "Bearer");
    }
    // A device's own access token is not the operator's.
    let device = operated
        .sign_in("erin", "Laptop", DeviceKind::Computer)
        .await;
    let as_device = look_up(
        &operated,
        Some(device.access.expose()),
        json!({ "subject": "erin" }),
    )
    .await;
    assert_eq!(as_device.status(), 401);
    // A caller without the token learns nothing from a malformed body either.
    let malformed = look_up(&operated, Some("wrong"), json!({ "nope": 1 })).await;
    assert_eq!(malformed.status(), 401);
    // Nobody was made for the refused look-ups.
    let issuer = operated.idp.issuer();
    assert_eq!(records.find_account(&issuer, "dave").await.unwrap(), None);

    // A server with no operator token has no such endpoint.
    let plain = Served::start_entitled(records, plans.entitlements()).await;
    let off = look_up(&plain, Some(OPERATOR), json!({ "subject": "dave" })).await;
    assert_eq!(off.status(), 404);
}

async fn a_burst_of_look_ups_is_not_held_to_the_sign_in_limit(
    records: impl Records + Clone + 'static,
) {
    let plans = Plans::start().await;
    let s = Served::start_operated(records, plans.entitlements(), OPERATOR).await;
    s.sign_in("grace", "Laptop", DeviceKind::Computer).await;
    // More than signing in allows one address a minute.
    let past = yardsort_server::http::TOKENS_PER_MINUTE + 10;
    for _ in 0..past {
        let response = look_up(&s, Some(OPERATOR), json!({ "subject": "grace" })).await;
        assert_eq!(response.status(), 200);
    }
    // And the sign-in limit is untouched: a refresh from the same address is answered on its
    // merits, not refused for the burst.
    let refresh = s
        .token(&TokenRequest::Refresh {
            refresh: Secret::new("not-a-refresh-credential"),
        })
        .await;
    assert_ne!(refresh.status(), 429);
    assert_eq!(refresh.status(), 401);
}

async fn deleted_after(s: &Served, token: Option<&str>, after: Option<&str>) -> reqwest::Response {
    let mut url = s.url("v1/operator/deleted");
    if let Some(after) = after {
        url.query_pairs_mut().append_pair("after", after);
    }
    let mut request = s.client.get(url);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    request.send().await.unwrap()
}

async fn deleted_page(s: &Served, after: Option<&str>) -> Value {
    let response = deleted_after(s, Some(OPERATOR), after).await;
    assert_eq!(response.status(), 200, "{}", response.text().await.unwrap());
    response.json().await.unwrap()
}

async fn deleted_accounts_are_told_once_settled_and_once_only(
    records: impl Records + Clone + 'static,
) {
    let plans = Plans::start().await;
    let s = Served::start_operated(records.clone(), plans.entitlements(), OPERATOR).await;
    for person in ["heidi", "ivan", "judy"] {
        s.sign_in(person, "Laptop", DeviceKind::Computer).await;
    }
    let heidi = account_of(&s, "heidi").await;
    let judy = account_of(&s, "judy").await;
    let settled = now_ms() - 2 * yardsort_server::OPERATOR_SETTLED_MS;
    records
        .delete_account(&AccountId(heidi.clone()), settled)
        .await
        .unwrap()
        .expect("deleted");
    // Deleted just now: not read yet, in case another instance is still writing its row.
    records
        .delete_account(&AccountId(judy.clone()), now_ms())
        .await
        .unwrap()
        .expect("deleted");

    let first = deleted_page(&s, None).await;
    assert_eq!(
        first["accounts"],
        json!([{ "account": heidi, "at": settled }])
    );
    assert_eq!(first["more"], false);
    let cursor = first["cursor"].as_str().unwrap().to_owned();

    // Asked again after the cursor: nothing new, and the cursor stays.
    let again = deleted_page(&s, Some(&cursor)).await;
    assert_eq!(again["accounts"], json!([]));
    assert_eq!(again["cursor"], cursor.as_str());
    // Ivan, never deleted, is never named.
    assert!(!first.to_string().contains(&account_of(&s, "ivan").await));
}

async fn the_deleted_list_needs_the_token_and_a_real_cursor(
    records: impl Records + Clone + 'static,
) {
    let plans = Plans::start().await;
    let operated = Served::start_operated(records.clone(), plans.entitlements(), OPERATOR).await;
    for token in [None, Some("wrong")] {
        let refused = deleted_after(&operated, token, None).await;
        assert_eq!(refused.status(), 401, "{token:?}");
    }
    // A device's own access token is not the operator's.
    let device = operated
        .sign_in("kim", "Laptop", DeviceKind::Computer)
        .await;
    let as_device = deleted_after(&operated, Some(device.access.expose()), None).await;
    assert_eq!(as_device.status(), 401);
    for cursor in ["nonsense", "journal/12"] {
        let refused = deleted_after(&operated, Some(OPERATOR), Some(cursor)).await;
        assert_eq!(refused.status(), 400, "{cursor}");
    }
    // Nothing deleted yet: an empty page, no cursor.
    let empty = deleted_page(&operated, None).await;
    assert_eq!(
        empty,
        json!({ "accounts": [], "cursor": null, "more": false })
    );

    let plain = Served::start_entitled(records, plans.entitlements()).await;
    let off = deleted_after(&plain, Some(OPERATOR), None).await;
    assert_eq!(off.status(), 404);
}
