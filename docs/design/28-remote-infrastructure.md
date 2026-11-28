# Remote: where it runs, and how to set it up

**Status:** staging was set up and deployed on 2026-10-24, and has answered at its own name since
2026-10-25 (§5); production is not set up. Prices were checked on 2026-10-22 and change often; check them again
before relying on them. The design this hosts is
[27](27-remote-r2.md). Setting the accounts up is the owner's to do (proposal §16: production
choices, credentials and paid provisioning are owner-supplied). Section 5 is the checklist for it.

## 1 · Environments

| Environment    | Runs on                                 | Identity provider                         | Database                  | Who uses it                     |
| -------------- | --------------------------------------- | ----------------------------------------- | ------------------------- | ------------------------------- |
| **Local**      | Docker Compose on a developer's machine | ZITADEL in a container, throwaway         | PostgreSQL in a container | Development and tests           |
| **Staging**    | Fly.io `fra`, one small Machine         | ZITADEL Cloud, the free instance          | Neon (§2)                 | The team, and beta testers      |
| **Production** | Fly.io `fra`, two small Machines        | ZITADEL run on Fly, at `auth.yardsort.sh` | Neon, its own project     | Everyone on the managed service |

Self-hosters run the same server image with the self-host recipe (R2's third slice): their own
ZITADEL, their own PostgreSQL, behind their own reverse proxy. Nothing in it calls our
infrastructure.

Each environment has its own identity provider instance or application, its own database and
its own secrets. Staging never reads production data, and a staging credential opens nothing in
production.

Every environment runs the same server, built from this repository: production runs the public
`yardsort-server` unmodified, and anything only the managed service has is a separate, private
program behind a documented interface ([30 §2](30-open-source-and-managed.md#2--the-managed-service-runs-the-public-server-unmodified)).

## 2 · Where each part runs

**The Yardsort server on Fly.io.** One binary serves sign-in, the device routes and, from slice
6, the relay. The relay holds WebSocket connections for as long as hosts and phones stay
connected, which rules out request-scoped serverless platforms such as Cloud Run or Lambda. Fly
runs a container as a long-lived Machine and proxies WebSockets, terminates TLS and issues
certificates. It bills by the second.
`flyctl` is already installed here. A deploy restarts Machines and so drops live connections:
hosts and devices reconnect, which the protocol is built for (a fresh snapshot, never a replay).

**PostgreSQL on Neon**, for staging and production alike. Neon is usage-based: US$0.106 per
compute-hour on its Launch plan, plus storage. It is outside Fly's network, so the server reaches
it over the internet with TLS. Production has a Neon project of its own in the Yardsort
organization, on the same Launch plan and the same bill as staging's: its own compute, so a load
test or a restore drill on staging cannot slow it, and its own credentials, so staging's open
nothing of production's (§1).

Settled by the owner on 2026-11-23: production is built like staging, but on two Machines. The
plan before had production on Fly Managed Postgres (Basic, US$38 a month plus storage, reached
over Fly's private network) and a dedicated IPv4, neither the owner's choice and neither needed:
everything the server serves is HTTPS on port 443, which Fly's shared IPv4 carries. The owner
kept two Machines, so that one crashing leaves the other taking connections; the server runs as
several instances already (`fly-replay`, signals through the database, §6), and `fly scale count`
adds more.

Staging used Neon's free plan (settled 2026-10-24).
On 2026-11-22 the free plan's monthly compute ran out (about 110 hours used, against about 100) and
Neon refused every connection, so staging stopped. The server never lets the database sleep: it
holds a connection open for its signals between instances, and its periodic work runs every few
minutes, so an always-on staging outgrows the free plan within the month. The owner moved the
Yardsort organization to Neon's Launch plan, pay as you go, the same day; the database and its
address stayed as they were. Launch bills compute by the hour at its size: always on at the
smallest size, 0.25, that is about 183 compute-hours, about US$19 a month at the listed rate,
plus storage. Neon's bill for staging's first month on Launch gives the real figure.

**Identity: ZITADEL.** Staging uses ZITADEL Cloud's free plan: one instance, 100 daily active
users, and a `*.zitadel.cloud` domain. Production does not use the Cloud: a second instance, a
custom domain and the uptime guarantee all need Pro (US$100 a month), which the owner declined
on 2026-11-19. Production runs ZITADEL itself on Fly at `auth.yardsort.sh` instead (§3, §5). On
the Cloud, with sign-in only (27 §2), each device
counts on the days its person signs in, not every day it is used. Data locations are the United
States, the European Union, Switzerland and Australia, all on Google Cloud. ZITADEL's own pages
disagree on whether the free plan may choose one. Put the instance in the same part of the world
as the server.

**Everything else:**

- **DNS:** `yardsort.sh` is on Cloudflare, already the owner's.
- **The website:** stays on Vercel.
- **Email:** for now, ZITADEL sends its own verification and invitation emails. Our own sender
  comes later, for branding.
- **Push:** Apple's and Google's push services, in R4.
- **Monitoring:** Fly's built-in metrics and logs to begin with. Error tracking and a status page
  come before the public beta.

**Considered and not chosen:**

- **A plain VPS** (Hetzner and similar) is cheapest per CPU. But we would run PostgreSQL, its
  backups and failover, TLS and deploys ourselves. Hetzner's prices also rose sharply in 2026: a
  CPX22 was about €19.50 a month in August, and the cheapest CX line was not orderable.
- **Render** (the owner chose Fly.io over it on 2026-10-23) would also work, and is simpler to
  operate: deploys from a Git push, a clear
  dashboard, preview environments. It loses on three things this server needs (checked
  2026-10-23):
  - **Relay traffic costs more.** Render's Pro workspace includes 25 GB of outbound traffic,
    then US$0.15 per GB. Fly charges US$0.02 per GB in Europe and North America. Relay traffic
    is the cost that grows with use.
  - **No routing to a chosen instance.** Render's load balancer gives each new connection to a
    random instance. Once the relay runs on more than one instance, a host and the phone
    reaching it may land on different ones, and the instances would need a message bus between
    them. On Fly, the server can answer `fly-replay` to send a connection to the Machine that
    holds the host's.
  - **One region per service, and one in Europe.** Render has Frankfurt alone in Europe, and
    each region is its own private network. Fly offers Managed Postgres in Frankfurt,
    Amsterdam and London, and one app can run Machines in several regions.

  With high availability, Render's PostgreSQL needs a Pro plan (US$55 a month for 1 CPU and
  4 GB) and bills the standby at the same price again. That makes production on Render about
  US$150 a month before ZITADEL, against about US$50 on Fly. Both status pages, and outside
  trackers, show regional incidents on both platforms through 2026: neither record is clean.
  Either way, local processes survive the server going away (proposal §18, "Important invariants").

- **Railway** was ruled out by the owner after its instability in October 2026.
- **AWS or Google Cloud directly** give the most control and need the most operations, which a
  team this size should not spend yet.

## 3 · What it costs to start

| Item                                               | Staging                            | Production at launch                                            |
| -------------------------------------------------- | ---------------------------------- | --------------------------------------------------------------- |
| Fly Machines (shared-cpu-1x, 512 MB, US$3.69 each) | 1 → ~US$4                          | 2 → ~US$7.50                                                    |
| Fly outbound traffic (US$0.02/GB in NA and EU)     | ~US$0                              | Relay traffic: measure in beta (proposal §12)                   |
| IPv4                                               | shared: US$0                       | shared: US$0                                                    |
| PostgreSQL                                         | Neon Launch: ~US$19 + storage (§2) | Neon Launch, its own project: ~US$19 + storage (§2)             |
| ZITADEL                                            | Cloud free: US$0                   | On Fly: one Machine, ~US$4–7, its database in production's Neon |
| Journal                                            | Tigris: cents                      | Tigris, its own bucket: cents                                   |
| Domain and DNS                                     | the owner's                        | the owner's                                                     |
| **About**                                          | **US$25 a month**                  | **US$31–34 a month**, before relay traffic                      |

Neon's ~US$19 is an estimate, a compute that never sleeps at the smallest size (§2); staging's
first bill on Launch gives the real figure. Production matches staging but for its second
Machine and its identity provider: ZITADEL Cloud's free plan has one instance, which staging uses.

## 4 · Names

The domain is `yardsort.sh`. The website keeps `www.yardsort.sh` on Vercel.

| Name                         | What                                                                                                        |
| ---------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `remote.yardsort.sh`         | The production server, which the app and the phone connect to: sign-in, devices, and later the relay        |
| `remote-staging.yardsort.sh` | Staging                                                                                                     |
| `auth.yardsort.sh`           | Production's ZITADEL, run on Fly: the sign-in pages people see. Staging keeps its `*.zitadel.cloud` address |
| `status.yardsort.sh`         | The managed service's status page, on a service of its own outside Fly ([46](46-remote-r7.md), slice 10)    |
| `<server>/v1/login/callback` | The one redirect URI registered at ZITADEL for each environment (27 §2)                                     |
| `yardsort://signed-in`       | The app's redirect, allowed by the server, never registered at ZITADEL                                      |
| `http://127.0.0.1/signed-in` | A computer's redirect, on any port                                                                          |

Fly app names are global, so the ones below may need a suffix.

## 5 · Setting it up: the owner's checklist

**Staging, done on 2026-10-24.** Each service has its own Yardsort organization, apart from
anything else its owner runs there, and Yardsort's own project or app inside it:

| Service       | What exists                                                                                                                                                               |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| ZITADEL Cloud | Instance `yardsort-staging` in the EU (`https://yardsort-staging-pegnzh.eu1.zitadel.cloud`), organization Yardsort, project `Yardsort server`, Web application `Yardsort` |
| Neon          | Organization Yardsort, project `yardsort` in `aws-eu-central-1` on PostgreSQL 17, database and role `yardsort`                                                            |
| Fly.io        | Organization `yardsort`, with its own card; apps `yardsort-remote-staging` (one Machine in `fra`, since 2026-10-24) and `yardsort-remote` (empty)                         |
| Fly secrets   | On staging: `YARDSORT_OIDC_CLIENT_SECRET` and `DATABASE_URL` (Neon's direct connection, `sslmode=require`)                                                                |
| GitHub        | Environment `staging`, holding `FLY_API_TOKEN`: deploy token `github-staging`, for the staging app alone                                                                  |
| Cloudflare    | In `yardsort.sh`, DNS only: `A remote-staging` to `66.241.124.66` (Fly's shared address) and `AAAA remote-staging` to `2a09:8280:1::1cb:3339:0` (staging's own)           |

The issuer and the client id are in `crates/server/fly/staging.toml`. No secret passed through a
file, an issue or a chat: each went from its provider straight into Fly or GitHub. The two DNS
records were added by hand in Cloudflare's dashboard on 2026-10-25, and Fly's certificate was
issued a minute later.

Do these in order. Nothing secret goes into git, an issue or a chat. Each secret goes straight
from the provider's screen into Fly's secrets or a GitHub environment secret.

**A. Decide**

Settled on 2026-10-23:

- **Region: Europe.** Fly `fra` (Frankfurt), where Managed Postgres is offered
  (`fly platform regions`), and ZITADEL's European Union location.
- **Hosting: Fly.io**, over Render (§2).
- **Domain:** `yardsort.sh`, with the names in §4. Its DNS is on Cloudflare.
- **ZITADEL:** the Cloud free plan to begin with, and Pro once there is something to launch.
  **Changed by the owner on 2026-11-19:** no Pro, whose US$100 a month is too much before there
  are users. Production runs ZITADEL itself on Fly, unmodified (its AGPL allows that), at
  `auth.yardsort.sh` from its first day, since the issuer is part of every account and changing
  it later signs everyone out. We keep its updates, backups and uptime, as for the server.

**B. ZITADEL Cloud, for staging first**

1. Sign up at zitadel.com. That creates a Customer Portal account and a team. Turn on MFA or a
   passkey for it.
2. **Create Instance**: name it `yardsort-staging`, in the chosen region if offered. Create its
   first administrator, with a passkey.
3. In the instance console, create a **project**, `Yardsort server`.
4. In the project, create an **application**:
   - **Type:** **Web**.
   - **Authentication method:** **Code**, so the server authenticates with a client secret.
     The server sends PKCE as well, which ZITADEL accepts alongside the secret: confirmed against
     ZITADEL v4.19.5 in the local environment on 2026-10-23 ([27](27-remote-r2.md) §16).
   - **Redirect URI:** `https://remote-staging.yardsort.sh/v1/login/callback`.
   - **Development mode:** off.
   - **Refresh tokens:** leave them off. The server never asks ZITADEL for one.
5. Copy the **issuer**, exactly as the instance shows it (`https://yardsort-staging-xxxx.zitadel.cloud`),
   and the **client ID**. These two are not secret. Put the **client secret** straight into Fly
   (step C3).
6. **Login settings:** turn off self-registration for the beta, and invite testers from the
   console. Allow passkeys.

**C. Fly.io**

1. Create or choose the organization for Yardsort, with a payment card. Every member uses
   two-factor authentication.
2. Create the apps without deploying them: `fly apps create yardsort-remote-staging`, and
   `yardsort-remote` for later.
3. Set staging's secrets. `fly secrets import` reads them from stdin, ending with Ctrl-D, so
   they stay out of shell history:

   ```sh
   fly secrets import -a yardsort-remote-staging   # then paste, one per line:
   # YARDSORT_OIDC_CLIENT_SECRET=…
   # DATABASE_URL=…
   ```

4. Create a deploy token for CI that can deploy that app and nothing else:
   `fly tokens create deploy -a yardsort-remote-staging`.

**D. Database**

- **Staging:** create a Neon project in Frankfurt (AWS `eu-central-1`), with one database
  `yardsort`. Use its direct connection string, not the pooled one, as `DATABASE_URL`, keeping
  `sslmode=require`: the server keeps its own pool of eight connections per instance, listens for
  its instances' signals on one more, which a pooler would not carry, and makes its tables itself
  when it first starts.
- **Production, later:** the same, in a second Neon project of the Yardsort organization, in the
  same region: its own compute and credentials, on the same Launch plan.

**E. DNS**

`fly certs add remote-staging.yardsort.sh -a yardsort-remote-staging`, then add the records it
prints in Cloudflare, set to **DNS only** (the grey cloud), not proxied:

- Fly issues and renews the certificate itself, and its check has to reach Fly.
- Proxied, every connection would come from Cloudflare's addresses. The server's per-address
  rate limits would then count Cloudflare, not the client.

`fly certs show remote-staging.yardsort.sh -a yardsort-remote-staging` says when the certificate
is issued.

**F. GitHub**

Create a `staging` environment on the repository, with the deploy token as `FLY_API_TOKEN`.
Later, create a `production` environment that requires a reviewer.

**G. Hand back**

Pass these back to whoever builds the deploy (slice 3):

- the Fly app names, if a suffix was needed;
- the ZITADEL issuer and client ID.

None of them is a secret.

**Production, set up on 2026-11-23:**

- **Neon:** project `yardsort-production` in the Yardsort organization, in `aws-eu-central-1`,
  PostgreSQL 17, its compute as staging's. Two roles, each owning its database: `yardsort` for the
  server and `zitadel` for ZITADEL.
- **ZITADEL:** Fly app `yardsort-auth`, unmodified ZITADEL v4.19.5 at `auth.yardsort.sh`, one
  Machine of three containers (`crates/server/fly/auth/`): the API, its login pages, and Caddy
  routing between them. Deployed by hand: `fly deploy --config crates/server/fly/auth/fly.toml
--ha=false`. Its first start makes the instance, the first administrator, a `setup` service
  user (IAM owner) and the login client; their tokens are written to `/zitadel/bootstrap` in the
  API container, and the login client's goes into the app's secrets as
  `ZITADEL_SERVICE_USER_TOKEN`. The project `Yardsort server` and its web application `Yardsort`
  (B4's settings, redirect `https://remote.yardsort.sh/v1/login/callback`) were made through its
  API, and self-registration is off. A first start that fails part way leaves the instance half
  made, and every start after it fails on `Errors.Instance.Domain.AlreadyExists`: empty the
  `zitadel` database and start again.
- **The server:** Fly app `yardsort-remote`, two Machines (`crates/server/fly/production.toml`),
  its journal bucket `yardsort-journal-production` on Tigris, and shared IPv4 on both apps.
- **GitHub:** the deploy workflow's `production` runs in the repository's `Production`
  environment (GitHub's names ignore case; the website's Vercel deployments use it too), which
  requires the owner's review, allows `main` alone, and holds a deploy token for
  `yardsort-remote`.
- **DNS:** `auth` and `remote`, A and AAAA records to each app's addresses, DNS only.
- **First deployed** on 2026-11-23; its rollback and restore drills passed on 2026-11-28 (46 §14).
  Still to do: the owner's first sign-in.
- **Email:** ZITADEL sends through Resend's SMTP (`smtp.resend.com:465`, TLS) as
  `Yardsort <no-reply@yardsort.sh>`, the domain already verified in Resend, set up on
  2026-11-28. Its password is a Resend key that can only send, and only from `yardsort.sh`. A test
  email was delivered.

## 6 · What gets built, and when

Section 5 is the owner's. The rest is code, in R2's next slices, and nothing is deployed without
the owner's go-ahead:

- **Slice 2, done on 2026-10-23** ([27](27-remote-r2.md) §5): the `yardsort-server` binary,
  its PostgreSQL store, configuration from the environment and secret files, and the local
  Docker environment with `just` recipes (CONTRIBUTING, "Working on the server").
- **Slice 3, built on 2026-10-24** ([27](27-remote-r2.md) §6): the container image, staging's Fly
  config (`crates/server/fly/staging.toml`), a workflow that deploys it on request
  (`.github/workflows/server-deploy.yml`), and the self-host recipe (`crates/server/self-host/`).
  Staging was first deployed from a workstation, with the workflow's arguments, before the
  workflow reached `main`. Step E and staging's smoke test followed on 2026-10-25, and the test
  passed ([27](27-remote-r2.md) §16). The workflow first deployed it from Actions on 2026-10-25.
  Production's Fly config and its protected environment come with its ZITADEL instance.
- **Slice 4, built on 2026-10-25** ([27](27-remote-r2.md) §7): pairing, on the server and in the
  app behind `YARDSORT_REMOTE_PREVIEW=1`. Its migration `0002_hosts_and_grants.sql` reaches
  staging with its next deploy; nothing else about where it runs changes.
- **Slice 6, built on 2026-10-28** ([27](27-remote-r2.md) §9): the relay, on the same server.
  It holds a WebSocket for every connected host and device, so a connected host keeps staging's
  Machine busy. It keeps its tickets and sockets in memory, so it runs on **one Machine**:
  staging already does, and production's two need the relay to send a connection to the Machine
  holding the host's link (`fly-replay`) first. No migration, no new secret, no new setting.
- **Slice 7, built on 2026-10-29** ([27](27-remote-r2.md) §10): resuming a stream, and telling a
  device of control and the exit. All of it is on the host, and the server relays it unchanged:
  the server itself does not change. Staging needs slice 6 deployed for its smoke test.
- **Slice 8, built on 2026-10-29** ([27](27-remote-r2.md) §11): following activity. Also all on
  the host; the server does not change, and staging needs slice 6 deployed for its smoke test.
- **Slice 9, built on 2026-10-29** ([27](27-remote-r2.md) §12): the relay on more than one
  Machine, which production's two need. Each instance notes which host links it holds, in the
  migration `0003_relay_links.sql`, and a device's ticket request and socket that reach another
  Machine are answered `fly-replay`, so Fly's proxy sends them to the right one. Staging's config
  turns it on (`YARDSORT_ROUTING=fly-replay`) and still runs one Machine; its smoke test adds a
  second for a while, which needs the owner's go-ahead. No new secret. The self-host recipe stays
  one instance.
- **Slice 10, built on 2026-10-29** ([27](27-remote-r2.md) §13): a host told over its link that
  a device asks to pair. One more query per instance every five seconds; no migration, no new
  secret, no new setting.
- **Slice 11, built on 2026-10-29** ([27](27-remote-r2.md) §14): signals between instances, as
  PostgreSQL notifications, so a revocation reaches every instance at once. Each running server
  holds one more database connection, to listen, beside its pool of eight. Listening needs a
  direct connection, which `DATABASE_URL` already is on staging: through a pooler that hands out
  a connection per transaction, as Neon's pooled string does, signals would never arrive, and
  only the five-second rounds would remain. The server notices within a minute and logs "records:
  not listening for signals: its own probe did not come back…". No migration, no new secret, no
  new setting.
- **Slice 12, built on 2026-10-29** ([27](27-remote-r2.md) §15): rate limits shared across
  instances, in a new table, `rate_limits` (migration `0004`, applied as the server starts), with
  one more write per limited request; each instance sweeps its full buckets every minute. A host
  link replaced on another instance closes at once, by one more kind of signal. No new secret, no
  new setting.

R2's code is complete with slice 12. Staging ran the smoke tests of slices 6 to 12 on 2026-10-30,
three of them also on a second Machine for a while, and they passed
([27 §20](27-remote-r2.md#20--r2s-exit-review)). Two things learnt there about where it runs: Fly
stops a second Machine with nothing open on it after about six minutes, so a two-Machine test has
minutes; and a Machine holding a host's link stays up.

- **After R2, 2026-10-30** ([27](27-remote-r2.md) §21): a refresh whose answer was lost is
  answered once more. Migration `0005_refresh_retry.sql` adds three columns to
  `refresh_credentials` and one to `access_credentials`, applied as the server starts. No new
  secret, no new setting. Staging has it with its next deploy.

## 7 · Open decisions

- ~~When "something to launch" is, for ZITADEL Pro~~: settled 2026-11-19, no Pro; ZITADEL on Fly.
- Whether beta testers sign up for themselves or are invited.
- Whether DNS records stay a hand step in Cloudflare's dashboard or a script does them, with an
  API token limited to editing `yardsort.sh`'s DNS. By hand for staging; production adds
  `remote` and `auth`.
