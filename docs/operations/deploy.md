# Deploying the server

How a change to `yardsort-server` reaches staging and then production. Everything goes through
one workflow, `.github/workflows/server-deploy.yml`, **Deploy the server**; nobody deploys from
their own computer. Sign-in on production, `yardsort-auth`, is deployed by hand, below.

## Before

- **The change is on `main`**, its CI green. Staging may take another branch or a tag, to try a
  change before it merges; production takes `main` only, and the workflow refuses anything else.
- **Know what it changes.** `git log --oneline <what runs>..main -- crates/server crates/remote-proto`
  is what the server gets. What runs is the commit on the Machines' image:
  `fly image show -a <app>` prints it as `GH_SHA=…`.
- **A migration** (a new file in `crates/server/migrations/`) runs as the first Machine starts,
  before it serves. Migrations are append-only, so the release before can still run on the
  database afterwards ([rolling back](rollback.md#the-database)).
- **A new secret or setting.** A setting with no secret goes in the environment's
  `crates/server/fly/<environment>.toml`, in the same change. A secret goes in first, with
  `fly secrets import -a <app> --stage` from stdin, so the deploy starts with it.

## Deploying

1. **Staging first.** _Actions → Deploy the server → Run workflow_, from `main` (or the branch or
   tag to try), environment `staging`. From a terminal:

   ```sh
   gh workflow run server-deploy.yml --ref main -f environment=staging
   ```

2. The workflow builds the image on Fly's builder from `crates/server/Dockerfile`, deploys it with
   the environment's config, waits up to five minutes for each Machine's health check, then checks
   from outside that `/health` answers and that `/v1/server` names the environment's issuer, and
   lists what each Machine runs. A red run has changed nothing that a [rollback](rollback.md) is
   needed for unless it got as far as **Deploy**: read which step failed.
3. **Check staging**, as long as the change needs: the guide for what it changed, and a host and a
   phone signed in to staging, if it touches the relay, sync or sign-in.
4. **Production.** The same, environment `production`, from `main`:

   ```sh
   gh workflow run server-deploy.yml --ref main -f environment=production
   ```

   The run waits for the owner to approve it (_Review deployments_ on the run's page). Fly replaces
   the two Machines one at a time, each healthy before the next, so the server keeps answering.

Waiting on a run from a terminal: `gh run watch` drops on a network blip, so ask instead:
`gh run view <id> --json status,conclusion`.

## Afterwards

- **What runs:** the last step of the run lists each Machine with its image; every started Machine
  should be on the new one. The run compares them itself only after a rollback, so read the list.
  `fly image show -a <app>` says the same, with the commit at the end of its LABELS column as
  `GH_SHA=…`.
- **Devices are back.** A host reconnects within a minute, as after every deploy: the log shows
  `relay: host connected` (`fly logs -a <app>`). Phones reconnect when next opened. More than a
  minute, and still no host: [an incident](incident.md).
- **The record.** A deploy needs none beyond the run itself. A deploy that needed something done
  by hand (a secret, a fix to the config) gets a line in the design's slice that asked for it.

## Sign-in on production: `yardsort-auth`

ZITADEL, unmodified, on one Machine with three containers (its API, its login pages, and Caddy in
front), from `crates/server/fly/auth/`. Its image versions are pinned in
`crates/server/fly/auth/machine_config.json`; deploying is changing them there, then, from the
repository's root:

```sh
fly deploy --config crates/server/fly/auth/fly.toml --ha=false -a yardsort-auth
```

It is down while the Machine restarts, a minute or so: nobody can sign in, and everyone signed in
stays signed in, since the server checks its own credentials, not ZITADEL's. Do it when nobody is
signing in. Then check `https://auth.yardsort.sh/.well-known/openid-configuration` answers with
issuer `https://auth.yardsort.sh`, and sign in once. ZITADEL migrates its own database as it
starts: read its release notes for the versions in between before moving more than one minor
version. Staging's ZITADEL is ZITADEL Cloud's, and is not deployed by us.
