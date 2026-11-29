# Operations

Runbooks for the managed Yardsort server: what to do, in order, when something has to be done to
it or something is wrong with it. Each is written to be followed by someone who did not write it.
The design is [46](../design/46-remote-r7.md), slice 7. Running a server of your own? The
[self-host recipe](../../crates/server/self-host/README.md) has the same tasks for Docker Compose.

| Runbook                     | When                                                                        |
| --------------------------- | --------------------------------------------------------------------------- |
| [Deploying](deploy.md)      | A change to the server is on `main` and should run on staging or production |
| [Rolling back](rollback.md) | A release misbehaves and the one before it should run again                 |
| [Restoring](restore.md)     | The database has to be put back to an earlier point                         |
| [Accounts](accounts.md)     | Someone asks to be signed out everywhere, kept out, or deleted              |
| [An incident](incident.md)  | Something is wrong and it is not yet known what: start here                 |

## The two environments

|                       | Staging                                             | Production                                            |
| --------------------- | --------------------------------------------------- | ----------------------------------------------------- |
| Server                | `https://remote-staging.yardsort.sh`                | `https://remote.yardsort.sh`                          |
| Fly app               | `yardsort-remote-staging`, one Machine              | `yardsort-remote`, two Machines, always on            |
| Its config            | `crates/server/fly/staging.toml`                    | `crates/server/fly/production.toml`                   |
| Sign-in (ZITADEL)     | ZITADEL Cloud                                       | `https://auth.yardsort.sh`, Fly app `yardsort-auth`   |
| Its issuer            | `https://yardsort-staging-pegnzh.eu1.zitadel.cloud` | `https://auth.yardsort.sh`                            |
| Database              | Neon, its own project                               | Neon, its own project: `yardsort` and `zitadel`       |
| Journal               | Tigris bucket `yardsort-journal-staging`            | Tigris bucket `yardsort-journal-production`           |
| Email from sign-in    | ZITADEL Cloud's own                                 | Resend, from `no-reply@yardsort.sh`                   |
| Who approves a deploy | Nobody: it runs when started                        | The owner, as the `Production` environment's reviewer |

Everything runs in Fly's `fra` region, in the Yardsort organization. Pass `-a <app>` to every
`fly` command: there are other apps in other organizations.

## Rules for every runbook

- **Never print a secret.** Pipe it from where it is kept straight into `fly secrets import` (from
  stdin), and never into a shell's history or a log. `fly secrets list -a <app>` shows names, never
  values.
- **Production changes need the owner.** A deploy waits for their approval in GitHub. A
  restore, a deletion for someone and anything in the Neon or ZITADEL consoles of production is
  done by the owner, or with their go-ahead for that one thing.
- **Write it down.** Each runbook ends with where to record what was done, and when.
