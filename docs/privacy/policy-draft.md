# Privacy policy: draft

> **Draft for counsel; not in effect.** Written from [what Yardsort keeps](data.md) on 2026-11-29
> for the owner and counsel to change, complete and publish (46 §3, question 9). Not published
> anywhere, and not rendered on the website. Everything in **[brackets]** is for the owner and
> counsel to fill in; everything else is a statement of fact about the service that has to stay
> true, and data.md is where it is checked.

---

# Yardsort privacy policy

_Last updated: [date of publication]_

This policy covers the managed Yardsort service at `remote.yardsort.sh` and its sign-in at
`auth.yardsort.sh`, and the Yardsort apps when they are signed in to it. It is provided by
**[legal name of the operator]**, **[address]** ("we"). Questions: **[contact email]**.

## The short version

- Yardsort on your computer works without an account. You have one with us only if you turn on
  Remote and sign in to our service.
- We keep what the service needs to work: your sign-in, your devices and computers, what your
  computers sync, and how much you use it. We do not sell it, share it for anyone's own use, show
  ads, or track you across other apps or websites. There is no analytics or crash reporting of
  ours in the apps. On Android, Google's code scanner sends Google its own diagnostics (below).
- What you send between your phone and your computers (terminal input, chat, pictures) passes
  through our server and is not stored.
- You can export what we keep about your account, and delete it, from the app or the web.

## What we collect, and why

| What                                                                                                                                                                 | Why                                                          | How long                                                                                                                                                        |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Your email address, your name, your password (hashed), and each sign-in's IP address and browser, at our sign-in service                                             | To sign you in, and to email you a code                      | Until you ask us to delete your sign-in; see below for what stays                                                                                               |
| Your account's id at the sign-in service                                                                                                                             | To know which account is yours                               | Until you delete your account                                                                                                                                   |
| Each phone and computer you sign in: its name (a phone suggests its own, which often includes yours), its kind and platform, when it was last seen                   | To show and manage your devices                              | Until you delete your account                                                                                                                                   |
| Which phones may reach which computers, and for which projects                                                                                                       | To let only your phones in                                   | Until you delete your account                                                                                                                                   |
| Push tokens from Apple or Google, and your notification settings                                                                                                     | To send the notifications you turned on                      | Until the token changes, you sign the phone out, Apple or Google says it lapsed, or you delete your account; turning notifications off stops what is sent to it |
| What your computers sync: project names and git remote addresses, notes (their text and who wrote them), workspaces with their branches and the tasks linked to them | To show them on your other computers                         | Until you delete them or your account                                                                                                                           |
| Daily counts of what you used: bytes relayed, connections, bytes synced, devices active                                                                              | To keep the service within its limits, and **[for billing]** | 400 days                                                                                                                                                        |
| Short-lived records: sign-in codes, pairing codes, notices on their way to a phone, a hash of your IP address to limit requests                                      | To run each of those steps                                   | Valid from a minute to 24 hours; some are removed only at the next one of their kind                                                                            |

We keep your IP address only as a short-lived hash, for about two minutes, to limit how often the
server is asked; such a hash of an IPv4 address could be reversed, so we do not keep it longer. We
do not store anything you send through the relay between your devices. That traffic is encrypted on the way to and from our server, but not end to
end: our server handles it as it passes and does not keep or read it.

## Deleting, and what stays

Deleting your account (in the app, **Settings → Your account → Delete my account**, or at
`https://remote.yardsort.sh/account/delete`) removes everything in the table above at once, apart
from your sign-in at our sign-in service, which we delete when you ask us to at **[contact
email]**. Nothing on your own devices is deleted.

What stays afterwards: a record of each revocation and of the deletion, holding only our own
internal ids for the account and its devices, computers and permissions, the reason given for a
revocation, and the time, so that restoring a backup cannot bring the account back; and hashes of your
devices' credentials, linked to nothing, for up to 90 days, so a device is told why it was signed
out. Database backups keep a deleted account for up to one day, then it is gone from them too.
When we delete your sign-in at our sign-in service, you can no longer sign in and it no longer
shows or uses your email and name. The service keeps its records as a history of changes that it
does not erase, so the entries that created your sign-in, with your email and name, and your
sign-ins' IP addresses and browsers, stay in its database.
**[Counsel: whether this is acceptable as it stands, or needs a retention period, a different
identity provider, or editing that history by hand.]**

## Who processes it for us

We use these providers to run the service, under their terms as processors, and give them nothing
for their own use:

- **Fly.io**: runs our servers, in Frankfurt, Germany.
- **Neon**: our databases, in Frankfurt, Germany (on Amazon Web Services).
- **Tigris**: the record of revocations and deletions.
- **Resend**: sends our sign-in emails. **[Located in the United States; transfer safeguards.]**
- **Apple** and **Google**: deliver notifications to your phone, with your push token.

**Google's ML Kit, on Android.** The Android app scans the pairing code your computer shows with
Google's ML Kit. The picture stays on your phone, but ML Kit sends Google details of the device and
the app, a per-installation identifier, and how the scanner performed, which Google uses to measure,
maintain and improve it and to detect misuse
([Google's description](https://developers.google.com/ml-kit/android-data-disclosure)). The iPhone
app scans with the system's own camera framework.

**[International transfers: the legal basis for any transfer outside the EEA.]**

## Your rights

**[Counsel: the rights that apply, e.g. under the GDPR: access, correction, deletion, portability,
objection, complaint to a supervisory authority; and the legal basis for each purpose above,
likely the contract for running the service.]** In practice: **export** what the server keeps of your
account from the app or the desktop (**Export my account's data…**: your email and name are our
sign-in service's, and we send them on request), **delete** it as above, and write to **[contact
email]** for anything else.

## Children

The service is for developers and is not directed at children under **[13 / 16]**.

## A server of your own

If you sign the apps in to a server that someone else runs, that server's operator, not us, is
responsible for what it keeps.

## Changes

We will post changes here and **[say how significant changes are announced]**.
