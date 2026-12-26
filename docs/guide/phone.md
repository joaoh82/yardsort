# The phone app

> **Invite only for now.** A small group is trying the app, and it will be in the app stores in a
> few weeks. To try it before then, [write to us](mailto:hello@yardsort.sh). It is part of
> [Remote](remote.md), which is still under development: expect it to change.

![The phone app: a computer's workspaces with their pull requests, a workspace's conversation and its pull request's checks, a conversation as a chat, and an agent's permission question](../images/phone.png)

Yardsort on your phone reaches the agents on your computer. See what each workspace is doing, read a
conversation, answer what an agent asks, and start new work, away from your desk. The agents run on
the computer, not on the phone, so they keep going whatever happens to the connection.

## What you can do with it

- **See a computer's workspaces.** Each project with its workspaces, their branches, how many
  agents are running and each one's pull request. A project folds to put its workspaces away. See
  [A computer's workspaces](remote.md#a-computers-workspaces).
- **Read a conversation as a chat.** What you asked, the agent's steps folded to one line, and what
  it wrote back, in one column at the phone's width. Type a message, stop the agent, or give it a
  picture. Select any of it, or **Copy** a whole reply, message or block of code. **Terminal** shows the terminal itself. See [Chat on the phone](remote.md#chat-on-the-phone).
- **Answer a permission question.** When Claude Code asks to run a command, the chat shows it with
  **Allow once** and **Deny**. See
  [When an agent asks for a permission](remote.md#when-an-agent-asks-for-a-permission).
- **Let a smoke test run.** A test that waits for your approval shows its steps, with **Run** and
  **Don't run**. See [When a smoke test waits for you](remote.md#when-a-smoke-test-waits-for-you).
- **Follow and merge pull requests.** A badge on each workspace, a card with the checks by name
  and the review, and a list of the open, merged and closed ones over every project. **Merge…** on
  a workspace's own pull request merges it on the computer, at the commit you were shown. See
  [Pull requests on the phone](remote.md#pull-requests-on-the-phone).
- **Start work.** A new workspace, another agent in one you have, or a conversation that ended,
  resumed. See [Starting work from the phone](remote.md#starting-work-from-the-phone).
- **See what waits, in one list.** The bell opens **Notifications**: what needs you and what
  finished while you were not looking, on every computer the phone can reach. A computer's row
  says how many, and its workspaces are marked. Opening a finished row marks it seen on the
  computer too. See [Notifications](notifications.md#on-the-phone).
- **Be told when something needs you.** A task that moved, a review, a failed run, an agent or a
  workflow waiting for an answer, an agent that finished while nobody looked, or a new device on your
  account. The notification opens that item. See [Notifications](remote.md#notifications).
- **Export your account.** Settings → Your account saves everything the server keeps of it as a
  file, never a credential. See [Exporting your account](remote.md#exporting-your-account).
- **Delete your account.** Settings → Your account → Delete my account removes everything the
  server keeps of it, for every device, after you type delete and sign in again. Nothing on your
  computers is deleted. See [Deleting your account](delete-account.md).
- **Privacy policy.** Settings → Privacy opens
  [Yardsort's privacy policy](https://www.yardsort.sh/privacy/) in the browser.

## What it needs

1. **Yardsort on your computer, signed in** to a Yardsort server in **Settings → Remote**, with
   **Let my other devices use this computer** on, as it is once you sign in. See
   [Turning it on](remote.md#turning-it-on).
2. **The app on your phone**, signed in to the same server, as the same account. Its server address
   starts as Yardsort's own, `https://remote.yardsort.sh`; type over it to use another. The phone's
   account screen shows the account it signed in to, and **Settings → Remote** on the computer shows
   its own: they must match. Each sign-in asks which account to use, so a browser left signed in as
   someone else does not choose for you.

That is all: every computer on the account shows on the phone's account screen, and lets the phone in
within a few seconds. See [Your computers and devices](#your-computers-and-devices).

The phone reaches your computer through that server. **Whoever runs the server can see what passes
through it**, so use one you run yourself or one run by someone you trust with that: see
[What the server can see](remote.md#what-the-server-can-see).

A Linux server with no screen can be the computer your phone reaches too: see
[A computer with no screen](headless-host.md).

## Your computers and devices

The account screen lists every computer on your account. One the phone can use says whether it is
online, and opens. One it cannot use yet says why:

- **Waiting for its answer.** The phone has asked. If that computer is set to
  [ask first](remote.md#asking-first), say yes there, and choose whether the phone may only watch or
  also type, and which projects it reaches.
- **It asks first, and nobody answered there in time.** Tap it to ask again.
- **Offline.** The phone asks once the computer is back, while the account screen is open or when you
  open it.
- **It said no to this phone**, or **it no longer lets this phone in**. The phone does not ask again by
  itself. Tap it and enter [a code that computer shows](remote.md#pairing-with-a-code). It says the
  same after you choose **Unpair** on the phone.

**Pair with a code** shows only when a code could help: for a computer in that list, or one that lets
the phone only watch or reach some projects. Until the server you use is updated, it is how every
computer is added.

Under them is every device signed in to the account. **Remove** signs one out, after asking you: it
uses none of your computers from then on, and comes back only by signing in again. When a new device
signs in, a phone that gets [notifications](remote.md#notifications) is told, and the notification
opens this list. If the device is not yours, remove it and change your account's password.

## Accessibility

- **Screen readers.** Every button, switch and field says what it is to VoiceOver and TalkBack, and
  headings are marked as headings. A problem a screen shows is marked as an alert, and TalkBack
  reads it out when it appears.
- **Text size.** Every word in the app grows with the phone's own text size, apart from the
  terminal, which keeps its columns so a program's screen still lines up. Chat shows the same
  conversation in text that grows.
- **Contrast.** Text is at least 4.5:1 against what it is drawn on, in the light and the dark
  theme.
- **Light or dark** follows the phone, or what you pick in Settings.

## Where to get it

Not in the app stores yet. It is invite only while a small group tries it, and it will be in the
stores in a few weeks. [Write to us](mailto:hello@yardsort.sh) if you would like to try it early.

The app is open source, like the rest of Yardsort. Its code is in
[`apps/mobile`](https://github.com/joaoh82/yardsort/tree/main/apps/mobile), under the MPL-2.0.
