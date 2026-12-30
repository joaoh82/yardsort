# Remote, R7: the managed launch

**Status:** planned on 2026-11-16. The owner took every lean in §3 on 2026-11-18, and asked for a
computer with no screen to do what the clients do. Slice 1, exporting an account, built on
2026-11-17 (§9). Slice 2, deleting an account, built the same day (§10), and on a computer with no
screen on 2026-11-18. Slice 4, entitlements and metering, built the same day (§11). Slices 1, 2
and 4 merged, and `main` deployed to staging on 2026-11-18: its usage counters checked there. The
owner chose to skip deleting an account on staging, which would be theirs; deletion's proof is the
local tests and smoke tests. Slice 3, a restore that cannot resurrect, built on 2026-11-19 (§12):
its tests pass on both stores, and the restore drill passed on staging on 2026-11-22. Slice 6,
load and isolation, built the same day (§13): the isolation test in CI on both stores, and the load
test within the proposal's budgets on this computer and on staging. Slice 5's rollback,
built the same day (§14), and its drill passed on staging. Production set up on 2026-11-23,
like staging on two Machines, with ZITADEL on Fly (§14), first deployed the same day; its rollback
and restore drills passed on 2026-11-28. Slice 11, an admin console for the service's operator,
added on 2026-11-29 at the owner's request, with question 12, whose lean the owner took;
organizations and teams go to R8 (§8). Slice 7, the runbooks, written the same day (§15), with
`yardsort-server delete-account`. Slice 8, the stores, started the same day (§16), with question 4's
lean taken: Android's release builds to Play with their permissions held to a list, and what the
service keeps written down for the stores' forms and a draft privacy policy.

This is the plan for the last phase of the proposal ([25](Yardsort-Remote-Mobile-Sync-Spec-2026-10-21.md)
§13): what it has to show, what it starts from, the decisions it needs, and the slices in the order
they can be built. Like [42](42-remote-r6.md) for R6, it becomes the record of the slices as they
are built. R0 to R6 are done ([26](26-remote-r0-r1.md) §8).

R7 differs from the phases before it: most of what it needs is the owner's to choose or provide,
not code. Production accounts, paid plans, prices and quotas, a payment provider, store listings
and submissions, terms and a privacy policy, and counsel's reading of the licenses are all the
owner's (proposal §16, "owner-authorized only"). So the slices are in two groups: those that can be
built and proved on staging now, and those that wait on a decision in §3.

## 1 · What the phase has to show

**The gate** (proposal §13):

- **a backup restore drill**: a database restored from a backup, and nothing it brings back
  reopens what was closed after it was taken: no revoked device signs in again, no deleted account
  comes back;
- **load and isolation tests**: the relay and sync at a known load, within the proposal's budgets
  (§14), and no route answering one account with another's records;
- **a deployment rollback**: production put back on the release before, on request, in minutes;
- **the store distribution gates**: the phone app published on the App Store and Google Play, with
  what the stores require of an app with accounts.

In R7, a person can:

- sign up for the managed service, or be invited to it, and see what their plan allows;
- export everything the server holds of their account, as a file they keep;
- delete their account, from the desktop, the phone or a web page, and have every device signed
  out and every record gone;
- install the phone app from the App Store or Google Play;
- see whether the managed service is up, and what is being done when it is not, at
  `status.yardsort.sh`, from outside the service, linked from the app and the phone when they
  cannot reach it;
- keep everything local working, whatever happens to their account or their payment.

**Not in R7**: teams and shared accounts, moving an account to another server (export is one half
of it; import is later), end-to-end encryption of synced records ([42](42-remote-r6.md) §8), and
buying from inside the phone app (§3, question 4).

## 2 · Where it starts

Checked against `main` at `c6958a1` on 2026-11-16.

**The server** (`crates/server`, AGPL-3.0): accounts by identity-provider subject and never an
email (`migrations/0001_accounts_and_devices.sql`), devices and their hashed credentials, hosts and
grants, the relay with routing across Machines (`fly-replay`, [28](28-remote-infrastructure.md) §6),
push routes to APNs and FCM (`push.rs`), notices, and sync's records, change log and markers
(`0010_sync.sql`). Ten migrations, run as it starts. Every per-account table cascades from
`accounts`, and every query filters by account ([42](42-remote-r6.md) §2).

- **Limits it has**: 50 devices an account (`MAX_DEVICES_PER_ACCOUNT`), devices per host on the
  relay, queued frames, pending tickets, the body limits (16 KiB, 256 KiB for sync), and rate gates
  shared across instances (`0004_rate_limits.sql`).
- **The one operator command**: `yardsort-server revoke-account --subject …`, which signs every
  device of one account out and signals every instance (`main.rs`). There is no route for a person
  to export or delete their account, and nothing meters use.
- **Backups**: staging's database is Neon's free plan; production's is planned as Fly Managed
  Postgres ([28](28-remote-infrastructure.md) §2). Neither has been restored, and nothing outside
  the database records what was revoked or deleted, so a restore would bring both back.

**Where it runs**: staging, one Machine in `fra`, ZITADEL Cloud's free instance, deployed from
Actions on request ([28](28-remote-infrastructure.md) §5). Production is an empty Fly app
(`yardsort-remote`) and a planned ZITADEL of its own on Fly (no Pro, since 2026-11-19); its Fly
config and its protected GitHub environment come with it. There is no rollback in the deploy workflow beyond Fly's own
release history.

**The managed service's own code** does not exist. [30](30-open-source-and-managed.md) settles how
it will: the public server runs unmodified, and anything only the managed service has (billing,
plans, the support console, abuse rules) is a private program, `yardsort-cloud`, behind an
interface documented here; with it unset, the server allows everything up to its own limits, as a
self-hosted one does (30 §4).

**The phone app** (`apps/mobile`, MPL-2.0): internal TestFlight builds by a workflow, signed by
hand ([31](31-remote-r3.md) §1); Android in an emulator only, with generated permissions still to
block before any store build (31 §16). No store listing, privacy label or data safety form, and no
account deletion in the app.

**Local operation** is account-free and stays so: a billing failure or a deleted account never
stops a local agent or deletes local work (proposal §9, §12).

## 3 · Decisions

**Settled before this plan**, kept as they are: the public server runs unmodified in production
and the private parts live in `yardsort-cloud` (30 §1, §3); entitlements are checked on the server,
never trusted from a client, and a lapse never deletes local work, ends a local agent or blocks an
export (proposal §12, 30 §4); store submission, paid services and production deployment each need
the owner's own go-ahead (proposal §15).

**Settled by the owner on 2026-11-18**: every lean below was taken. For question 6's bucket the
owner chose Fly's own object store, Tigris: on 2026-11-19 `yardsort-journal-staging` was made for
staging with `fly storage create`, which put its credentials straight into the app's Fly secrets
(`AWS_*`, `BUCKET_NAME`); production gets its own with production. For question 1, the owner chose
on 2026-11-19 not to buy ZITADEL Pro (US$100 a month): production runs ZITADEL itself on Fly, at
`auth.yardsort.sh` from its first day ([28](28-remote-infrastructure.md) §1, §3, §5). Question
12, added with slice 11 on 2026-11-29, was settled the same day: its lean was taken.

1. **When production starts, and ZITADEL Pro with it** (28 §7; no Pro, settled 2026-11-19).
   Lean: at slice 5, for an invited beta, before billing exists. Not chosen: at launch only,
   which leaves the drills on staging alone.
2. **Who can sign up** (28 §7). Lean: invited only until billing works; then sign-up open, with
   ZITADEL's self-registration and email verification. Not chosen: open from the start, which
   needs abuse rules first.
3. **Plans, quotas and the payment provider.** The proposal chooses none (§12) and says to measure
   first. Lean: slice 4 meters relay traffic, streams, sync storage and active devices on staging
   and the beta; the owner sets plans from that, and the provider is one with hosted checkout and
   webhooks to `yardsort-cloud`. The server never holds payment data or prices.
4. **Buying in the phone app** (the lean taken 2026-11-29). Lean: no. The phone app shows no prices and sells nothing; plans
   are bought on the web. Store rules on linking out to a purchase change and differ by country;
   read them, with counsel, before the app says anything about payment.
5. **Confirming a deletion.** Lean: a sign-in completed within the last five minutes on the device
   that asks, with the provider asked to sign in again (`prompt=login`), then a typed confirmation.
   Not chosen: a confirmation alone, which anyone holding an unlocked phone could give.
6. **Where the record of revocations and deletions lives**, so a restore cannot undo them (slice
   3). Lean: an object-store bucket in the same Fly organization, append only, written as each one
   happens and read by `yardsort-server reconcile` after a restore. Not chosen: a second database,
   which is backed up and restored the same way.
7. **When the entitlements service cannot be reached** (30 §4). Lean: what was allowed stays
   allowed for a grace period of 24 hours, and only new things wait.
8. **What an export holds.** Lean: everything the server keeps of the account that a person put
   there or that names them: the account's own row, devices (names, kinds, when signed in, never a
   credential), hosts, grants, push routes (platform only, never the token), and every live synced
   record with its body. Not tombstones or markers, which hold no content, and not the change log.
9. **Terms, a privacy policy and counsel.** The owner's, with counsel: the terms of the managed
   service, the privacy policy the stores link to, and the license questions 30 and 27 left for
   R7 (ZITADEL inside a paid product, and the server's AGPL). The plan's part is to say exactly what
   data exists and where, for those documents (slice 8): written 2026-11-29 in
   [`docs/privacy/`](../privacy/data.md), with the stores' answers and a draft policy for counsel
   (§16). The owner approved the policy on 2026-12-17 as the operator, Nurt Tech, without counsel:
   [`docs/privacy/policy.md`](../privacy/policy.md), published at `yardsort.sh/privacy/`. Open:
   ZITADEL keeps a deleted user's email, name and sign-in addresses in its event store, which
   the GDPR's right to erasure may not accept; the operator's postal address; and the providers'
   data processing terms, accepted in each one's console. The license questions are still the
   owner's and counsel's. The terms of service: a draft for counsel written 2026-12-26 in
   [`docs/legal/terms.md`](../legal/terms.md), not in effect, with its open points marked; it
   names no prices or limits, which live in `yardsort-cloud`. Billing will also need the privacy
   policy to name Stripe and the billing records before Pro goes on sale.
10. **Backup retention and the restore point** of production's database, and whether logs are kept
    and for how long. Lean: the provider's default point-in-time window, written down in the
    runbook, and request logs kept seven days.
11. **Where the status page runs** (slice 10). It has to stay up when what it reports on is down,
    so not on Fly beside the server, and not on the website's Vercel project, which cannot check
    anything by itself. Lean: a hosted status service, with checks from outside, incidents the
    owner posts, and subscriptions by email, at `status.yardsort.sh` by a CNAME on Cloudflare.
    Not chosen: a page built by GitHub Actions on a schedule, which is free but checks every few
    minutes at best and goes down with GitHub.
12. **How the admin console reaches the server** (slice 11; the lean taken 2026-11-29). Lean: operator
    routes on the server, `/v1/admin/…`, answering only a sign-in that carries an operator role
    from the identity provider, given to the owner alone at first; the console in `yardsort-cloud`
    calls them, and a self-hoster can call them with `yardsort-server` too. Not chosen: the console
    reading the database itself, which would skip the journal and the server's own checks.

## 4 · Slices

| #   | Slice                                    | What it adds                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             | Waits on                    | Its proof                                                                                                                                                                                                                                       |
| --- | ---------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | Exporting an account                     | `GET /v1/account/export`, paged, for a phone or a computer the person signed in; on a headless host, `yardsort-host account export` behind the operator's guard. **Export my account's data…** in Settings → Remote, and in the phone's Settings, saved or shared as a JSON file, with what it holds said before it is made                                                                                                                                                                              | Question 8's lean           | The server's tests on both stores: everything of the account in it, nothing of another account, no credential or push token; a smoke test on the stand-in exporting from each client                                                            |
| 2   | Deleting an account                      | `POST /v1/account/delete` after a fresh sign-in: the account's rows cascade, every instance closes its links and drops its devices, push routes go, sync's records and markers go. **Delete my account…** on the desktop and the phone, saying what goes and what stays (everything local); a page on the website for the stores. Every client told, kept working                                                                                                                                        | Question 5's lean           | Tests that every per-account table is empty after it and another account untouched; a smoke test with a host, a phone and a computer signed in, each told, the host's agents running throughout                                                 |
| 3   | A restore that cannot resurrect          | Each revocation and deletion appended to a journal outside the database as it happens; `yardsort-server reconcile` replays it after a restore, and refuses to serve until it has. The runbook's restore section                                                                                                                                                                                                                                                                                          | Question 6                  | **The restore drill** on staging: a branch of its database from before a revoke and a deletion, restored, reconciled; the device stays out and the account stays gone                                                                           |
| 4   | Entitlements and metering                | The seam of 30 §4: `YARDSORT_ENTITLEMENTS_URL`, asked before a device past the plan, a relay stream, sync storage; cached; unset allows everything. Per-account daily counters of relay bytes, peak streams, sync bytes and active devices, and `yardsort-server usage`. A stand-in entitlements service for tests                                                                                                                                                                                       | Question 7's lean           | Tests of allow, refuse, cache and an unreachable service, and that no refusal ever blocks reading, revoking, exporting or deleting; counters checked against a known load                                                                       |
| 5   | Production, and rollback                 | `crates/server/fly/production.toml`, a `production` GitHub environment with a reviewer that deploys from `main` only, two Machines with `fly-replay` (28 §1); the deploy workflow's **rollback** input, putting back a release by its image; health checks and an uptime check                                                                                                                                                                                                                           | Questions 1 and 10          | **The rollback drill**, on staging then production: deploy, roll back, every device and host back within a minute                                                                                                                               |
| 6   | Load and isolation                       | A load tool (`crates/server/examples/load.rs`) driving hosts and devices through the relay and sync at a set rate, reporting the proposal's budgets; a test that walks every route and asks it with another account's ids                                                                                                                                                                                                                                                                                | Slice 5 for production      | **The load test** on staging, with the owner's go-ahead, within §14's budgets; **the isolation test** in CI on both stores                                                                                                                      |
| 7   | Runbooks                                 | `docs/operations/`: deploying, rolling back, restoring and reconciling, revoking or deleting an account for someone, what to look at first in an incident. Internal detail stays in `yardsort-cloud` (30 §3)                                                                                                                                                                                                                                                                                             | Slices 3 and 5              | Each drill run by following its runbook, by someone who did not write it                                                                                                                                                                        |
| 8   | The stores                               | Release builds for both stores from the workflows; Android's extra permissions blocked; the privacy label and data safety form, written from a list of exactly what each part keeps; deletion in the app and on the web (slice 2); an accessibility pass; store assets                                                                                                                                                                                                                                   | Questions 4 and 9           | **The store gates**: both apps accepted, after the owner submits them                                                                                                                                                                           |
| 9   | Sign-up and billing, in `yardsort-cloud` | Invitations, then sign-up; plans and their quotas; the payment provider's hosted checkout and webhooks; the grace period. All private, answering slice 4's interface                                                                                                                                                                                                                                                                                                                                     | Questions 2, 3 and 9        | A paid plan on the beta changes what slice 4 allows, and a lapsed one changes nothing local                                                                                                                                                     |
| 10  | The status page                          | `status.yardsort.sh` on the service question 11 chooses: checks from outside of `remote.yardsort.sh`'s `/health`, its relay's WebSocket handshake and `auth.yardsort.sh`'s sign-in page, and incidents posted by the owner. The server's `YARDSORT_STATUS_URL`, given in `GET /v1/server` and remembered by each client, so a self-hoster names their own or none; the desktop and the phone link to it when they cannot reach the server. The incident runbook (slice 7) starts there                   | Question 11, slice 5        | Staging's own checks first: a stopped Machine shown down on the page within the check interval and up again after, the page answering throughout; a client cut off naming the remembered page                                                   |
| 11  | The admin console, in `yardsort-cloud`   | A page for the service's operator: invitations and who signed up; each account with its devices, hosts, plan and usage, found by email at the identity provider; revoking a device or deleting an account for someone, through slice 2's and the journal's paths; and charts of slice 4's counters over every account, by day: active accounts and devices, peak connections, relay and sync bytes. Counts only, never what passed through or what synced. Every action it takes logged with who took it | Question 12, slices 4 and 9 | On staging: an invitation sent and accepted, a device revoked and an account deleted from the console, each journaled and each refused to an account without the operator's role; the charts matching `yardsort-server usage` for the same days |

Slices 1, 2, 4 and 6's isolation test can start now, on the stand-in and staging, and each is
useful to a self-hoster too. Slice 3 waits only on where its journal lives. Slice 5 starts
production, and everything that runs there waits on it. Slices 9 and 11 are the only ones
outside this repository, and slice 10's page is the only part that runs on a service of its own.

Each slice brings its tests, failing without it, its guide, its status lines here, in 26 and in
05, and a smoke test; those that touch the server also a staging run, with the owner's go-ahead
for each deploy.

## 5 · What the gate needs

- **Backup restore drill**: slice 3, on staging, then once on production before launch.
- **Load and isolation tests**: slice 6, the load test on staging with the owner's go-ahead and the
  isolation test in CI.
- **Deployment rollback**: slice 5's drill, on staging and on production.
- **Before sign-up opens**, though not part of the proposal's gate: slice 10's status page
  (28 §2 puts it before the public beta), and slice 11's admin console, since invitations and
  sign-ups are managed there.
- **Store distribution gates**: slice 8, and the owner's submissions; slice 2, since both stores
  require deletion of an account from the app or the web.

## 6 · What only the owner can provide

| What                                                                                  | For           |
| ------------------------------------------------------------------------------------- | ------------- |
| The answers to §3                                                                     | Every slice   |
| Go-ahead for ZITADEL on Fly at `auth.yardsort.sh`, production's database and Machines | Slice 5       |
| The journal's bucket, and its credentials straight into Fly                           | Slice 3       |
| Go-ahead for each staging and production deploy, and the load test                    | Slices 1 to 6 |
| Store accounts' listings, submissions and review answers                              | Slice 8       |
| Terms, privacy policy and counsel's reading                                           | Slices 8, 9   |
| The payment provider's account, plans and prices                                      | Slice 9       |
| The status service's account, and the `status` record on Cloudflare                   | Slice 10      |
| Who besides the owner gets the operator role                                          | Slice 11      |

**Not needed** for slices 1, 2, 4 and 6's isolation test: no new service, secret or paid plan.

## 7 · Risks

- **A deletion that misses a table.** A later migration could add a per-account table without the
  cascade. A test lists every table with an `account` column and fails when one does not cascade
  from `accounts` or is not named in the deletion.
- **A restore before reconciling.** A restored server that serves before replaying the journal
  lets a revoked device back for minutes. `reconcile` marks the database as reconciled; a server
  that finds the journal newer than its last reconcile refuses to serve until it has.
- **An entitlements refusal that strands someone.** Every refusal is for something new; reading,
  revoking, exporting and deleting are never asked about, and the clients say which plan limit it
  was, not "error".
- **Store rules.** They change, and differ by country, in particular on payment links; question 4
  keeps payment out of the app until they are read.
- **The export as a leak.** It holds every synced note and workspace name. It is made only for a
  device the person signed in, said before it is made, never logged, and never includes a
  credential or a push token.
- **Cost.** Production is about US$31–34 a month before relay traffic, built like staging on two
  Machines, with ZITADEL run on Fly rather than Pro (28 §3); slice 4's counters say what traffic
  costs before plans are priced.

## 8 · Later, not in R7

- Importing an export into another server, so an account can move (proposal §10.2).
- Organizations and teams, shared projects, and an admin for them: **R8**, after the launch. An
  account is one person today, and nothing the server keeps groups accounts. Slice 11's console
  is where an organization's admin would start.
- End-to-end encryption of synced records.
- Buying a plan inside the phone app.
- Published uptime targets, and credits when they are missed. The status page itself is slice 10.

## 9 · Slice 1, exporting an account

Built on 2026-11-17, on question 8's lean, which the owner took on 2026-11-18.

**The server.** `GET /v1/account/export` (`remote_proto::export`), listed as `account.export` in
`GET /v1/server`'s capabilities, for any device the account has signed in, phone, computer or host,
and for its own account only: every read is by the caller's account, never by an id a request
names. The first page carries the account: its issuer, subject and when it was made; its devices,
signed out ones included, as `GET /v1/devices` shows them; its hosts, as `GET /v1/hosts`; every
grant, as the grant pages show them, whatever became of it; its push routes, by device and
platform with when each was saved, never the token; and its notification settings. Every page
carries synced records by id, those with a body only, a revoked note's included with its flag:
tombstones, pruned markers and the change log stay out, as do notices on their way to a phone,
which name runs and workspaces by id and lapse within days. A page holds at most 200 records and
about 512 KiB of their bodies, at least one, since a page of 200 at the 16 KiB a record may hold
would be over the phone client's 1 MiB answer. Pages are under the per-device `sync` limit. Three
store methods, `account_row`, `push_routes` and `exported_records`, and `GrantFilter::All`, on both
stores; the memory store now keeps when each account was made, and when each push token was saved.

**The clients.** Each puts the pages together as one `AccountExport`, the format 1 file, with the
server's id and name and when it was made, and checks that each page moves on. A page the
server refuses as asked too often, its limit shared with sync, is asked for again after a wait
that doubles each time, six times at most, and the pages before it are kept.

- The desktop: **Settings → Remote → Your account → Export my account's data…** says what the file
  holds; **Choose where to save…** opens the system's save dialog (the new `dialog:allow-save`
  capability), and only then is the server asked (`remote_export`). It is offered while this
  computer is signed in.
- The phone: **Settings → Your account → Export my account's data**, a screen saying what the file
  holds, and **Export**. On iOS the share sheet, from a copy in the cache folder deleted once it
  closes; on Android a folder the person picks. No new native module.
- A computer with no screen: `yardsort-host account export [--out FILE] [--yes]`, behind the guard
  as `pair` is, since the file holds every synced note. It says what the file holds and asks; an
  existing file is kept.

The desktop and the host write through `remote_host::export::save`: beside its place, then put
there whole, readable by its owner only: mode 600 on Unix, and on Windows a protected access
list with one entry, this user's, set before anything is written, so a folder others may read
gives the file nothing. A server too old to export answers `not_found`, which each
client words as the server not exporting yet.

**Proof.** The store test (`tests/records.rs`), on memory and PostgreSQL: one account's row, push
routes, grants and records, by id and a page at a time, a revoked note in and a deleted workspace
out, nothing of another account's. The HTTP tests (`tests/export.rs`), on both: an account of 251
records over two pages, the first with the account and the second without; no credential and no
push token in either; the host may export too; another account's records never; a signed-out
device and a request without one refused; a page of large notes kept under the byte bound. The
desktop's, the phone's and the TypeScript client's own tests, and `remote_host::export`'s: whole,
kept unless replacing, and mode 600. The smoke test `account-export`: one account on the real
window, a computer with no screen and a pretend phone against the stand-in; the host's export
refused from a shell that is not a terminal and saved from one; the window's section read, then the command
the save dialog's answer goes to asked with a place, since a page cannot answer that dialog; the phone's every page; each file with the
account, both computers and a synced note, readable by its owner only, and none of the sign-ins
those computers keep.

## 10 · Slice 2, deleting an account

Built on 2026-11-17, on question 5's lean, which the owner took on 2026-11-18.

**Confirming.** A sign-in started with `purpose=confirm` (`remote_proto::account::LoginPurpose`)
sends the browser to the provider with `prompt=login` and `max_age=0`, so the person signs in
there and then, whatever session the browser has. Its ID token must carry `auth_time` within the
last five minutes (`FRESH_SIGN_IN_MS`), or the browser goes back with an error and no code. It
makes no account: a person with none here gets an error too. Its handoff is marked `confirm`, lapses
five minutes after that sign-in, and is good for a deletion only: `POST /v1/token` refuses it, and a
deletion refuses an ordinary sign-in's. Clients ask for the typed confirmation, `delete`, before
they start that sign-in, so the code comes back to a deletion that goes at once.

**The server.** `POST /v1/account/delete {code, verifier}` (`remote_proto::delete`), listed as
`account.delete`, with the caller's access: the code is taken in the same step it is read, a wrong
verifier spends it, and it has to be the caller's own account (`forbidden` otherwise, and nothing
goes). It answers how many devices, hosts and synced records went. In one transaction, with the
account's row locked: the hashes of its devices' access and refresh credentials go into
`deleted_credentials` with when each would have lapsed, linked to nothing, then the row is deleted
and everything else cascades. Then every instance rechecks its links, so the account's relay
sockets close at once. A device that asks afterwards, with access or a refresh credential, is told
`unauthenticated` with the new `reason: accountDeleted` (`remote_proto::ErrorReason`, absent from
an older server, read as `unknown` from a newer one), and words saying nothing on it was deleted.
Migration 0011 adds the `confirm` columns and `deleted_credentials`. Two store methods,
`find_account` and `delete_account`, and `deleted_credential`, on both stores. The log says that
an account was deleted, with its counts and nothing that names it.

**The web page**, for the stores and for a person with no device to hand: `/account/delete` on the
server itself (`crates/server/src/delete_page.rs`). It says what goes and what stays; **Sign in
again to delete** keeps a verifier in a `HttpOnly`, `SameSite=Lax` cookie scoped to those pages and
starts a confirming sign-in back to `/account/delete/confirm`, which asks for `delete` typed, and
the form deletes the account signed in as. A post from another site carries neither the cookie nor
this server's `Origin`, and deletes nothing. The pages load nothing and run no script. The website
has a guide page for the stores' links, [Deleting your account](../guide/delete-account.md).

**The clients.** Each says what goes and what stays, takes `delete` typed, then the browser:

- The desktop: **Settings → Remote → Your account → Delete my account…**
  (`remote_delete_account`, `remote_host::delete`), waiting for the browser until **Cancel**. It
  then forgets the account here: the link, the row and the kept sign-in, and nothing remembered
  for signing in again, since the host is gone too.
- The phone: **Settings → Your account → Delete my account**, a screen of its own. The profile goes
  from the phone, and the notice says so. A confirmation the server refuses does not sign the
  phone out.
- A computer with no screen: `yardsort-host account delete`, added on 2026-11-18, since the owner
  wants it to do what the clients do. Behind the operator's guard, like `pair`, and refused to the
  dashboard's commands. It says what goes and what stays, takes `delete` typed, and prints the
  confirming sign-in's address; the browser's return comes by a forwarded port or is pasted, as
  `sign-in`'s does. The running host holds the sign-in, its verifier included, and deletes
  (`crates/host/src/serve.rs`, over the control socket's `accountDelete` and `pasted`); the
  command holds nothing.

Every client words `accountDeleted` as its account having been deleted, not as being signed out:
the desktop's and the host's link line, and the phone's notice. Local work is never touched.

**Proof.** The store tests (`tests/records.rs`), on both stores: a confirming sign-in and handoff
kept as such, `find_account` making nothing; an account with a phone, a push route, a host, a
grant, an offer, a link place, preferences and synced records deleted, nothing of it readable
afterwards, its credentials' hashes kept until each would have lapsed, and another account's
holdings the same before and after. The HTTP tests (`tests/delete.rs`), on both: deleted from a
phone after the provider was asked to sign in again; the phone, the host and a computer each told
why, by access and by refresh; another account untouched; signing in again starts empty. Refused:
an ordinary sign-in's code, a confirming code at `/v1/token`, a sign-in again as someone else, a
wrong verifier (which spends the code), a stale or missing `auth_time`, a person with no account,
a malformed request and one with no access. The page deletes in the browser that started it and
not from another, another site, or with the confirmation mistyped. And on PostgreSQL, every table
holding anything of an account cascades from it, and no row naming the account, its devices or its
hosts is left in any table after a deletion. The desktop's, the phone's and both clients' own
tests. The smoke test `account-delete`: the window, a computer with no screen running a shell and
a pretend phone on one account against the stand-in; deleted from the window through the browser;
the computer with no screen and the phone each told; the shell still running; and signing in
again finding an empty account.

## 11 · Slice 4, entitlements and metering

Built on 2026-11-17, on question 7's lean, which the owner took on 2026-11-18: 24 hours of grace.

**The seam** (`crates/server/src/entitlements.rs`, 30 §4). With `YARDSORT_ENTITLEMENTS_URL` unset,
everything is allowed up to the server's own limits, as a self-hosted server runs. Set, the server
`POST`s `{account, action, counts}` there: the server's own account id, never the provider's
subject, one of `device`, `stream` or `sync`, and only that action's count (devices signed in,
connections open through the instance, synced bytes stored with the push's). No name, email
address or credential; `YARDSORT_ENTITLEMENTS_TOKEN` (or `_FILE`) goes as a bearer token. The
address must be HTTPS or loopback HTTP. The answer is `{"allowed": true}` or `{"allowed": false,
"message": …}`, the message cleaned of control characters and cut at 300. Each answer is kept for
a minute (`KEEP_ANSWER_MS`) per account and action, so a burst asks once: a bound, as the device
limit is, not an exact quota.

**Unreachable**, or no answer within three seconds, or not a 2xx: what that account and action
were allowed in the last day (`GRACE_MS`) stays allowed, and anything else gets `internal`,
retryable, "cannot check this account's plan right now". That outcome is kept for the same minute,
so a service that is down is not asked at every request. A refusal is never overridden by an
earlier yes. The memory of yeses is each instance's, in memory: an instance started during an
outage knows of none. Kept answers are dropped past the grace period once there are 100 000.

**Where it is asked**, and only there:

- `POST /v1/token` signing a device in, after the 50-device limit: refused, `forbidden` with the
  new `reason: planLimit` (`remote_proto::ErrorReason`). The code is spent, as any refusal there
  spends it.
- `POST /v1/relay/tickets` for a device, on the instance that holds the host's link: the same. A
  host's own link is never asked about.
- `POST /v1/sync/push` with a put in it. A revoke or a delete is never asked about. Ops apply in
  order, so a refusal applies what comes before the first put and stops there, answering the
  results so far and the new `PushReply::held` with why. The host (`remote_host::sync`) settles
  those, still pulls, keeps the rest queued, and ends the pass with the held message as its
  problem, so it tries again with the failed-pass backoff rather than at once. An older host reads
  the short answer as the rest waiting, which it is. An older server never sends `held`.

Reading, revoking a device or a grant, removing a host, exporting and deleting ask nothing. A
device already signed in keeps working whatever the plan says.

**Metering** (`crates/server/src/usage.rs`). Each instance counts per account and UTC day, in
memory: the bytes the relay carried either way (frames' payloads), the most device connections
open at once through it, the bytes of synced bodies pushed, and which devices authenticated. Every
minute, and once more when the server stops after its sockets close, it adds them to the records
in one step (`Records::add_usage`): bytes added, the peak kept if higher, each device counted once
a day. What fails to go is put back for the next. Migration 0012 adds `usage_days` and
`usage_devices`, both cascading from the account; device ids are kept only for that day and the
next, the day's row keeping the count, and a day's row for 400 days. An account deleted since adds
nothing. The peak is per instance, so on several instances it is the most through one.
`yardsort-server usage [--from DATE] [--to DATE]` prints the rows, the last seven days unless told,
by account id; it needs only `DATABASE_URL`. The account's export now carries its days
(`ExportedAccount::usage`), and every client's list of what an export holds says so.

**For slice 9** (2026-12-24): the entitlements service is asked about the server's account id,
but a billing page knows a person only by their login. `POST /v1/operator/account`, on when
`YARDSORT_OPERATOR_TOKEN` is set, answers the account id for a subject at the server's identity
provider (`tests/operator.rs`). It makes the account only with `create`, for a person signing in to
the operator's page right now, so a webhook arriving after a deletion finds nothing and makes
nothing. Its own rate limit, 600 a minute an address, keeps a billing service's bursts off the
sign-in limit. Slice 9 itself is being
designed in `yardsort-cloud`: Stripe, a Free and a Pro plan, sign-up open once Free's limits are
enforced.

**Staging asks it** (2026-12-26): `yardsort-cloud` runs on staging as its own Fly app, and
staging's server sets `YARDSORT_ENTITLEMENTS_URL` to it (`crates/server/fly/staging.toml`), with
`YARDSORT_ENTITLEMENTS_TOKEN` and `YARDSORT_OPERATOR_TOKEN` as Fly secrets. So staging enforces the
Free plan's limits from then on, and its account page signs people in against staging's ZITADEL.
Production is unchanged.

**Staging proof** (2026-12-28 to 2026-12-30), by the owner with a phone and a browser: on Free, a
new device's `POST /v1/token` was refused (403) after the server asked the service; after paying
in Stripe's sandbox the same sign-in was let in once the cached answer expired; cancelling kept
the paid plan until the period's end. The account page found the existing account through
`POST /v1/operator/account` without making a second one. Self-registration and the drop back at
the period's end are not proved yet; the detail is in `yardsort-cloud`'s design 01.

**Deleting ends billing** (2026-12-30): deleting an account must end a paid subscription, but the
server never told the billing service. It now answers `GET /v1/operator/deleted?after=<cursor>`
with the accounts deleted since, read from the journal's rows, which are never removed, so a
deletion made any way (app, web, `yardsort-server delete-account`) is told and none is missed. A
pull, not a push: a billing service that was down catches up. Rows under a minute old wait, so one
another instance is still writing is not passed over (`tests/operator.rs`). `yardsort-cloud` polls
it and cancels the subscription at once.

**What it does not do yet.** Nothing reads the counters but the command and the export: slice 9's
service decides from its own view, and asks for the counts the server sends. No client shows a
plan, a quota or usage; each shows the refusal's words where it happens. The desktop's, the
phone's and the host's own handling of `planLimit` is their existing showing of a server's message;
the TypeScript client has a `planLimit` getter.

**Proof.** `tests/entitlements.rs`: an answer kept a minute per account and action, then asked
again; what is asked, with the token, and nothing else; a day's grace while the service is down,
and nothing new allowed; a refusal not undone by an outage; a port nothing listens on treated as
down. On both stores over HTTP: a device the plan has no room for not signed in, in the plan's
words, the first one still working; a push stopping at its first put with `held`, the ops before
it applied, a revoke and a delete going through and asking nothing; and with every action
refused, listing devices, pulling, exporting, revoking a device and deleting the account all
working and asking nothing. `tests/relay.rs`: a known load counted to the byte, the peak and both
devices, added to the records; another account's phone refused a connection in the plan's words,
and a host's link never asked about. `tests/records.rs` on both stores: days added up, peaks kept,
each device once, another account's device not counted, deleted with the account, pruned past
retention; and an account's stored sync bytes. `tests/command.rs`: `usage` between two dates, by
account id, and its wrong dates refused. `tests/export.rs`: the day's usage in an export. The
config's, the meter's and the dates' own tests. `remote-host`'s: a push held back keeps the note
queued, still pulls, and goes up once there is room. The smoke test `plan-limits`: the stand-in
server asking a stand-in service whose answers change as it runs; a computer with no screen's note
held back in the plan's words while it stays linked; a phone refused a connection, then let in once
the plan has room, and the note going up; a new phone refused signing in while the paired one still
connects; and every question carrying the token and naming nobody.

## 12 · Slice 3, a restore that cannot resurrect

Built on 2026-11-19, on question 6's answer: a bucket in Tigris, Fly's object store.

**What is journaled** (`crates/server/src/journal.rs`). Everything that closes something: a device
revoked, by its person, by the operator's `revoke-account`, or because a copy of its refresh
credential was presented; a grant revoked; a host removed, with the grants it revokes; an account
deleted. Each is an entry of ids and a time and nothing else: `{"v":1,"at":…,"what":
"devicesRevoked","account":…,"devices":[…],"reason":"byOwner"}`, `grantRevoked`, `hostRemoved`,
`accountDeleted`. No name, no subject, no email. A revocation of something already revoked writes
nothing. Its key sorts by time: `journal/<ms, 16 digits>-<uuid>.json`.

**How an entry travels.** The store writes it in the same transaction as what it records, as a row
of `journal` (migration 0014), not yet written out. Every instance sends waiting rows to the
journal every five seconds and marks them written; `revoke-account` sends its own at once when
the journal is configured where it runs. A row
is never deleted: the keys the records hold are how a restored database is told apart from a
current one. The one window: a database lost within seconds of a revocation, before any instance
sent it, loses that entry with it. Nothing is overwritten in the journal: a `PUT` carries
`If-None-Match: *`, and a key is never made twice.

**Finding a restored database.** Each instance asks the journal for its keys from an hour before
the latest key its records hold (instances' clocks differ a little), before it serves anything,
every five minutes after, and whenever another says it reconciled (`Signal::Journal`, a new
signal an older instance ignores). A key the records do not hold means they were restored: from
then on every request, `/health` included, gets 503 with `Retry-After: 60` and a retryable error
saying the records are being brought up to date after a restore. No protocol change: the clients
already show a server's message and try again. A journal that cannot be asked leaves the instance
as it was, with a warning: an outage of the bucket never takes the service down. With no journal
configured, the server says at start that a restore can bring back what was closed, and the rows
wait in the records for one.

**`yardsort-server reconcile`.** With `DATABASE_URL` and the journal's settings: sends what the
records hold that the journal lacks, then replays, in key order, every entry the records do not
hold, each in one transaction with noting its key, so a second run, or one after an interrupted
run, replays only what is left. A replay closes what is still open and writes no entry of its
own; a deleted account's credentials are kept as `deleted_credentials` again, so its devices are
told why they are signed out. It prints what it did again, then signals the running servers,
which check at once and serve, and close the live sockets of the devices it revoked. An entry a
newer server wrote is left, named, and the command fails: the records stay behind until that
server's `reconcile` runs.

**Where it lives.** `YARDSORT_JOURNAL_DIR`, a directory, for a self-hoster whose database backups
are kept apart from it; or `YARDSORT_JOURNAL_BUCKET`, or `BUCKET_NAME` as `fly storage create`
leaves it, with `AWS_ENDPOINT_URL_S3`, `AWS_REGION` (`auto` unless set), `AWS_ACCESS_KEY_ID` and
`AWS_SECRET_ACCESS_KEY` (or `_FILE`). Staging's secrets were set that way on 2026-11-19, so its
next deploy journals to `yardsort-journal-staging`. The bucket is named in the host
(`<bucket>.fly.storage.tigris.dev`): Tigris refuses the path style for buckets made since February 2025. An endpoint at an IP address or `localhost`, such as MinIO on the same machine, is addressed
by path; `YARDSORT_JOURNAL_ADDRESSING` says otherwise. Requests are signed with Signature Version
4 by hand (`hmac` and `sha2`, no SDK), checked against AWS's two published examples. HTTPS only,
or plain HTTP to a loopback address. Whether Tigris honours `If-None-Match` is to be seen on
staging; one that ignores it writes the same bytes again, which changes nothing.

**What the journal keeps of a person.** Ids: an account's, its devices', hosts' and grants'. A
deleted account's id stays in the journal and in the records' `journal` table, linked to nothing
else, on purpose: it is what keeps a restore from bringing the account back. For slice 8's list of
what is kept: those ids and times, for as long as backups that could hold the account exist.

**What it does not do yet.** Synced records are as the backup has them: a note revoked or a
record deleted after the backup is open again on the server, until a device that holds the newer
state pushes it. Notes revoked by sync are not journaled; whether they should be, and how a
replay would meet sync's revisions, is a question for the owner before production. The bucket's
key `fly storage create` made can delete as well as write, so the journal's safety from the
server itself is that nothing in it deletes. Retention: the journal is kept whole, and is small
(a revocation a few hundred bytes).

**Proof.** `src/journal.rs`'s tests: AWS's examples of signing a `GET` and a listing, dates in
UTC, keys sorting by time, an entry read back and a newer one refused, a listing read page by
page, a bucket named in the host or, at an address, in the path, and a directory journal keeping
each key once. `src/config.rs`: a directory, or Fly's
bucket settings, each missing one named, plain HTTP refused off this machine, both at once
refused, and the secret never printed. `tests/records.rs` on both stores: every closing writes one
entry in its step and a repeat writes none, with the operator's naming only the devices it
revoked; rows written out a few at a time and kept; a replay closing what it names once, at the
entry's time and for its reason, another account's device named with it left alone, and writing
nothing new. `tests/journal.rs` on both stores, the drill in small: a backup taken (a copy of the
store; on PostgreSQL a fresh schema with every row copied in), then a tablet revoked, a host
removed and an account deleted; a server on the backup with no journal letting the tablet back
in; one with the journal refusing everything with 503, then serving once `reconcile` replayed
three entries, the tablet signed out, the deleted account's phone told so, the host gone, and the
others untouched; a second `reconcile` replaying nothing. And: a journal that cannot be asked
leaving the server serving; a newer server's entry left and named, the records still behind; a
stand-in S3 that checks every request's signature against what arrived, paging two keys at a time
with a token that needs escaping, refusing to overwrite and refusing a wrong secret.
`tests/delete.rs`'s check of every table now names `journal` as holding no account's rows.

**The restore drill on staging, 2026-11-22** ([the restore runbook](../operations/restore.md#the-drill)):
passed. `main` deployed with the journal on (`e222688`); a throwaway ZITADEL user signed in two
throwaway hosts; the restore point noted; one host signed out and the account deleted from the
other, three entries journaled and written to Tigris within seconds. Staging's database branched in
Neon at the restore point and staging pointed at the branch: every request, `/health` and
authenticated routes alike, answered 503 with `Retry-After: 60`. `reconcile`, run on the Machine
over `fly ssh console`, replayed the three entries; the server logged `the records are
reconciled: serving` within a second, the account, its host and its devices were gone from the
branch, and a second `reconcile` replayed nothing. Staging pointed back at its own database, and
no device was signed out by the window. Found: Fly's secret update waits for the health check, which
answers 503 until `reconcile`, so it times out (harmlessly) rather than finishing. The throwaway
credentials were gone from disk after signing out and deleting, so the restored rows were checked
in the database rather than by those devices asking again. Whether Tigris honours `If-None-Match`
was not exercised: no key was written twice.

## 13 · Slice 6, load and isolation

Built on 2026-11-22. The isolation test is in CI; the load test passed on this computer and on
staging the same day.

**The isolation test** (`crates/server/tests/isolation.rs`, on both stores). Alice has a host and a
phone, paired and approved, an open offer, a synced project with a note linked on her host, a
notice from her host, a push route and her preferences. Bob has a host and a phone of his own. Then
Bob's devices ask every route the server serves: what only reads, with nothing of Alice's in any
answer (her ids, her devices' and host's names, her words, her credentials, her offer's code and
secret); and everything that acts on an id, handed hers: revoking her devices, taking her host's id
as his, offering or removing on her host, redeeming her offer by its secret or its code, reading,
approving, denying or revoking her grant, tickets to her host as a host and as a device, reading
her notice. Each is refused with 404 (or 403, for a route not for his kind of device), and changes
nothing. Then sync is handed her ids: a push putting a note under her note's id in her project and
revoking her project, then linking, unlinking and a snapshot of it. What Bob makes of her ids is his
own, so the answers may name an id he gave, never her words; her project is not his to link,
unlink or read even once he has pushed to it. A deletion confirmed by signing in as Alice is
refused to Bob's phone. Bob deletes his own account last. Through all of it, nothing of Alice's
moves: her export (but when each device was last seen, and the day's usage), her host's grants and
her notice are the same after as before, and her host still reaches her project.

The routes are read from `src/http.rs` itself: one served there that is neither probed nor named
with its reason not to be (`/health`, `/v1/server`, the sign-in and token routes, which take
secrets and never an id, `/v1/relay`, which opens only with a ticket, proven in
`tests/relay.rs`, and the deletion pages, which delete whoever signs in, in `tests/delete.rs`)
fails the test, as does one named and no longer served. A notice's lookup changed to ignore its
account was caught at once, by its status and by her host's id and the notice's own in Bob's
answer. No route gave Alice away.

**The load tool** (`crates/server/examples/load.rs`). It signs in `--hosts` hosts (5 unless given)
and a phone for each, pairs and approves each, and opens every relay link, keeping to the server's
rate limits (waiting when told to). Then for `--minutes`: each phone sends `--rate` messages a
second (20) through the relay, which its host answers at once with `--output` bytes (512), as a
terminal echoes typing, and the phone times each round trip; each host pushes a note to a project
of its own once a second and pulls what changed. `--stalled` adds a phone on the first host that
never reads while the host sends it output at the same rate. At the end the first host revokes its
phone's grant, and the time until the phone's socket closes is measured, after checking it was
open. Then every device is signed out and every host removed. It exits non-zero on a missed
budget, and `--json` keeps the report:

| Budget (25 §14)                               | The tool's measure                                                                                                                      |
| --------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| Input to echo, p95 under 300 ms at 100 ms RTT | A round trip through the relay, host answering at once, less twice the network's own round trip (`GET /health` every 2 s), under 100 ms |
| Reconnection within 5 s                       | A link opened: ticket, socket, and the host told, p95                                                                                   |
| A revoked device disconnected within 5 s      | The revoked phone's socket closed                                                                                                       |
| A stalled viewer slows nobody else            | The stalled host's other phone, p95; the stalled one let go                                                                             |
| No unbounded memory growth over a long run    | `--server-pid`: memory at the end within half again of after the first minute                                                           |
| (sync, not in the proposal's list)            | Push and pull, p95 under 1 s                                                                                                            |

The workspace list's budget (p95 under a second with 100 workspaces) is the host's and the
phone's, not the server's: the relay carries it as it carries any message. The terminal's own time
is the harness's, which the proposal says to measure apart.

**Run on this computer** on 2026-11-22, against the stand-in (`examples/stand-in.rs`, in memory),
release builds, `--hosts 10 --minutes 2 --stalled`: 21,609 round trips, p50 0.3 ms, p95 0.5 ms,
max 2.5 ms, none lost; beside the stalled phone the same; the stalled phone let go; links opened at
p95 29 ms; the revoked phone's socket closed 1 ms after the revocation; sync push p95 3.5 ms and
pull 2.1 ms; the server's memory 20 MB after the first minute and 21 MB at the end.

**Run on staging** on 2026-11-22, with the owner's go-ahead, from this computer, each device
signed in in the browser as the drill's throwaway user: `--hosts 5 --minutes 3 --stalled`. The
first run missed the echo budget as the tool then judged it, 596 ms at p95 against 300. The network
was the cause: from here, Fly's edge is São Paulo and staging is in Frankfurt, and `GET /health`
took 277 ms with the server's own time under a millisecond. A round trip through the relay with
both ends here crosses that twice, and its median, 553 ms, was exactly that. The proposal states
the budget at 100 ms RTT and asks for transport to be measured apart, so the tool now times the
network during the run and takes it off. Run again: 14,404 round trips, p95 617 ms with the network
at 277 ms, 63 ms beyond it (beside the stalled phone, 66 ms), none lost; the stalled phone let go;
links opened at p95 1.2 s; the revoked phone's socket closed 318 ms after the revocation, about one
network round trip; sync push p95 367 ms and pull 317 ms, one network round trip and the database
beside it. Every budget met. The server logged no warning, no error, nothing refused for a rate
limit and no 5xx, and its one Machine stayed up. Its memory was not read: the image has no shell
for `/proc`, and Fly's dashboard shows it.

## 14 · Slice 5, production and rollback

Started on 2026-11-22 with its rollback, which needs nothing new: production itself waits on the
owner's go-ahead for ZITADEL on Fly at `auth.yardsort.sh`, its database and its Machines (§6), and
its Fly config and protected environment come with that ZITADEL (28 §6).

**Rollback** (`.github/workflows/server-deploy.yml`, [the rollback runbook](../operations/rollback.md)).
The deploy workflow's `rollback` input puts back a release that ran before, by its image, building
nothing: `previous` (the image before the one running, among releases that finished), a release's
number, or an image of the app's own registry. The input reaches the script through the
environment and is checked against those three forms; an image of another app's, or anything else,
is refused. The image is deployed with the branch's Fly config, then the workflow checks `/health`
and `/v1/server` as for a deploy, lists each Machine's image, and fails if a started Machine runs
another. No database step: an older server leaves a newer one's migrations as they are. Tried
against staging's releases, read-only: a failed release (the restore drill's) skipped, and
`previous` naming the image before slice 3's.

**The rollback drill on staging, 2026-11-22**
([the rollback runbook](../operations/rollback.md#the-drill)): passed. The rollback took 38 s from
the request to its checks passing, and the owner's host was back 0.3 s after the server listened;
`main` deployed again after it, the host back as fast. Found on the way: staging's Neon database
ran out of the free plan's compute and refused every connection, so the first deploy crashed and
staging stopped until the owner moved Neon to its Launch plan (28 §2). The failed deploy left the
Machine on `main`'s image while Fly kept its release as failed, and the workflow then took the
running image from the newest release that finished, so `previous` would have gone one image too
far: it now asks the Machines what they run.

**Production, set up on 2026-11-23** (28 §5, "Production, set up on 2026-11-23"), like staging but
on two Machines, at about US$31–34 a month before relay traffic: Neon project
`yardsort-production`, ZITADEL v4.19.5 on Fly at `auth.yardsort.sh` (`crates/server/fly/auth/`),
the server's `crates/server/fly/production.toml`, its journal bucket, and the deploy workflow's
`production`, from `main` only and after the owner's review. ZITADEL's first start failed once:
its tokens' path was under `/tmp`, which its image does not have, after the instance was half
made; the tokens now go to `/zitadel/bootstrap`, and the empty database was made again. First
deployed from `main` on 2026-11-23: two Machines in `fra` on one image, `/v1/server` naming
`https://auth.yardsort.sh`.

**Production's drills, 2026-11-28** ([rollback](../operations/rollback.md#the-drill),
[restore](../operations/restore.md#the-drill)): both passed, with what they could not show, since
nobody has signed in to production yet. The rollback put the image before back on both Machines,
one at a time, `/health` answering throughout. Its first try, on 2026-11-26, failed: Fly's registry
no longer held production's first image, though its release still named it, and Fly refused the
release (`Could not find image`). Staging's registry keeps every image. Why the first went is not
known; the image before the running one was there each time after. The restore drill pointed both
Machines at a Neon branch, `reconcile` found nothing to replay, and production went back to its
own database.
ZITADEL's email goes through Resend since 2026-11-28 (28 §5).

## 15 · Slice 7, runbooks

Written on 2026-11-29. `docs/operations/` now has, beside rolling back and restoring (slices 5 and
3):

- **[README](../operations/README.md)**: the runbooks, the two environments side by side (apps,
  addresses, configs, sign-in, databases, journals, email, who approves), and the rules for every
  one: no secret printed, production's changes the owner's, each written down.
- **[Deploying](../operations/deploy.md)**: what to know before (what runs, a migration, a new
  secret), staging then production through the workflow, what to check after, and
  `yardsort-auth` by hand.
- **[Accounts](../operations/accounts.md)**: finding the subject from the email at ZITADEL, then
  signing someone out everywhere, keeping them out (deactivated at ZITADEL, then revoked), or
  deleting the account for them.
- **[An incident](../operations/incident.md)**: the first five minutes (from outside, the
  Machines, the live log, what changed, telling people), a table from what is seen to the runbook
  or fix, and the incidents so far: staging's database out of compute on 2026-11-22, and the
  owner's computer that never linked on 2026-11-28.

**Deleting an account for someone** had no tool: the person's own deletion needs their fresh
sign-in (§10), which a person with no device, or one who writes in, cannot give. So
`yardsort-server delete-account --subject … [--issuer …] [--yes]`, beside `revoke-account`.
Without `--yes` it says how many devices (and how many signed in) and hosts the account has, and
deletes nothing. With it, the same store step as the person's own deletion: in one transaction,
journaled, the credentials' hashes kept so each device is told the account was deleted; then the
journal flushed and every instance told to recheck its links. The log says an account was deleted
by the operator, with its counts and nothing that names it. It leaves the user at the identity
provider, which the runbook deletes there when asked to.

**Proof.** `tests/command.rs`, on PostgreSQL, the built binary: the look first deletes nothing and
counts two signed-in devices; `--yes` deletes that account only, signals the instances, and its
device's credential then reads as a deleted account's; a second run and a typo are errors, not a
quiet nothing; `--subject` missing, and `--yes` given to `revoke-account`, refused.

**Followed on staging, 2026-11-29**, by an agent that had not written the runbooks, with the branch
deployed there (`b8f65c0`): deploying's checks afterwards, an incident's first four steps, and
`delete-account` without `--yes` for the drill's throwaway user (25 devices, none signed in, no
hosts; nothing deleted) and for a subject never seen (its error). All worked. It found eleven
places where it had to guess or the text differed from what it saw, all fixed: staging's issuer
and console named, staging's steps spelled out instead of left to adapt, a `fly logs` without
`-a`, the start's one failed health check called normal, which environment a run deployed to, the
deployer's email in `fly releases` kept out of the record, the commit's place in `fly image show`,
that a deploy compares the Machines' images only after a rollback, and `fly`'s own lines around
an answer. Not yet followed: revoking, keeping out and deleting with `--yes`, which need a
throwaway account no device of the owner's is in; both of staging's accounts hold one.

## 16 · Slice 8, the stores

Started on 2026-11-29, with question 4's lean taken: the phone app shows no prices, sells nothing
and links to no purchase. Deleting an account in the app and on the web, which both stores ask for,
is slice 2's (§10); iOS's release builds are the TestFlight workflow's.

**Android's release builds.** `.github/workflows/play.yml`, **Google Play**, run by hand like
TestFlight: the release identity built on Linux, signed with an upload key, put on Play's internal
track as a draft for the owner to release (`apps/mobile/README.md#on-google-play`). The upload is
`apps/mobile/scripts/play.ts`, calling the Play Developer API itself with the service account's
key, so the key reaches no third-party action. Its version is the shared `mobile-v` tag, and
Play's version code the minutes since 2020.

**Android's permissions.** A release generated on 2026-11-29 asked for 35, the libraries' own:
the microphone and storage (the camera's and the file system's), the overlay, Wi-Fi state,
biometrics (SecureStore's), rescheduling at boot and a dozen launchers' badge counts
(notifications'), and Play's install referrer. The app uses eight, listed with why in
`apps/mobile/android-permissions.txt`; `BLOCKED_PERMISSIONS` in `app.config.ts` takes the others
out of a release, and the merged release manifest then asked for exactly the eight. The workflow
reads the built bundle's manifest and fails on any difference.

**What is kept, for the stores** ([`docs/privacy/`](../privacy/data.md)): the inventory, from the
code, of what the server, the journal, the identity provider and the phone keep and send, and for
how long; the App Store's privacy answers and Play's data safety answers from it; and a privacy
policy draft for counsel, published nowhere. Found writing it: the server keeps the email only on
its way to the phone, and an IP address only as a two-minute hash; what passes between a phone and
a computer is encrypted on the way but not end to end, which the answers and the draft say.

**Checked against the code** by an agent that had not written it, which found the first draft not
ready to submit, and every finding is in the second:

- **ML Kit, on Android.** The camera library scans the pairing code with Google's ML Kit, which
  sends Google device and app details, a per-installation id and performance metrics, with no
  switch to turn it off ([Google's disclosure](https://developers.google.com/ml-kit/android-data-disclosure),
  read 2026-11-29). Play's answers declare it; iOS scans with the system's framework and Apple's do
  not change. Whether Play should call it shared as well is left to the owner.
- **The push token on Android** was sent to the server when the system rotated it, whether or not
  notifications were allowed, and Firebase Messaging asked Google for a token as the app opened.
  Now a rotated token goes only while they are allowed, and Firebase's auto-init is off in a
  release (`withoutMessagingAutoInit` in `app.config.ts`).
- **Validity is not removal.** Sign-ins under way, the email's handoff, notices, old credential
  hashes and a deleted account's hashes are removed lazily, at the next event of their kind, so
  they can outlast how long they are valid. The inventory now says both. Sweeping them on a timer,
  as rate limits are, is a server change still to make.
- **Names** are held for every account (ZITADEL asks for both when a user is made), and declared
  so; synced records hold a project's git remote, a note's text and author and a workspace's
  branches and tasks, not names only; the journal holds device, host and grant ids and a reason; an
  export leaves out the email and name; Assist's calls to TypeSafe, on a computer.
- **Checked on 2026-11-30.** ZITADEL's sessions record each sign-in's IP address and user agent
  (production's `projections.sessions8`). Deleting a user there removes it from the tables ZITADEL
  answers from and leaves its events, email and name included, in the append-only
  `eventstore.events2`, which ZITADEL never deletes from (v4.19.5's source). Fly keeps the
  server's log searchable for 7 days. All three are in `docs/privacy/`, and the draft policy puts
  the second to counsel.

**The accessibility pass.** Every text color in both themes is at least 4.5:1 on every surface it
is drawn on, and the agents' marks at least 3.5:1 against the 3:1 that marks need, so no color
changed. The pass found one control with no role (the merge sheet's backdrop) and three lines of
text that are buttons with too little to press (in Chat), now reaching 12 points above and below.
`test/screens/accessibility.test.ts` holds it: the contrast of every pair, a role on every
pressable, a label on every field and switch, and no text that refuses the system's size. The
phone's guide has an Accessibility section. Not done: a run with VoiceOver and TalkBack on a phone.

**The store assets** ([`apps/mobile/store/`](../../apps/mobile/store/README.md)). The listing's
words, a draft for the owner, every claim one the phone guide makes, no price and no other
company's name among the keywords. Play's feature graphic and icon. And screenshots that nothing
real is in: the stand-in gained a demo (`YARDSORT_STAND_IN_DEMO=1`): a computer called
Workstation with three made-up projects, each workspace a real worktree of a throwaway repository,
an agent's finished turn in its terminal, `alex@example.com` on a server called Yardsort. A
screenshots build of the app (`APP_VARIANT=shots`, the release's identity with plain HTTP allowed to
this machine, never uploaded) is signed in, paired and walked by
[Maestro](https://maestro.dev) (2.12.1, from its release with its checksum checked) through
`store/flows/` by `scripts/store-shots.ts`: a computer's workspaces, a workspace, its agent's
terminal, Notifications. Play's four were taken on this computer's emulator on 2026-11-30, at
1080×2160 since Play refuses anything longer than twice its width. The App Store's come from the
**Store screenshots** workflow on simulators, the newest 6.9" iPhone and 13" iPad, which can run
only once the workflow is on `main`.

**Pairing for reviewers** (2026-12-18). A reviewer has the phone and the review account's sign-in,
and nobody at the computer to give a code that lasts five minutes or to answer the ask. The host's
`pair --review <project>` answers instead, as the operator said once at a terminal: watching that
one project, typing only with `--typing`, never workflow decisions; and keeps a fresh code on
offer, which `--page` serves on a web page for the review notes to point at. Publishing the code is
safe only because the server lets a code be redeemed by its own account's devices alone (`crates/server/src/pairing.rs`):
the review account's sign-in is the key, so it is for an account made for review. The phone is
unchanged. Smoke-tested locally against the development server: two pretend phones paired in a
row from the page's code, each let in to watch one project though it asked to type, and a code
that lapsed with nobody asking was replaced.

**Proof.** `test/lib/play.test.ts`: version codes; the gate naming a permission asked for and not
listed, and one listed and no longer asked for; the committed list naming nothing the release
blocks; the release keeping Firebase Messaging from starting by itself; and the upload's calls
against a stand-in that checks the service account's signature. Not yet: a run of the workflow (the
`play` environment's secrets are the owner's), the App Store's screenshots from the workflow, and
the slice's own proof, both apps accepted.
