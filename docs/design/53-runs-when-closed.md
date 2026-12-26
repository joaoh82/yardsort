# 53 · Workflows, tests, schedules and triggers with the window closed

Planned on 2026-12-24. [52 §9](52-reachable-when-closed.md) left this for next: a computer stays reachable
with Yardsort's window closed, but only the window carries out workflow runs, smoke tests, schedules and
triggers. `yardsort-host`, which has no window, gets them with it.

## 1 · What there is to build on

The rules are in the core already and know nothing of a window: `workflow::driver`, `smoke::runner`,
`schedule::fire`, `trigger::fire` and `trigger::watch`. What is in the app is the four threads that call them,
about 1,100 lines in `src-tauri/src/{workflows,smoke,schedules,triggers}/mod.rs`, and it takes three things from
Tauri: telling the window something changed, showing a desktop notification, and finding the shared state. The
commands behind the views stay where they are. That is less than 52 §5 guessed.

`remote_host::windowless` has the rest: the store, the settings, the login environment, the daemon and its events.

## 2 · What does not survive a change of hands

As it was before slice 2, which built the last column.

The window and the keeper take turns with a profile, so whatever one is doing, the other must be able to go on
with. Opening Yardsort must never spoil a run.

| What                                           | When its process goes                                                                 | What this plan does                                                                    |
| ---------------------------------------------- | ------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| A workflow run                                 | Carries on: it is rows, and the next process reads them                               | Nothing more                                                                           |
| A workflow step being done, as an agent starts | Fails, rather than being done twice                                                   | The one that lets go finishes the pass it is in first                                  |
| An agent that went quiet during the change     | Missed, unless its harness reports turns: the quiet is an event nobody heard          | The daemon says when a session's last stretch of work ended, and the next process asks |
| A one-time approval code                       | Replaced, as it was only in memory, and told of again                                 | The same                                                                               |
| A smoke test                                   | Ended as interrupted: it is a thread in the process, and its servers are its children | A process of its own for each run (section 3)                                          |
| A result waiting to be typed into a busy agent | Lost                                                                                  | Kept in the store                                                                      |

## 3 · A smoke test in a process of its own

The app's executable re-run with a flag, as the daemon and the keeper are; `yardsort-host` does the same with its
own. It opens the store itself, as a run's thread did, and holds a lock file of its run for as long as it
lives. Whoever has the profile starts it, and tells the window of its progress from the rows and the output files.

Only a run whose lock nobody holds is ended as interrupted, and that is looked for at every tick, not once at the
start. So a test goes on when the window closes, and when it opens. On Windows the servers it starts are in its job
object, not the window's.

As built:

- The login environment goes to the process over its standard input: it holds the user's own variables, and any
  program can read another's arguments.
- The process refuses to run for another version than its own. An update may have replaced the executable, and the new
  one would bring the database up to date under a window that cannot read it then.
- A run whose process cannot be started, or ends without taking it, is carried out on a thread, as every run once was.
- On Windows the installer ends every process of the executable it replaces, so an update there ends a run.

## 4 · Who drives

Whoever has the profile's lock: the window, the keeper or `yardsort-host`. One at a time, as now, so nothing fires
twice. `Holder::App` stops being the only one `ys` queues for; the Floor Manager's question still needs the window,
since only a person answers it.

- **Approving and answering** with no window is done from a phone, which can do both already: the keeper and the
  host give it the same `WorkflowGate` and `TestGate` as the window does. On a headless host the operator can too,
  with a `yardsort-host` command guarded as `pair` is, so that an agent there cannot approve its own test.
- **Being told.** The Notifications list and a phone's notifications work as they do. The keeper also shows the
  desktop notification the window would have, since the person may be at the computer. A headless host shows none.
- **A missed time** is still one noticed more than five minutes late, which now means the computer was off, asleep
  or logged out.
- Nothing here wakes a computer.

## 5 · When the background process runs, and turning it off

Today it runs only on a computer the account's other devices may use. It will also run
on one with a schedule or a trigger that is on, or a run under way, and goes when there is none of these. A second
switch, **Run schedules, triggers and workflows when Yardsort is closed**, in **Settings → General**, on from the
start and told once to a person who has any. Either switch keeps the process; each decides only its own half.

**Closing the window** already asks when agents are working. It gains a line when a run is under way: it carries on.
**Stop them** cancels the runs under way too, workflows and tests. Today a stopped agent fails its step the next
time Yardsort opens; with the process there the run would go on at once, and could start another agent. Schedules
and triggers stay on.

## 6 · Slices

1. **The drivers leave the app.** One module in the core that owns the four threads, with a small trait for what
   changed and what to tell. The app uses it and behaves as before. **Built**: `yardsort_core::drivers`, whose
   `Home` the app is in `src-tauri/src/drivers.rs`.
2. **Nothing lost in the change of hands.** The table in section 2: the test's own process, the daemon's last burst,
   results kept in the store, and letting go between passes. **Built.** A pass that a slow forge holds up is given five
   seconds as the window closes. The daemon has to be of this version to remember a session's last work: one an
   update left running does not, and is then as before.
3. **The keeper and the host drive.** `ys` queues for them, a phone approves and answers, the host's command, and the
   desktop notification. **Built.** The holder's word beside the lock also says whether it carries work out
   (`presence::carried_out`), so `ys` is right about a host or a keeper from before this, and about one with the
   switch off. The host's command is `yardsort-host waiting`: tests to approve, approvals, questions and a test's
   `manual` steps. A decision is for what was shown, a test's file by its hash and a workflow's step by its attempt.
4. **The switch**, the start at login, the closing question, the guides, and a smoke test that closes the window in the
   middle of a run and opens it again. **Built.** A keeper is started as soon as there is work and then left waiting,
   since more may come: with the window gone it looks for itself whether there is any, every two seconds while no
   device may reach it. The login entry is there for a schedule or a trigger, not for a run under way alone.
5. **On a real computer.** **Closed passed**, on Linux with 0.46.1 on 2026-12-26: a smoke test on a schedule of every
   15 minutes, with the window closed for 27 minutes. Both times that fell in it fired on their minute and passed, and
   the computer was reachable again 1 s after closing and 3 s after opening. The same after a restart with the window
   not opened, and across a sleep, are not tried: the owner closed the slice without them, to be seen in daily use.
   Neither are macOS, Windows and a schedule on `yardsort-host`.

Each has tests with real processes: a run carried across close, crash and open, and a schedule that fires once when
the change of hands falls on its minute. No server change. An older phone app works as it is.

## 7 · Decided

By the owner, on 2026-12-24:

1. **It works without Remote too**: the background process also runs while a schedule or a trigger is on, or a run is
   under way, with a switch of its own, on from the start and told once.
2. **Stop them** cancels the workflows and tests in progress as well.

## 8 · Not in this

Seeing another computer's Workflows, Tests, Schedules and Triggers in this one's window: each needs a view of its own.
