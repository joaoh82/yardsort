# 51 · One sign-in

_Planned on 2026-12-22. The owner answered the four questions in section 2 that day. The frames are
on the page "One sign-in" of the desktop file
(<https://www.figma.com/design/HXSYFYmKvlzr1IXp0hBEh3?node-id=38-947>): B1 the window, B2 Remote
settings, B3 the states. The owner approved them the same day. Slice 1 is built._

## 1 · Why

A computer signs in twice today: once as a host, so that others reach it ([27](27-remote-r2.md)), and
once as a client, to reach others ([35](35-remote-r4-r5.md) §3). Each pair of devices then needs a code
and an approval, in each direction. The owner's words on 2026-12-22: signing in twice is confusing, and
every computer and device on an account should be available to that account. A phone differs in one way
only: nothing runs on it.

## 2 · Decided

By the owner on 2026-12-22:

1. **Signing in is enough.** A device on the account gets full access to every computer on it, with no
   code and no approval. The other devices are told when one joins, and can remove it.
2. **No limits per device.** Watch only and some projects go, for one's own devices. A computer can be
   set to ask first, which review mode ([headless host](../guide/headless-host.md)) needs.
3. **One list of computers** in the sidebar, this one first. No **Other computers** section.
4. **A computer stays reachable when Yardsort's window is closed**, and from login.

This replaces three earlier decisions: 35 §3's "being on the account grants nothing", its second device
for the desktop, and [44](44-other-computers-like-local.md) §6's **Other computers** heading.

## 3 · What it costs

- **The account is the key.** Whoever can sign in to it can type on every computer on it. The sign-in
  page says so, and the notice to the other devices is how a stranger is seen.
- **The server is trusted with more.** Today a host lets a device in only when its own person said yes,
  so a server that lied could not add one (`crates/core/src/remote/host.rs`). With this, the host takes
  the server's word for which devices are on the account. A computer set to ask first keeps today's
  rule. Ending this trust needs devices to vouch for each other with keys of their own: not in this plan.

## 4 · How

**One device per computer.** The server lets a computer's one sign-in do both: register as a host, and
open channels to other hosts. `ticket` stops refusing `DeviceKind::Host`, and `register_host` takes any
device but a phone, so a computer signed in only as a client becomes a host without signing in again.
A phone still cannot register.

**Access without a code, on the grants there are.** A device asks a host on its account for access by
its id. The server records a pending grant, as redeeming a code does, and tells the host with the same
`PairingRequested` notice. The host approves it by itself, with every scope and all projects, and keeps
it in its own record. So the ticket's check, revoking, and closing a channel stay as they are, and:

- a host from before this shows the request as it shows one from a code, and its person answers;
- a host set to ask first does the same;
- a denied device is not asked about again until its person says so there.

**Remove signs the device out of the account.** Taking back one grant would only have the device ask
again. The confirmation says what stops: a computer's agents carry on, and it is no longer reached.

**What exists already.** After the update a desktop uses its host sign-in for both and signs the client
one out. If the two are in different accounts ([50](50-which-account.md)), it asks which to keep and
changes nothing until then. A desktop says once that its devices now have full access, with the
switch beside it. A `yardsort-host` that is already signed in stays on asking first until its operator
changes it, since it may be a review host; a new sign-in starts open, and `pair --review` refuses to
run unless the host asks first.

**With one computer, nothing changes in the sidebar**: **Projects**, as today. **Computers** takes its
place when the account has a second one.

**The link outside the window.** Today the relay link lives in the app's process. It moves to a
background process that holds the sign-in, as `yardsort-host` does, and the window asks it. One process
must hold the session, because a refresh credential works once (27 §3). It starts at login: a systemd
user unit or an autostart entry, a LaunchAgent, a Run key. Its own plan comes before its code.

## 5 · Slices

The server is released before any client that needs it, and each client keeps working against a server
without it: it says the server must be updated, and keeps what it had.

| #   | Slice                 | What it adds                                                                                              |
| --- | --------------------- | --------------------------------------------------------------------------------------------------------- |
| 1   | The server            | One sign-in for both, asking for access by host id, limits on how often, and a notice when a device joins |
| 2   | The host              | Approving the account's devices, **Ask here before a new device gets in**, the same in `yardsort-host`    |
| 3   | The desktop's sign-in | One sign-in, moving from two, the new Remote settings, removing a device                                  |
| 4   | The sidebar           | One list of computers                                                                                     |
| 5   | The phone             | Signing in shows every computer; pairing only for one that asks first                                     |
| 6   | Reachable when closed | The background process, on three platforms, and starting at login                                         |

Slices 1 to 5 are released together. Slice 6 stands alone.

## 6 · Typing takes control

Decided by the owner on 2026-12-22, with the frames: typing on another computer takes control of its
terminal, with no **Take control** button, and typing there takes it back. The computer bar says when
another device is typing. This replaces 35 §3's and 44 §4's rule that typing alone never takes it, for
the desktop. It is built with slice 4.

## 7 · Slice 1: the server

Built on 2026-12-22, as protocol minor 17. Nothing changes for anyone until the later slices use it.

- **One sign-in for both.** A device of kind host or computer registers as a host, syncs, sends
  notices, and opens channels to other hosts (`DeviceKind::is_computer`). A phone still registers
  nothing.
- **`POST /v1/hosts/{host}/access`**, with the scopes asked for, is a request with no code. It answers
  with the grant in force or the request still waiting when there is one, so a client may ask each
  time it starts. Otherwise it records a request and tells the host as a pairing does. A request nobody
  answered in five minutes can be made again. One device may ask 60 times a minute.
- **A refusal stays one.** When the last answer was a no, or access was taken back, asking is
  refused, and only a code from that computer lets the device in. Otherwise a host that approves by
  itself would undo its person's no. The server cannot tell whether the host or the device took the
  access back, so forgetting a computer needs a code as well. A device that signs in again is a new
  device and may ask: keeping one out for good is removing it from the account.
- **`devicesChanged`** goes to every host of the account with a link open when a device signs in or is
  signed out, across the server's instances. It names nobody: the host reads `GET /v1/devices`. A host
  from before ignores it.

**Changed from the plan:** the phone is not told by push yet. A phone app from before this shows an error
when it opens a notice of a category it does not know, so that notice comes with slice 5, whose app
knows it.

Checked on the memory store and on Postgres: `crates/server/tests/pairing.rs` (asking, asking again, a
refusal, a lapsed request, one sign-in both ways), `relay.rs` and `relay_instances.rs` (who is told, and
through another instance), `isolation.rs` (another account's host is not found).

## 8 · Slice 2: the host

Built on 2026-12-22, in `remote_host::account`, so the app and `yardsort-host` behave alike.

- **`remote.ask_first` in the settings file.** Only a `false` that was written lets devices in. Absent,
  or in a file that cannot be read, the computer asks. A new sign-in writes `false` unless something
  was chosen before; signing in again as a host from before there was a choice writes nothing, so that
  computer goes on asking.
- **Letting in** gives the device what it asked for that a host gives, typing and workflows included, on
  every project, through the same decision and the same local record as a person's answer. It is tried
  three times over twelve seconds, since the relay tells of a request once. When the link comes up the
  host looks for requests it missed, so a device that asked while the computer slept is let in when it
  wakes, if the request has not lapsed.
- **`devicesChanged`** makes the host drop the devices the server no longer lists, and close their
  channels. Until now that waited for somebody to open Settings → Remote.
- **Bringing the record in line and answering a device take turns.** A device signing in causes both at
  once, and a list read before the answer took the device straight off again.
- **The person is told**: the app's status bar and a desktop notification; `yardsort-host` prints it to
  its log, and `pair` and the dashboard say it.
- **Turning asking off is guarded** in `yardsort-host` as pairing is. Turning it on is not, and works with
  the host stopped. `pair --review` refuses unless the computer asks first, and stops when it no longer
  does.
- **Another computer whose one sign-in is a host** counts as a computer on a channel here, so it is not
  refused as a host's token is. Whether a computer may answer workflows, as a phone may, was left open (section 10).

Left for slice 3: a device limited before keeps its limits until it pairs again, since clients read what
they may do from the server's copy of the grant. Moving a desktop from asking to letting in, and saying
so once, is that slice's too.

Checked in `crates/server/tests/one_sign_in.rs`, with the real server and relay and a host signed in
through `remote_host::account`.

## 9 · Slice 3: the desktop's sign-in

Built on 2026-12-22, in `remote_host::computer` and `remote_host::computer::one`.

- **One sign-in is kept in one of two places.** `remote_host` when the account's devices may use this
  computer, whose session also reaches the others; `remote_computer` when it only reaches. The switch
  moves the row and the session between them, so neither way needs the browser. A refresh credential
  works once, so a move copies it under its new name, changes the record in one step, then forgets the
  old name: a crash on either side leaves a record that names a good credential.
- **Moving from two** happens at the first listing that reaches the server, and again at each until it is
  done. In one account the host's stays and the client device is signed out. In two, or at two servers,
  nothing changes until the person says. One that is signed out already does not count. A server below
  minor 17 leaves both.
- **From asking to letting in, once.** `remote_host.opened` says whether a computer was signed in before
  there was a choice, was moved and is to be told, or is settled. It is not moved while its settings
  cannot be read, or where something was chosen.
- **Asking the others** is done once for each computer on the account that is online and was not asked,
  and never against an older server. A lapsed request is asked again at the next start or by **Ask again**.
- **The list of devices** joins the server's devices with its hosts: `HostSummary` gained `device` and
  `online`. A host whose device was signed out is no longer listed.
- **Export and delete** work for either kind of sign-in.

**Found on the way.** A computer asks by itself, so entering a code as well left two requests, and taking
back the one answered left the other waiting. A code now answers the request that waits, and what was
asked last decides (`ControlService::pair`, `ask_access`).

**`yardsort-host pair` and the dashboard heard only what was asked while they ran**, since the relay tells
of a request once. A computer now asks by itself, often before anyone is at the other end, and its
request would have lapsed unseen. Both now ask the server who waits as they begin. Review mode is a `pair`
too, so it answers such a request within its one project, as it does one with a code.

**What a person may trip on:**

- The switch off removes the host at the server, so project sync stops and has to be linked again. The
  confirmation says so.
- After the move from two, a computer that asks first has to let this one in again: the device it knew
  was the client one.
- A computer that was only a client is not made reachable by the update.

**Not here:** "Stay reachable when Yardsort is closed", in the design's settings frame, is slice 6's. The
phone still needs a code until slice 5. No default server is built in.

Checked in `crates/server/tests/one_sign_in_desktop.rs`, with the real server and relay and computers
signed in as the app is.

## 10 · Slice 4: the sidebar, and typing

Built on 2026-12-22, in the window (`ComputersTree`, `ProjectRows`), `remote_host::computer::terminal` and
`pty_host::control`.

- **One list.** This computer's rows are the ones it had, under its name, and it always folds. Every
  computer on the account is listed, also one that refused or has not answered: it has no rows, and
  pressing it opens Settings → Remote. A search shows a computer it names whole, and otherwise only the
  projects it matches. The **+** stays in the heading, adding a project here; the frame left it out.
- **Only typing takes control**: keys, pastes and dropped paths. What xterm says by itself does not:
  focus, the mouse, and its answers to a program's questions (`typedPart`). In a full-screen program
  xterm turns the wheel and Alt+click into arrow keys, so both are off until this computer has control.
- **From the person there, too.** `TakeOver::Anyone` takes control from `Local`, and `serve` gives it
  only to a computer. A phone is refused for the 30 seconds it was (27), since its owner is away from
  both. A daemon from before this ignores the new field and refuses, so no protocol number changed, and
  the window then says to type again once they stop.
- **No half lines.** When control is lost or refused in the middle of typing, the rest of that stretch
  is dropped, and typing takes control again after a pause of a second. Keys typed while the host
  answers wait, and go in order.
- **A loss is believed only once the host has named this computer as the holder.** A word sent before
  the lease was given, saying the person there has control, otherwise ended it as it began.
- **No Release.** Control lapses by itself, or whoever types next has it.

**Left out: another computer's workflows, tests, schedules and triggers.** Their views show this computer
only, and a computer still cannot answer another's workflow (the question slice 2 left). Each needs its own
view of what is on the other computer, so it is work of its own after this plan's slices.

Checked in `crates/server/tests/computer.rs` with the real server, relay and a real shell, in
`serve/tests.rs` for who may take it from whom, and in the app off screen against a `yardsort-host`: typed
there, taken by the stand-in phone, and typed back.

## 11 · Slice 5: the phone

Built on 2026-12-22, in `apps/mobile` (`accounts.ts`, `ui/computers.tsx`, `app/account.tsx`) and the server's
`notices.rs`. The Figma page has no phone frames: the screens use the app's own rows and buttons.

- **Reading the computers asks them.** `Accounts.computers()` asks each computer that has no grant for
  this phone, once at a time however many screens read it, and never one that is away. A request nobody
  answered is asked again once per start of the app, and otherwise when its row is tapped. This is the
  desktop's rule (§9).
- **Every computer is in the list**, with why it cannot be used: waiting, unanswered, refused, taken
  back, offline or could not be asked. The list is read every 2 seconds while one waits, and every 15
  while one is outside it or the account has none yet.
- **No Cancel on a request the phone made by itself.** The server counts a request taken back as a no,
  so cancelling would lock the phone out until a code.
- **The code stays reachable while it could help**: some computer is outside the list, or gives the phone
  less than it asks for. Review mode depends on it.
- **A device is removed from the phone too**, not only from a computer.
- **A server before minor 17** names no device for a host. The phone then shows what it did: the
  computers it was paired with, and pairing for the rest.
- **The notice that a device joined** is made as the sign-in is answered, and is not a reason to fail one.
  It names no device, since Apple and Google carry it. The phone that signed in has no push token yet,
  so it is not told of itself. Phones whose app is older are not told either (40, Preferences).

Checked against the real server in `apps/mobile/test/lib/pairing.test.ts`, in the screens' tests, and on
both stores in `crates/server/tests/notifications.rs`. In the Android emulator against the stand-in: signed
in, asked without a code, let in, taken back, and the question **Remove** asks. Not yet on a real phone, nor
with a real push.
