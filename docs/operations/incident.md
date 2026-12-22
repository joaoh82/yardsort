# An incident: what to look at first

Something is wrong with Yardsort's server and it is not yet known what. Work down this page: the
first section in a few minutes, then the row that matches what you see. Each row ends in another
runbook or in a fix. Production's apps are below. For staging: the server is
`https://remote-staging.yardsort.sh`, app `yardsort-remote-staging`, one Machine; its sign-in is
ZITADEL Cloud's, issuer `https://yardsort-staging-pegnzh.eu1.zitadel.cloud`, and there is no
`yardsort-auth` to check.

## The first five minutes

1. **From outside**, from any computer:

   ```sh
   curl -sS https://remote.yardsort.sh/health; echo
   curl -sS https://remote.yardsort.sh/v1/server; echo
   curl -sS https://auth.yardsort.sh/.well-known/openid-configuration | head -c 200; echo
   ```

   `ok`; the server's name, protocol and `"issuer":"https://auth.yardsort.sh"`; and ZITADEL's
   configuration with the same issuer. Which of the three fails says which half is down.

2. **The Machines:** `fly status -a yardsort-remote` and `fly status -a yardsort-auth`. Every
   Machine `started`, its checks passing, and the server's two on the same image
   (`fly image show -a yardsort-remote`).
3. **The log, live**, in a terminal of its own for as long as the incident lasts:
   `fly logs -a yardsort-remote`. `fly logs -a <app> --no-tail` prints only the last 100 lines, so
   start the live one early; what scrolled off before is not there to read later. As a Machine
   starts, one `Health check … has failed` followed by `now passing` is normal.
4. **What changed:** the last runs of _Deploy the server_
   (`gh run list --workflow server-deploy.yml --limit 3`; which environment a run deployed to is
   its job's name, `gh run view <id> --json jobs --jq '.jobs[].name'`), and
   `fly releases -a yardsort-remote`, whose USER column is the deployer's email: leave it out of
   the record below.
   A deploy in the hour before is the first suspect: [roll back](rollback.md) and look afterwards.
5. **Tell the people using it**, if they cannot work. Until the status page
   ([46](../design/46-remote-r7.md), slice 10), that is the invited testers, directly.

## What you see, and where it leads

| What you see                                                                                              | Where to look                                                                                                                                                                                                           | What to do                                                                                                                                                                                        |
| --------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A deploy just finished and something that worked does not                                                 | The run's log, then the server's                                                                                                                                                                                        | [Roll back](rollback.md), then fix forward                                                                                                                                                        |
| `/health` answers 503, and the log says `the journal holds revocations or deletions these records do not` | The database was restored, or pointed at another                                                                                                                                                                        | `yardsort-server reconcile`: [restoring](restore.md), step 3                                                                                                                                      |
| The server's Machines restart over and over, the log saying it cannot reach the database                  | The Neon console: the project's compute, and its plan's limits                                                                                                                                                          | The compute started again, or the plan raised. Staging's free plan ran out of compute on 2026-11-22 and refused every connection                                                                  |
| `/health` is fine, nobody can sign in                                                                     | `fly status -a yardsort-auth`, its log (`fly logs -a yardsort-auth`), and its database in the same Neon project                                                                                                         | Restart its Machine (`fly machine restart <id> -a yardsort-auth`); a deploy of it just before: [deploying](deploy.md#sign-in-on-production-yardsort-auth)                                         |
| Sign-in works, the email with a code does not arrive                                                      | Resend's dashboard, _Emails_: sent, delivered or bounced                                                                                                                                                                | A bounce is the address's; nothing sent is ZITADEL's SMTP provider, in its console's instance settings: Resend's `smtp.resend.com:465`, user `resend`                                             |
| A phone shows its computer offline, and the computer is on and online                                     | The log for `relay: host connected` with that host's id, then for `relay: host left`. The computer's own `remote.log`, beside its database ([troubleshooting](../guide/troubleshooting.md#where-yardsort-keeps-things)) | Read `remote.log` first, before anything is restarted: it says why the link stopped. Then Remote off and on again in Settings → Remote, which made the phone see the computer again on 2026-11-28 |
| Everyone's hosts left at once                                                                             | The log: Machines restarted, or a deploy                                                                                                                                                                                | Hosts come back within a minute by themselves (they try at least every 15 seconds since 0.42.0). Longer: the Machines, and the relay lines in the log                                             |
| Phones get no notifications                                                                               | The log for `the APNs provider token was rejected`, `a push was not accepted`, `the FCM token exchange …`                                                                                                               | The push secrets (`YARDSORT_APNS_*`, `YARDSORT_FCM_CREDENTIALS`): an expired or revoked key is replaced, from stdin, with `fly secrets import -a yardsort-remote`                                 |
| A device or credential may be in the wrong hands                                                          | —                                                                                                                                                                                                                       | [Sign that account out everywhere](accounts.md#signing-someone-out-everywhere)                                                                                                                    |
| Data that should be there is gone, or a table is damaged                                                  | Before anything else, the time it was last right                                                                                                                                                                        | [Restoring](restore.md)                                                                                                                                                                           |

## Afterwards

Add the incident to the list below: the date, what was seen, what caused it, what fixed it, and
what would have caught it sooner. Detail that names a person, an account or anything internal goes
in the private record instead (`yardsort-cloud`), with a line here pointing to it.

## Incidents

- **2026-11-22, staging.** The server's Machine crashed as it started: Neon's free plan had run
  out of compute, and the database refused every connection. The owner moved staging's Neon project
  to the Launch plan; the Machine started by itself. Caught by the rollback drill
  ([rolling back](rollback.md#the-drill)).
- **2026-11-28, production.** The owner's phone showed their computer offline while the computer
  was on. The computer had signed in, but never opened its link to the server, and nothing said
  why: its standard error went nowhere, and `fly logs --no-tail` reached back only 100 lines. Remote off and on
  again in the computer's Settings fixed it. Since 0.36.0 the computer keeps `remote.log`, which
  says why a link stopped.
- **2026-12-22, production.** The owner's phone kept showing their computer offline while it was on.
  Its `remote.log`, set beside the times it slept, showed that no link was ever opened again after a
  sleep until Yardsort was restarted: a check every 5 seconds started the 60-second wait for a
  silent link over each time, so a link that died without a word was believed for good. The link's
  silence is now counted apart from that, and the computer asks a quiet link, and any link after a
  sleep, whether it is there. A test that held a socket open and said nothing would have caught it.
  Part of the time the app itself was gone: it had aborted on Linux about 25 times since October
  (`coredumpctl list`), with `corrupted double-linked list`, from a window handle Tauri counted
  without locking ([tauri#16639](https://github.com/tauri-apps/tauri/issues/16639)). Tauri 2.13
  fixes it.
