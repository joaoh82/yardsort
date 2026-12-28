# 52 · Reachable when closed

_Planned on 2026-12-23, as slice 6 of [One sign-in](51-one-sign-in.md), and answered by the owner the
same day (section 9)._

## 1 · Why

The link to the server's relay lives in the app's process ([27](27-remote-r2.md) §9). Closing the window
ends it, and the computer shows as offline while its agents carry on in the terminal daemon. A crash of
the window does the same: on 2026-12-23 one at 04:28 would have taken the owner's computer offline until
somebody sat down at it.

Decided on 2026-12-22 (51 §2): a computer stays reachable when Yardsort's window is closed, and from
login.

## 2 · What there is to build on

- **`yardsort-host serve` is this, without a window.** It connects to the profile's daemon, settles the
  records, drains the activity inbox, keeps the Notifications list, holds the link and syncs. What it
  shares with the app is in `remote_host::account` and `yardsort_core::runtime`. Its own part was the
  `Home` it gives them and its start, which slice 1 made shared. Its crate is a stub on Windows, for its
  control socket and signals.
- **One process per profile already holds the sign-in.** `app.lock` (`presence.rs`) is taken by the app or
  by `yardsort-host`, never both, and the operating system lets go of it however the process ends.
- **A new copy already knows how to ask for the profile.** It writes `app.show` and goes on trying the
  lock (`one_copy.rs`). A holder that answers by letting go of the lock, and leaves the file alone, hands
  the profile over with no change to the copy that asks, an older release's included.
- **The executable already runs as something else**: `--yardsort-daemon`, detached from the app that
  started it on all three systems.

## 3 · Handing the link over

51 §4 put the link in a background process for good, with the window asking it for everything. **This plan
changes that: the window holds the link while it is open, and a background process, the _keeper_, holds
it while it is not.**

|                     | The keeper always holds it                                                                            | The two take turns                                                     |
| ------------------- | ----------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------- |
| What moves          | About 50 commands (Remote, sync, other computers), the terminals there, and the notices to the window | Nothing in the window                                                  |
| New protocol        | One between window and keeper, kept compatible across updates                                         | None: a lock and a file                                                |
| Opening and closing | Nobody notices                                                                                        | A device loses the link for a few seconds and connects again by itself |
| A window crash      | Nobody notices                                                                                        | The same few seconds                                                   |
| Two at once         | Prevented by the lock                                                                                 | Prevented by the lock                                                  |

Terminals are in the daemon, so nothing running is lost in those seconds. How long they are is measured in
slice 2; the aim is under five.

**The sign-in survives the change of hands.** A refresh credential works once, and each new one is stored
as it arrives, so the next holder resumes from the store. A holder that lets go finishes a refresh in
progress first. One that crashes between the server's answer and storing it leaves a spent credential,
which the server answers once more within 30 seconds (27 §21). The keeper takes over well inside that.

## 4 · The keeper

`yardsort --yardsort-keeper <data dir> <settings.toml> <name>`: the app's own executable, before Tauri is
touched, as the daemon is. No window, no webview, no tray icon. It is `remote_host::keeper`.

1. It waits for `app.lock`. The wait is the operating system's, so it costs nothing while the window is
   open, and it ends the moment the window closes or crashes.
2. With the lock, it reads the settings again. With Remote off, sharing off or the switch in section 6
   off, it exits. Otherwise it opens the store and serves, as `yardsort-host` does.
3. When `app.show` appears, it closes the link and the store, lets go of the lock and exits. It leaves the
   file, which the window removes once it has the lock.

**Each window that keeps a link starts a keeper of its own**, so nobody who does not use Remote has one. So the keeper is always the build of
the window that was last open, and the store is never open in an old build while a new one migrates it. A
second lock, `keeper.lock`, keeps it to one per profile, and `keeper.newest` holds the name of the one the
last window started. A new window can get the profile ahead of the last one's keeper, which then still waits,
as the earlier build: when it gets the lock it finds another's name, and gives way.

**What it does when something is in the way:**

- A window asked in the moment the keeper took the lock: it lets go again without opening anything. An
  `app.show` older than 20 seconds was left by a copy that is gone, and does not count.
- The daemon goes away, as it does about three seconds after **Stop them**: the keeper starts again in place,
  with a daemon of its own.
- The daemon or the credential store does not answer: it tries again every 30 seconds.
- The database or `settings.toml` is there and cannot be read: it tries again for five seconds, then exits
  and says what was wrong. It never goes on with default settings, since the file may say not to. Seen once,
  with the database, in CI on Windows, as the window before was closing. A database that is gone, or that a
  newer Yardsort has upgraded, is not waited for.
- The server signed the computer out: it exits, and the window says so when it opens.

What it says goes in `remote.log` with the window's lines, each beginning `keeper:`.

`presence::Holder` gains `Keeper`. To `ys` it means what `Host` means: workflow runs are not carried out
now, and the message says to open Yardsort.

With `YARDSORT_NO_DAEMON` there is no keeper: the terminals died with the window.

## 5 · What works while the window is closed

**Works**, as on a headless host: seeing projects and workspaces, watching and typing in terminals,
starting and resuming agents, Chat, changes, commits, pull requests and merging, the Notifications list,
sync, and letting the account's devices in.

**Does not**: workflows, smoke tests, schedules and triggers, which run only while the app is open today.
A device cannot approve or answer one either until the window is open. Their drivers live in `src-tauri`
(about 4,200 lines, with some 80 uses of Tauri's `AppHandle`), so moving them is work of its own (section
9).

**A computer that asks first** has nobody to ask. The request waits at the server and shows when the window
opens, as it does for one that was offline.

**A device let in with nobody there** is written to `keeper.let-in` in the profile, and the next window shows
it as it shows one that got in while it was open: 51 §2 makes that notice how a stranger is seen.

**The dashboard**, off in the app unless turned on, stops with the window as it does today.

**Nothing here wakes a computer.** Asleep, it is offline. After a restart it is offline until somebody logs
in, because the sign-in is in the credential store that login unlocks.

## 6 · Starting at login, and turning it off

**Settings → Remote** gains **Stay reachable when Yardsort is closed**, under the switch that lets other
devices use this computer, and shown only with that on. It is on from the start, since that is what was
decided; a computer that updates is told once, in the notice slice 3 of 51 already has a place for.

It is `stay_reachable` under `[remote]`. Absent, the computer stays reachable and its person has not been
told, so the notice needs nothing kept in the database; either answer to it writes the setting, and a new
sign-in writes `true`, since the switch is in view. With a settings file that cannot be read, nothing takes
over: it may say not to.

On, the app writes one entry for its own user, and rewrites it at each start in case the app moved:

| System  | Entry                                                           | Runs                                     |
| ------- | --------------------------------------------------------------- | ---------------------------------------- |
| Linux   | `~/.config/autostart/dev.yardsort.app.keeper.desktop`           | `$APPIMAGE` when it is one, else the app |
| macOS   | `~/Library/LaunchAgents/dev.yardsort.app.keeper.plist`          | The program inside the app               |
| Windows | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, one value | The app                                  |

The entry is the program and `--yardsort-keeper`, with no paths of the profile: the keeper finds them as the
app does. It exits at once when some program has the profile already, since a window starts a keeper of its
own. The value on Windows is called `Yardsort`, which Tauri's NSIS uninstaller removes. An entry a desktop's
own settings turned off (`Hidden=true`, `X-GNOME-Autostart-enabled=false`) is left as it is.

Not a systemd user unit on Linux: one can start before the desktop session, when the credential store is
still locked. A desktop that ignores autostart entries gets the keeper the first time Yardsort is opened.
Either way the keeper goes on trying a credential store that does not answer. One that is there and gives
nothing away was locked, and its person asked for the password: they are asked once, and then not until the
window opens, since the link would otherwise ask every 15 seconds.

Not Tauri's autostart plugin: it starts the app itself, and this needs the entry written, checked and
removed without a window. A profile named by `YARDSORT_DATA_DIR` never writes an entry, so tests and
development builds leave a person's login alone.

Off removes the entry and ends the keeper that waits. Signing out or turning sharing off does the same.

**Closing the window says so.** The question asked when agents are still working gains a line: this
computer stays reachable from your other devices. **Stop them** still stops the agents. With no agents
running the window closes without a word, as now. There is no tray icon: GNOME shows none without an
extension, so it could not be the place people rely on.

## 7 · Updates

- **In the app:** the window ends its keeper between the download and the install, and before it restarts.
  The keeper is only waiting then, so nothing is cut short. The new window starts a new one.
- **Windows:** Tauri's installer force-stops every process running the app's program file. That takes the
  keeper too, which is harmless, since the store and the credentials are written as they change.
- **A package manager** replaces the files under a running keeper. It carries on as the old build until a
  window opens. Before it takes the lock it compares the database's version with its own, and exits if a
  newer build has upgraded it.
- **Uninstalling** leaves an entry that points at nothing, which each system ignores. The guide says how to
  remove it.

## 8 · Slices

1. **A host with no window, shared.** Built on 2026-12-23. What `yardsort-host` answered devices with and
   how it started moved from `crates/host` to `remote_host::windowless`, which has nothing that is only
   Unix's. `yardsort-host` keeps its control socket, dashboard and signals around it, and behaves as
   before. Dropping a host now closes its store: the daemon's events used to keep it open, which did not
   matter to a program that then exits, and does to one that hands the profile over.
2. **The keeper and the hand-over.** Built on 2026-12-23. `one_copy` moved to the core, where both sides use
   it. `crates/remote-host/tests/keeper.rs` runs real processes against a stand-in server that takes each
   refresh credential once: close, crash (killed), reopen, two windows racing, a newer database, sharing off,
   terminals stopped with the window, and signed out at the server. Found on the way: letting go could cut
   a refresh short after the server had spent the old credential, which signs a computer out, so a refresh now
   runs to its end on its own. **The link's gap:** with the real app and a server on the same
   machine, a device was answered again 0.15 to 0.6 seconds after the window closed or was killed, and 0.4 to
   1.1 seconds after one opened, over eight rounds of the two. Over the internet the round trips to the server, and the
   device's own wait before it tries again, come on top. Waiting, the keeper has about 22 MB of its own in a
   development build; serving, 25 MB.
3. **From login, and the switch.** Built on 2026-12-23. The entries are `src-tauri/src/at_login.rs`, and
   `keeper::settle` there is what makes the entry and the waiting keeper follow the switch, the sign-in and
   the sharing. The smoke test `reachable-when-closed` closes the window, lets a phone in, kills the window,
   starts the keeper as a login does and turns it off. Found on the way: a locked credential store would have
   asked for its password over and over, and a device let in with the window closed was never shown.
4. **On real computers.** A login on each system, a sleep and a wake with the window closed, an update with
   the keeper running, and what it uses in memory. Begun on 2026-12-24, on the owner's Linux computer
   (Hyprland, the 0.44.0 AppImage), with a phone and the live server. Times are from `remote.log`:

   | What                                | The link was back                                                              |
   | ----------------------------------- | ------------------------------------------------------------------------------ |
   | The window closed                   | After 2 s, by the keeper                                                       |
   | A restart, and a login              | 7 s after the keeper started, 4 s after the network was up; no window was open |
   | The window opened                   | After 2 s, by the window                                                       |
   | A sleep of 8 hours, window **open** | 12 s after waking, 6 s after the network was up                                |

   The desktop ran the login entry through systemd, and nothing in the journal shows a password being asked
   for. Waiting, the keeper uses 26 to 27 MB (Pss). The owner closed the slice there. **Not seen on a real
   computer:** a sleep with the window closed, what the keeper uses while serving, macOS and Windows, and an update
   with the keeper running, which needs a release after 0.44.0.

   **Found there:** from a login entry the daemon starts inside the entry's systemd service, whose `OOMPolicy`
   is `stop`: one program killed for want of memory ends every agent. A launcher's scope has the same policy,
   so it was so before the keeper too. The daemon now gets a scope of its own (`own_scope` in the core), and
   `yardsort-host.service` says `OOMPolicy=continue`. `systemd-oomd` still ends a whole scope; only a scope for
   each terminal would change that.

No server change, no protocol minor and no phone build. It ships in a desktop release.

## 9 · Decided

By the owner, on 2026-12-23:

1. **The window and the keeper take turns** with the link. A device loses it for a few seconds when the
   window opens, closes or crashes, for much less that can break than a process that always holds it.
2. **Schedules, workflows, triggers and smoke tests still run only with the window open.** Moving them is
   as much work again. It comes next, and `yardsort-host` gets them with it.
