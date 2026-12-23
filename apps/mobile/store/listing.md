# The stores' listing: draft

The words for the App Store and Google Play, for the owner to read and change before submitting
(46 §16). Every claim is one the [phone guide](../../../docs/guide/phone.md) makes and the app
does; none is about price, since the app sells nothing (46 §3, question 4). Counts are each
store's limit.

## Both stores

**Name** (30): `Yardsort`

**Support URL**: `https://yardsort.sh/docs/guide/phone` · **Marketing URL**: `https://yardsort.sh`
· **Privacy policy URL**: `https://yardsort.sh/privacy/`
([the policy](../../../docs/privacy/policy.md)).

**Category**: Developer Tools (App Store), Productivity (Play). **Age**: 4+ (App Store), Everyone (Play),
and the target audience 18 and over: it is for developers.

## App Store

**Subtitle** (30): `Your coding agents, anywhere`

**Promotional text** (170): `See what each of your coding agents is doing, answer the one that
asks, and start new work, from your phone. The agents keep running on your computer.`

**Keywords** (100, comma separated): `coding agent,ai agent,terminal,git,worktree,pull request,
developer,remote`. No other company's product names: Apple refuses them in keywords.

## Google Play

**Short description** (80): `The coding agents on your computer, from your phone.`

## Description (both, 4000)

Yardsort runs coding agents side by side on your computer, each in a git worktree of its own. This
app reaches them from your phone.

The agents keep running on the computer, not on the phone, so nothing stops when the connection
does. The phone is a window on them, and a way to answer.

• See every workspace on a computer: its branch, how many agents are running, and its pull
request.
• Read an agent's conversation as a chat, its steps folded to one line, or open the terminal
itself. Type a message, stop the agent, or give it a picture.
• Answer a permission question when an agent asks to run a command: Allow once, or Deny.
• Follow pull requests with their checks and reviews, and merge one on the computer, at the commit
you were shown.
• Start a new workspace, another agent, or resume a conversation that ended.
• One list of what needs you and what finished while you were away, on every computer, and a
notification when something does.

The computer decides what the phone may do: it lets the phone in only after you say yes there, and
chooses whether it may watch or also type, and which projects it reaches.

Needs Yardsort on a computer (macOS, Linux or Windows), with Remote turned on, and an account on a
Yardsort server: the managed one, or one you run yourself. Yardsort is open source.

You can export everything the server keeps of your account, or delete it, from the app.

## Review notes (App Store and Play)

The app needs a computer to reach. For review:

1. **An account**: a review account on `https://remote.yardsort.sh`, made by the owner at its
   identity provider, its email and password given here. **[The owner fills these in.]**
2. **A computer**: the owner keeps a headless host signed in to that account for the review's
   length, with a demo project, running `yardsort-host pair --review <demo project> --page <address>`
   ([review mode](../../../docs/guide/headless-host.md#review-mode-for-app-store-reviewers)). It lets in,
   without anyone answering, every device signed in to the review account, to watch the demo
   project.
3. **Pairing**: sign in to the app at `https://remote.yardsort.sh` (the address the app starts with
   from 0.1.19) with the review account. The demo computer lets the phone in within a few seconds,
   with no code. If it does not, tap **Pair with a code** (**Pair a computer** in a build from
   before the single sign-in), and scan or type the code shown at **https://review.yardsort.sh**.
   That page only shows the pairing code; it is not a server, and the app gets a 404 if pointed at
   it. It always shows a code that works, and a new one once it is used, so each reviewer's device
   can pair.
4. **Deleting the account**: Settings → Your account → Delete my account, or
   `https://remote.yardsort.sh/account/delete`. Please use a second review account for this, as it
   cannot be undone.

The camera is used only to scan the pairing code a computer shows. Notifications are asked for in
Settings → Notifications, never on first launch.
