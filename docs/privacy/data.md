# What Yardsort keeps, and where

Everything the managed service (`remote.yardsort.sh`) and the phone app keep that concerns a
person, read from the code on 2026-11-29 and checked against it again by someone who had not
written it. The App Store's privacy answers ([app-store.md](app-store.md)), Play's data safety form
([play-data-safety.md](play-data-safety.md)) and the privacy policy
([policy.md](policy.md), published at `https://yardsort.sh/privacy/`) are written from this page, so a change to what is kept
changes this page first, in the same pull request. The design is [46](../design/46-remote-r7.md),
slice 8 and question 9.

Two words below mean different things. **Valid for** is how long something can be used. **Removed**
is when the row is gone. Several rows are removed lazily, at the next event of the same kind rather
than on a timer, so they can outlast their validity; each says so.

Yardsort on a computer, without Remote, has no account and sends nothing to a Yardsort server: its
projects, workspaces, agents and notes stay in its own database on that computer. It asks GitHub
for a newer release (`src-tauri/tauri.conf.json`, the updater); **Assist**, when someone sets it up
with their own key, sends what it judges to TypeSafe (`api.typesafe.ai`,
[Assist](../guide/assist.md)); and the agents and tools a person runs in it reach whatever those
reach. Everything below exists only for someone who turned Remote on and signed in to a server.

## What is not collected

- **No analytics, no crash reporting, no advertising, no tracking** in the server, the desktop app
  or the phone app's own code, and nothing shared with a data broker or used across other
  companies' apps. **One exception, on Android:** the camera library scans the pairing code with
  Google's **ML Kit**, which sends Google diagnostics of its own: the device's make, model and OS,
  the app's package and version, a per-installation identifier, performance metrics and error
  codes, encrypted, not given to third parties, and with no switch to turn it off
  ([Google's disclosure](https://developers.google.com/ml-kit/android-data-disclosure)). The image
  itself stays on the phone. iOS scans with the system's own camera framework and sends nothing.
- **No IP address in a readable form.** The server reads the client's address from Fly's
  `Fly-Client-IP` only to limit how often it is asked, and keeps an unsalted SHA-256 hash of it
  (an IPv6 address cut to its /64 first) for about two minutes: a sweep every minute removes those
  a minute old (`crates/server/src/limit.rs`, `migrations/0004`). A hash of an IPv4 address can be
  reversed by trying every address, so this is short-lived, not anonymous. The request log has
  method, path, status and time: no address, no user agent (`crates/server/src/http.rs`).
- **No password** at the server. Signing in happens at the identity provider, in the system
  browser.
- **What passes between a phone and a computer is not stored.** Terminal input and output, Chat
  messages, decisions and a picture someone picks (with its file name) go through the server's relay
  and are counted in bytes (below), never written down. They are encrypted on the way (TLS) to the
  server and from it to the computer, **not end to end**: the server could read them as they pass,
  and does not.

## The server

PostgreSQL on Neon (`aws-eu-central-1`, Frankfurt), the server on Fly (`fra`). Everything below is
removed with the account ([deleting your account](../guide/delete-account.md)), apart from what
says otherwise. Migrations are in `crates/server/migrations/`.

| What                                                                                                                                                                                                                                                                                                                                                               | Valid for, and removed                                                                                                                                                | Table                          |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------ |
| The account: the identity provider's address (issuer) and the person's id there (subject). **Never an email**                                                                                                                                                                                                                                                      | Until deleted                                                                                                                                                         | `0001` `accounts`              |
| A sign-in under way: random state, the PKCE verifier, where to send the device back to. No identity                                                                                                                                                                                                                                                                | Valid 10 minutes; removed at a later sign-in                                                                                                                          | `0001` `pending_logins`        |
| **The email**, as the provider gave it at sign-in, so the phone can show which account it is                                                                                                                                                                                                                                                                       | Valid 60 seconds; removed when the phone takes it, or at a later sign-in on the server. A sign-in abandoned after the browser leaves it until then                    | `0015` `handoffs`              |
| Each device signed in: a name the person can change (the phone suggests the system's, which is often the owner's name), its kind and platform, when signed in, last seen, when and why revoked                                                                                                                                                                     | Until the account is deleted, revoked ones included                                                                                                                   | `0001` `devices`               |
| Credentials, as hashes                                                                                                                                                                                                                                                                                                                                             | Valid 15 minutes (access) and 90 days (refresh); a device's old hashes removed at its next refresh, its last ones with the account                                    | `0001`, `0005`                 |
| Each computer (host): its name, when added and removed                                                                                                                                                                                                                                                                                                             | Until the account is deleted                                                                                                                                          | `0002`, `0008` `hosts`         |
| Which device may reach which computer, and for which projects                                                                                                                                                                                                                                                                                                      | Until the account is deleted                                                                                                                                          | `0002` `grants`                |
| Pairing codes, hashed                                                                                                                                                                                                                                                                                                                                              | 5 minutes                                                                                                                                                             | `0002` `host_offers`           |
| Which of the server's instances holds a computer's link. Nothing the link carries                                                                                                                                                                                                                                                                                  | While the link is open                                                                                                                                                | `0003` `relay_links`           |
| **Push tokens** (APNs or FCM), as they are, since the push service needs them, and the protocol version the app speaks, so that an older app is not sent a notice it cannot open                                                                                                                                                                                   | Until replaced, the device revoked, the push service says it lapsed, or the account deleted. Turning notifications off does not remove it; nothing is sent to it then | `0006`, `0016` `push_tokens`   |
| Notification switches, among them whether to be told when a device signs in to the account                                                                                                                                                                                                                                                                         | Until the account is deleted                                                                                                                                          | `0006`, `0009`, `0013`, `0016` |
| Notices on their way to a phone: a category and the server's own fixed words ("A task finished", "A device signed in to your account"), with ids. Never a title, a path or an agent's words                                                                                                                                                                        | Valid 24 hours; removed with the account's next notice, or the account                                                                                                | `0006`, `0007`, `0009`         |
| **Synced records** from a person's computers, as the computer wrote them, up to 16 KiB each, never read or logged by the server: a project's name and git remote URL; a note's text, author, agent and the computer it came from; a workspace's name, branch, base branch, the computer, and the tasks linked to it (their source, repository, key, URL and title) | Until deleted on a computer: then the body goes at once, and an id-only marker stays until the account is deleted                                                     | `0010` `sync_records`          |
| Sync's history: which record changed, from which computer, when. Never a body                                                                                                                                                                                                                                                                                      | 90 days (`sync_changes`); applied operations' ids 30 days (`sync_ops`)                                                                                                | `0010`                         |
| Per account and day: relay bytes, peak streams, sync bytes, devices active                                                                                                                                                                                                                                                                                         | 400 days                                                                                                                                                              | `0012` `usage_days`            |
| Which devices were active on a day                                                                                                                                                                                                                                                                                                                                 | That day and the next                                                                                                                                                 | `0012` `usage_devices`         |
| A deleted account's credential hashes, linked to nothing, so a device asking with one is told why                                                                                                                                                                                                                                                                  | Valid until each would have lapsed, at most 90 days; removed when a later account is deleted                                                                          | `0011` `deleted_credentials`   |

Deleting the rows that are removed lazily on a timer of their own, so that "valid for" and
"removed" are the same, is a change to the server still to make (46 §16).

**The journal.** Each revocation and deletion is also written, as it happens, to an append-only
record (the `journal` table and a Tigris bucket in the same Fly organization), so that restoring a
backup cannot bring back what was revoked or deleted (46 §3, question 6). An entry holds the
server's own ids for the account and the devices, computers and grants concerned, the reason given
for a revocation, and a time: **no name, no subject, no email** (`crates/server/src/journal.rs`).
It is never deleted, so those ids stay after the account is gone.

**Logs.** The server's log is what it prints, which Fly collects: each request's method, path (with
the ids in it), status and time; device and computer ids as they connect; counts when an account is
deleted; the reason a sign-in was refused, in the identity provider's words. No email, no IP
address, no push token, nothing that passed through the relay. Fly keeps it searchable for 7
days ([Fly's log search](https://fly.io/docs/monitoring/search-logs/), read 2026-11-30); Yardsort
ships no copy of it anywhere.

**Backups.** Neon keeps the database's history for point-in-time restore: one day on production
(the project's history retention, 86,400 seconds). After that, what was deleted is gone from it
too.

**An entitlements service**, if one is configured (`YARDSORT_ENTITLEMENTS_URL`, not set on
production), is asked with the account's server id, what is being done and the counts: never an
email (`crates/server/src/entitlements.rs`).

**An operator's service**, if one is configured (`YARDSORT_OPERATOR_TOKEN`, not set on
production), can ask which server account belongs to a login's subject at the identity provider,
and is answered the account's id and nothing else (`POST /v1/operator/account`). It makes an
account only when asked to while that person signs in to the operator's page, so a deleted account
is never made again by it. The managed service's billing uses it to tie a payment to an account.

**An export** of the account holds what the server keeps of it, apart from the push token's value
and notices on their way; the email and name are the identity provider's and are not in it
(`crates/remote-proto/src/export.rs`).

## The identity provider

ZITADEL, run by Yardsort at `auth.yardsort.sh` on Fly in Frankfurt, its database beside the
server's in the same Neon project. People are invited by the operator; nobody registers themselves
(28 §5). It holds what signing in needs: **the email, a given and a family name (ZITADEL asks for
both for every user), the password as ZITADEL hashes it, and sessions**. Its emails (a code, a
password reset) go out through **Resend**, which therefore handles the address. Deleting a Yardsort
account does not delete this user; the operator deletes it on request
([accounts runbook](../operations/accounts.md)).

**Its sessions record the IP address and the browser's user agent** of each sign-in
(`user_agent_ip`, `user_agent_header` and `user_agent_description` in production's
`projections.sessions8`, read 2026-11-30), beside when each step of it was checked.

**Deleting a user there does not erase its history.** ZITADEL keeps everything as an append-only
list of events (`eventstore.events2`), from which it rebuilds its state: its own docs say so
(`self-hosting/manage/production.mdx`). Deleting a user appends a `user.removed` event with no
content, frees its username, and deletes its rows from the tables ZITADEL answers from
(`internal/query/projection/user.go`, `reduceUserRemoved`, v4.19.5); nothing in it deletes
events. So the events that made the user, with its email and name, and its sessions' events, stay
in that database, where nothing reads them for the user any more. Erasing them would mean editing
ZITADEL's event store by hand, which ZITADEL does not support. The policy says so.

## The phone app

| Kept on the phone                                                                                                                                  | Where                                                                                           |
| -------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| For each server signed in to: its address, id and name, this device's id and name, when signed in, the account's email, and the refresh credential | SecureStore: Keychain or Keystore, this device only, readable while unlocked, never in a backup |
| Names of computers, projects, workspaces and branches, and when each was last seen, to show before it reconnects. Never a terminal's content       | The app's cache folder                                                                          |
| Which views and folds were open, and the theme                                                                                                     | The app's documents folder                                                                      |
| The last 200 diagnostic events (ids, states, codes, the kind of network), in memory, shared only when the person taps **Share**                    | Memory                                                                                          |

| Sent                                                                                                                                                                                               | To                                                                |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------- |
| The device's name, kind and platform; its push token, once notifications are allowed; notification switches; pairing, export and delete requests; the app's version and platform with each request | The server the person chose                                       |
| Terminal input, Chat messages, decisions, a picture the person picks (resized, with its file name)                                                                                                 | The person's own computer, through the server's relay, not stored |
| Signing in                                                                                                                                                                                         | The server's identity provider, in the system browser             |
| The push token, from the system, once notifications are allowed                                                                                                                                    | Apple (APNs) or Google (FCM), to deliver notifications            |
| On Android, ML Kit's diagnostics, as above                                                                                                                                                         | Google                                                            |

An export, which the person asks for, comes back to the phone with everything the server keeps of
the account, synced records included, and goes wherever they share it.

**Notifications on Android.** Firebase Messaging does not start by itself
(`firebase_messaging_auto_init_enabled` off, `apps/mobile/app.config.ts`): the app asks for a token
only once the person allows notifications, and sends a rotated one to the server only while they
are allowed.

**Permissions.** The camera, to scan the pairing code a computer shows: nothing is recorded. One
picture at a time through the system's picker, which needs no access to the library. Notifications,
once the person allows them. On Android, exactly the permissions in
[`apps/mobile/android-permissions.txt`](../../apps/mobile/android-permissions.txt), each with why.

## Billing

The managed service's billing runs apart from the server, in a private service behind
`account.yardsort.sh` (where it lives and why: [30](../design/30-open-source-and-managed.md) §3).
It keeps, per account that has ever bought: **the server's account id, the Stripe customer id, the
plan, the subscription's status, when the paid period ends and when a cancelled subscription
stops**, and the **ids and types of the Stripe events it has handled**, so none is handled twice.
It keeps no email, name, address or card. Signing in there puts the login's account id and email in a signed
cookie in the browser, valid for 12 hours, and a second cookie holds the sign-in's state for the
few minutes it takes; the email goes to Stripe once, when the person's Stripe customer is made.

Stripe keeps the rest: email, name, billing address, a VAT number if given, the payment method, and
the invoices. Invoices and payment records are kept seven years, as Dutch tax law requires (Article
52 of the AWR), also after the account is deleted. Deleting an account ends its subscription at
once, without a refund for the rest of the period, and removes the billing service's row; the
Stripe customer stays for those seven years. A refund, a dispute or an early fraud warning sends
the operator an email through Resend, naming the account and the Stripe customer.

Nothing about billing goes through the phone apps: buying and managing Pro is on the web only.

## Who else handles it

| Service                    | For                                  | What it sees                                                       | Where               |
| -------------------------- | ------------------------------------ | ------------------------------------------------------------------ | ------------------- |
| Fly.io                     | Runs the server and ZITADEL          | All traffic to them; its proxy sees IP addresses; the server's log | Frankfurt           |
| Neon                       | The server's and ZITADEL's databases | Everything in the tables above, and ZITADEL's                      | Frankfurt (AWS)     |
| Tigris                     | The journal                          | Journal entries: ids and times                                     | Fly's object store  |
| Resend                     | ZITADEL's emails; billing alerts     | The address, and the email's text                                  | United States       |
| Stripe                     | Payments for Pro, invoices           | Email, name, billing address, VAT number, payment method, invoices | Ireland, and the US |
| Apple (APNs), Google (FCM) | Notifications                        | The push token, the server's fixed words, a notice id              | Their own           |
| Google (ML Kit), Android   | Scanning the pairing code            | Device and app details, a per-installation id, performance metrics | Google's own        |
| Cloudflare                 | DNS only, not proxied                | Lookups of the names, no traffic                                   | —                   |

None of them receives anything for its own purposes from Yardsort, and nothing is sold. ML Kit's
metrics are Google's own use, for its API's performance and misuse; Google's terms ask the app to
tell people so.

## The website

`yardsort.sh` is served by Vercel and reports to PostHog's EU cloud
(`website/src/instrumentation-client.ts`): nothing until the visitor answers the cookie banner,
cookies, pageviews, clicks and session replay after **Accept**, cookieless pageviews after
**Decline** ([the website's README](../../website/README.md)). The apps send nothing to PostHog.

## A server of your own

Someone who runs their own server ([self-host](../../crates/server/self-host/README.md)) keeps all
of the server's and the identity provider's part themselves; the phone app keeps and sends the
same, to their server instead.
