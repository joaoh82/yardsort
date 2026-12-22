# 40 · Mobile notifications

Built for YARD-4. One shared way for a computer to tell the phone that something happened.
Workflows and desktop updates keep doing their own work. This delivers a notice and opens the item.

A workflow question or approval can be answered on the phone
([Mobile workflow controls](41-mobile-workflow-controls.md)). A desktop update is installed on
the computer (YARD-2 owns installing it from the phone). The notice says the thing is waiting.
The phone opens it. The one-time code is not in the notice.

## Event model

A computer submits three fields: `eventKey`, `category`, and `kind`. The server chooses the title
and the body. The computer does not send words, a project name, a prompt, or a one-time code.

| Category        | Kind        | What is hashed                          | What the phone reads               |
| --------------- | ----------- | --------------------------------------- | ---------------------------------- |
| `task`          | `progress`  | `{owner.name}:{issue}:progress:{stamp}` | A task moved forward               |
| `task`          | `complete`  | `{owner.name}:{issue}:complete`         | A task finished                    |
| `review`        | `attention` | `{owner.name}:{number}:{reason}`        | A review needs attention           |
| `failure`       | `failed`    | `workflow:{run}`                        | Something failed                   |
| `desktopUpdate` | `available` | `{version}`                             | A desktop update is available      |
| `workflow`      | `question`  | `question:{run}:{step}:{opened}`        | A workflow has a question          |
| `workflow`      | `approval`  | `approval:{run}:{step}:{opened}`        | A workflow is waiting for approval |
| `agent`         | `approval`  | `{run}:approval:{asked}`                | An agent needs you                 |
| `agent`         | `finished`  | `{row}:finished:{finished}`             | An agent finished                  |

The event key the computer submits, and the server stores, is the category prefix plus the
SHA-256 of that rest, written in hex. Two computers hash the same rest, so they still dedupe.
The stored key does not contain the repository, the issue or pull request number, or the run id.

`owner.name` is the GitHub repository, lower case, with a dot between owner and name. `reason` is
`checks`, `conflicts`, `changes`, or `unreviewed`. A task counts as complete only when it was
closed as completed. A failure is a workflow run whose status is `failed`. The error text stays on
the computer.

Task and review notices are emitted only when this computer fetches those lists. They are not on
a timer of their own. An item the computer has not seen before is recorded and sends nothing,
including a completed task on a later page and a pull request that was not in the last fetch. A
later change of stamp on an item it has seen, a completion of one it has seen, or a review reason
that appears on a pull request it has seen, is one notice. The same version of a desktop update
is one notice on every computer of the account. A week after that version was sent, this
computer may send it again. That second notice is an intentional reminder.

An event key is at most 200 characters, starts with the category's prefix, and uses only lower
case letters, digits, and `:._-`. Upper case is refused, so a one-time code cannot be hidden in
the key. A field the server does not know, including `code`, is refused.

The body is a fixed sentence. It says to open the item on the phone. A workflow question or
approval says to answer or approve there. An agent's says to open its terminal there, or to open
it to see where it stands. Installing a desktop update stays on the computer.

### An agent that needs you

Added in Remote's slice 11 ([35 §20](35-remote-r4-r5.md#20--what-the-eleventh-slice-adds)). An
agent that asks for a permission reports it from its own hook as `approval.requested`: Claude
Code's `PermissionRequest`, OpenCode's `permission.asked`, Pi's `tool_approval_requested`. When the
inbox drain records such an event for the first time, and the run it belongs to still has a
terminal, the computer queues an `agent` notice (`notify::agent_approval`). Nothing is read from
the terminal, and the tool, its arguments and the conversation stay on the computer. `asked` is
when the hook ran, by the computer's clock.

One notice is one wait. A second request in the same run before anyone answered is coalesced into
the first, and sends nothing. The wait is over once the run has an event after the notice that only
follows an answer. `prompt.submitted`, `turn.completed`, `turn.failed` and `session.ended` end it for
the whole run. `tool.completed`, `tool.failed` and `approval.resolved` end it only for a request in
the wait they name, by its `toolUseId` or `permissionId`: with tools running side by side, another
call finishing is not an answer. One with neither id, or a request with neither, cannot be matched,
and ends the wait as before. The next request after that is a new notice.
When the last notice was is kept in `mobile_notice_seen` under `agent:{run}`, and goes after a week
as the other seen rows do.

Only a computer signed in to a server as a host queues one. An ended run does not, since there is
no terminal left to open.

### An agent that finished

Added with the Notifications list ([49](49-notifications.md), its slice 5). The list has a row
for an agent that finished a stretch of work and was not looked at. A row that stays unseen is
told to the phone: the `agent` category's second kind, `finished`.

- **Only what went unseen.** Each time the computer hands over its outbox, about every 20
  seconds, it looks at the list first (`notify::agents_finished`). A finished row it finds
  unseen is only noted. One still unseen ten seconds or more after that is queued. So a row
  made while its terminal is on screen, which the window marks seen within a second, is never
  told of, and neither is one the phone marked seen by watching that agent.
- **One notice is one finish.** `row` is the list's id for the row and `finished` is when the
  agent finished. An agent that finishes again before anyone looked moves its row to the later
  time, and that finish is told of too.
- **Only what is news.** A row older than ten minutes when it is first found is not told of:
  an agent that finished while Yardsort was closed, or before the computer signed in to a
  server, is in the list and is not pushed.
- **Only that it finished.** Not a turn that failed, a process that stopped with an error, or
  a workflow's run: those are in the list, and a failed run has its own notice.
- It carries the workspace and the terminal, as an agent that needs you does, and the phone
  opens that conversation. Opening it there marks the row seen.

Nothing is read from the terminal. What the agent said, its workspace's name and its project
stay on the computer: the push says **An agent finished** and no more.

It is a kind and not a category of its own so that a phone app from before it opens the notice
as it opens an agent's: by its terminal. A server from before it refuses the kind, and the
computer drops the notice.

## Delivery

The computer writes a row in its own outbox (`mobile_notice_outbox`, migration `0036`). While
Remote is on, the host posts that row to `POST /v1/notices` with its access token, about every 20
seconds. Delivery is HTTP. The relay carries terminal traffic and cannot see these events.

Only a device signed in as a computer (`host`) may submit. The account is the one in the access
token.

The server stores the notice (`mobile_notices`, migration `0006`) and opens one delivery for each
live phone of that account. If that phone has a push token and the provider accepts the send, it
goes out then. Otherwise the delivery stays queued.

The phone registers its token with `POST /v1/notifications/token`. The body is `platform` (`apns`
or `fcm`) and `token`. There is no device id in the body: the token belongs to the phone that is
signed in. Only a phone may register. `POST /v1/notifications/reachable` asks the server to send
what is still queued. The phone does that when the account screen opens, without asking for
permission. `GET /v1/notifications/{id}` is the item the tap opens. Those three posts, and
`POST /v1/notices`, are limited per device. A request with no usable access token is limited by
address instead.

The computer's post returns as soon as the notice is stored. Sending to APNs or FCM happens
after that, so the computer is not held open for the provider.

The deep link is `yardsort://notice/{category}/{id}`. `id` is the server's notice id. The category
in the path is `task`, `review`, `failure`, `desktop-update`, `workflow`, or `agent`. The phone's screen
shows the title and the body. It asks every account the phone is signed in to, the one in use
first, so a notice for another signed-in account still opens. A workflow notice then opens the
decision for that run. `GET` may add `runId`, `stepId`, and `hostId` for that. An agent notice
opens the terminal of the session that asked: `GET` may add `workspaceId`, `terminalId`, and
`hostId`, the computer's own ids (migrations `0039` on the computer and `0009` on the server). The
server keeps them only for that category, and only when each is an id and none looks like a
one-time code. The push payload has none of them. A computer whose server is older sends the
notice again without these fields when it is refused; an older server refuses the `agent`
category itself, and the notice is dropped. Installing a desktop update stays on the computer. A link with a query string is left
alone, so a code cannot ride on it.

Permission is asked once, from Settings → Notifications, not when the app launches and not
when a person signs in. Once it has been granted, the token is registered for every account
this phone is signed in to, at app start and after a sign-in. iOS tokens
are registered as APNs and Android tokens as FCM. A token the system rotates is registered
again. A tap, including one that launched the app, opens the notice from `deepLink`. The same
tap is opened once. A notice that arrives while the app is open is shown. The app
config carries the `aps-environment` entitlement and a placeholder `google-services.json`. A
real Firebase file replaces the placeholder through `GOOGLE_SERVICES_JSON`. Neither file is a
credential that can send.

Push is behind a `PushProvider`. Tests record what would have been sent. A server with no APNs or
FCM credentials still starts. Those notices stay queued until a provider is configured, or until
they expire. A key that cannot sign is treated as unset and logged at startup. A failed FCM
token exchange logs its status and leaves the notice queued.

## Preferences

`GET` and `POST /v1/notifications/preferences` are the account's settings: `muted`, and one flag
each for `task`, `review`, `failure`, `desktopUpdate`, `workflow`, and `agent`. Any device signed
in to the account may read or replace them. The default is all on, and not muted.

The `agent` category has two flags, one for each of its kinds: `agent` for an agent that needs
you, and `agentFinished` for one that finished (migration `0013`). Every other category has one.

`device`, a device that signed in to the account, is the server's own notice: no computer may submit
it ([51](51-one-sign-in.md) §11). A phone's app from before a category cannot open its notice, so the
phone registers its token with the protocol minor it speaks (`minor`, migration `0016`), and only one
new enough for the category is told. A server from before minor 17 refuses the field, so the phone
leaves it out there.

`agent`, `agentFinished` and `device` came later than the rest, so each may be absent both ways. A phone
from before one saves without it, and the stored value is kept. A server from before one does
not send it, and the phone then does not show the switch, and does not send the field back.

The phone's Settings → Notifications is that screen. The mute and the categories are for the
account in use, and the section is titled for that account. Mute covers every category. A
category that is off, or a mute, stores the notice so the same event is not sent later when the
setting is turned back on. A new event after that is sent. A notice already waiting for a phone that could not be reached
is dropped when its switch is off by the time the phone is back. On PostgreSQL that did not
cover an agent that needs you until `agentFinished` was added: the list of what to drop named
the first five categories only.

## Deduplication

The server keeps one notice per account and event key. A retry of the same post, and the same
event from a second computer, are the same row and are sent once.

The push carries a collapse id, the SHA-256 of the account id and the event key. It is 64 hex
characters and does not contain the key. A second banner for the same event replaces the first on
the device.

The computer's outbox uses the event key as its primary key, so a retry does not queue a second
copy there either.

## Offline

Two queues, both with a one-day expiry.

- The computer cannot reach the server. The outbox keeps the notice. The next successful post
  delivers it. After a day it is expired. At most eight queued notices are posted. The rest are
  dropped, so a reconnect does not empty a long backlog onto the server.
- The server cannot reach the phone. The delivery stays `queued` when there is no token, or when
  the provider says it is unreachable. Registering a token, or `reachable`, sends it. A day later
  it is expired and a later flush does not send it. Each phone is handed at most eight queued
  notices. The rest are dropped, and the drop is logged with the account and the count. A second
  flush sends nothing that was already sent. A flush claims each delivery for about two minutes.
  Another flush takes it only after that lease, and only the flush that still holds the claim
  may finish it.

An account may have 100 notices still waiting. Notices already sent do not count. Past 100, a
new one is stored so it is not sent later, and the drop is logged with the account and the count.
Sent, dropped and expired rows in the computer's outbox are deleted after a week. An item
still in the list just fetched keeps its seen row, so a week of quiet does not hide the next
change, including a completion. An item no longer listed is deleted after a week. A project
unopened for over a week, or a task not seen in any list for a week, returns to a quiet baseline.
A desktop
update that was sent more than a week ago is removed on purpose, so the same version can be
offered again as a reminder.

A token the provider says is gone is forgotten. For FCM that is HTTP 404 with
`error.details[].errorCode` of `UNREGISTERED`. For APNs that is HTTP 400 with a JSON reason of
`BadDeviceToken`, or HTTP 410 with a JSON reason of `Unregistered` or `ExpiredToken`. A
`NOT_FOUND` that is not `UNREGISTERED` leaves the token in
place, so a wrong project id does not wipe every phone. An APNs 403 of `ExpiredProviderToken` or
`InvalidProviderToken` drops the cached provider token and tries again next time. The notice is
not sent to a token that is gone. Revoking a phone, or the account, deletes its token, and a
flush does not send to a revoked phone.

## Security

The access token is the only authority. A phone cannot submit a notice. A computer cannot register
a push token. One account's notice is a 404 for another account, and it is not handed to the other
account's token.

The alert is the title, the body, the deep link, and the category. The event key, the push token,
and any one-time approval or answer code are not in it. The token is stored so it can be sent to
APNs or FCM. It is not returned by an API and not written to a log. The request address, which
contains the token, is not logged either.

The desktop's own system notification is unchanged. When Settings → General includes the code,
that notification on the computer may still show it. The phone path never receives the code.

## What to configure

Push is optional. With none of this set, the server runs and notices wait.

Apple, all of these:

- `YARDSORT_APNS_KEY_ID`
- `YARDSORT_APNS_TEAM_ID`
- `YARDSORT_APNS_BUNDLE_ID`: `dev.yardsort.mobile` for a release build,
  `dev.yardsort.mobile.development` for a development build
- `YARDSORT_APNS_KEY` or `YARDSORT_APNS_KEY_FILE`: the `.p8` PEM. Set one of them.

`YARDSORT_APNS_SANDBOX=1` (also `true` or `yes`) sends to Apple's sandbox. A blank value is unset.

Android:

- `YARDSORT_FCM_CREDENTIALS` or `YARDSORT_FCM_CREDENTIALS_FILE`: the service account JSON. Set one.
- `YARDSORT_FCM_PROJECT_ID` when it should override `project_id` in that file.

A partial set, a key that cannot be read, or a key that cannot sign, is logged as a warning and
that provider stays off.
The server still starts. The self-host compose file passes these through and leaves them empty
until they are filled in.
