# Yardsort privacy policy

_Last updated: 30 December 2026_

This policy covers the managed Yardsort service at `remote.yardsort.sh`, its sign-in at
`auth.yardsort.sh` and its account page at `account.yardsort.sh`, the Yardsort apps when they are
signed in to it, and this website,
`yardsort.sh`. It is provided by **Nurt Tech** ("we"), who decides what is kept and why. Questions,
and any request about your data: **[nurttech@gmail.com](mailto:nurttech@gmail.com)**.

## The short version

- Yardsort on your computer works without an account. You have one with us only if you turn on
  Remote and sign in to our service.
- We keep what the service needs to work: your sign-in, your devices and computers, what your
  computers sync, and how much you use it. We do not sell it, share it for anyone's own use, show
  ads, or track you across other apps or websites. There is no analytics or crash reporting of
  ours in the apps. On Android, Google's code scanner sends Google its own diagnostics (below).
- What you send between your phone and your computers (terminal input, chat, pictures) passes
  through our server and is not stored.
- If you buy Pro, Stripe takes the payment. We never see your card.
- You can export what we keep about your account, and delete it, from the app or the web.
- This website counts visits, and records sessions only if you accept its cookies.

## The apps without an account

Yardsort on your computer keeps your projects, workspaces, agents and notes in its own database on
that computer and sends nothing to us. It asks GitHub whether a newer release exists. **Assist**,
if you set it up with your own key, sends what it works on to TypeSafe (`api.typesafe.ai`) under
your own agreement with them. The agents and tools you run in it reach whatever they reach, under
their own terms. None of that comes to us.

## What we collect, and why

| What                                                                                                                                                                                                                   | Why                                      | How long                                                                                                                                                        |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Your email address, your name, your password (hashed), and each sign-in's IP address and browser, at our sign-in service                                                                                               | To sign you in, and to email you a code  | Until you ask us to delete your sign-in; see below for what stays                                                                                               |
| Your account's id at the sign-in service                                                                                                                                                                               | To know which account is yours           | Until you delete your account                                                                                                                                   |
| Each phone and computer you sign in: its name (a phone suggests its own, which often includes yours), its kind and platform, when it was last seen                                                                     | To show and manage your devices          | Until you delete your account                                                                                                                                   |
| Which phones may reach which computers, and for which projects                                                                                                                                                         | To let only your phones in               | Until you delete your account                                                                                                                                   |
| Push tokens from Apple or Google, and your notification settings                                                                                                                                                       | To send the notifications you turned on  | Until the token changes, you sign the phone out, Apple or Google says it lapsed, or you delete your account; turning notifications off stops what is sent to it |
| What your computers sync: project names and git remote addresses, notes (their text and who wrote them), workspaces with their branches and the tasks linked to them                                                   | To show them on your other computers     | Until you delete them or your account. A deleted item leaves a marker holding only its id until you delete your account                                         |
| Which synced item changed, from which computer, and when: never its content                                                                                                                                            | To bring your other computers up to date | 90 days                                                                                                                                                         |
| Daily counts of what you used: bytes relayed, connections, bytes synced, devices active                                                                                                                                | To keep the service within its limits    | 400 days                                                                                                                                                        |
| Short-lived records: your email for the minute after you sign in (so the app can show which account it is), sign-in codes, pairing codes, notices on their way to a phone, a hash of your IP address to limit requests | To run each of those steps               | Valid from a minute to 24 hours; some are removed only at the next one of their kind                                                                            |
| If you buy Pro: your account's id at Stripe, your plan, whether the subscription is active and when it ends or renews, and the ids of the Stripe messages we have handled                                              | To give you what you paid for            | Until you delete your account                                                                                                                                   |
| The server's log: each request's method, path, result and time, and which device or computer connected. No IP address, email or content                                                                                | To find and fix faults                   | 7 days                                                                                                                                                          |

We keep your IP address only as a short-lived hash, for about two minutes, to limit how often the
server is asked; such a hash of an IPv4 address could be reversed, so we do not keep it longer. We
do not store anything you send through the relay between your devices. That traffic is encrypted
on the way to and from our server, but not end to end: our server handles it as it passes and does
not keep or read it.

## If you buy Pro

You buy and manage Pro on the account page, `account.yardsort.sh`, not in the phone apps. Paying,
changing and cancelling happen on pages that **Stripe** serves for us. Stripe holds your email
address, your name, your billing address, your VAT number if you give one, your card or other
payment method, and your invoices. We keep only what is in the table above, and see your invoices
and payments in Stripe when we need to, for example to answer you or to refund you. If a payment is
refunded or disputed, we receive an email naming your account so we can look into it. Signing in
to the account page sets two cookies it needs to know it is you, for up to 12 hours, and nothing
else.

We must keep invoices and the records of each payment for seven years, as Dutch tax law requires.
Stripe keeps them for us, also after you delete your account.

## This website

`yardsort.sh` is served by **Vercel**, which handles each visit's request, including your IP
address, to deliver the page. It uses **PostHog** (its EU cloud, in Frankfurt) to understand how the
site is used. Until you answer the cookie banner nothing is recorded. **Accept** lets PostHog set
cookies and record page views, clicks and the session (a replay of how the page was used). **Decline**
leaves an anonymous count of page views without cookies. You can change your answer at any time
with **Cookie settings** at the foot of every page. The apps send nothing to PostHog.

## Deleting, and what stays

Deleting your account (in the app, **Settings → Your account → Delete my account**, or at
`https://remote.yardsort.sh/account/delete`) removes everything in the table above at once, apart
from your sign-in at our sign-in service, which we delete when you ask us to at
[nurttech@gmail.com](mailto:nurttech@gmail.com). Nothing on your own devices is deleted.

If you have Pro, deleting your account ends the subscription at once, with no refund for the rest of
the period you paid for, and no further payment is taken. Your invoices and payment records stay at
Stripe for the seven years the law requires; see above.

What stays afterwards: a record of each revocation and of the deletion, holding only our own
internal ids for the account and its devices, computers and permissions, the reason given for a
revocation, and the time, so that restoring a backup cannot bring the account back; and hashes of
your devices' credentials, linked to nothing, for up to 90 days, so a device is told why it was
signed out. Database backups keep a deleted account for up to one day, then it is gone from them
too.

When we delete your sign-in at our sign-in service, you can no longer sign in and it no longer
shows or uses your email and name. That service keeps its records as a history of changes that it
does not erase, so the entries that created your sign-in, with your email and name, and your
sign-ins' IP addresses and browsers, stay in its database, where nothing reads them for you any
more.

## Why we may use it

Under the EU's General Data Protection Regulation (GDPR):

- **To provide the service you signed up for** (signing in, your devices, computers and
  permissions, sync, notifications, the relay, the usage limits, and Pro if you buy it): it is
  necessary for our contract with you.
- **To keep invoices and payment records**: our legal obligation under Dutch tax law.
- **To keep the service secure and working** (limiting requests, the server's log, the record of
  revocations and deletions): our legitimate interest in a service that cannot be abused and that
  we can repair, which these short-lived and minimal records do not outweigh your interests in.
- **This website's cookies and session recordings**: your consent, which you can withdraw at any
  time. Its anonymous page counts without cookies: our legitimate interest in knowing what is read.

## Who processes it for us

We use these providers to run the service and the website, under their terms as processors, and
give them nothing for their own use:

- **Fly.io**: runs our servers, in Frankfurt, Germany.
- **Neon**: our databases, in Frankfurt, Germany (on Amazon Web Services).
- **Tigris**: the record of revocations and deletions.
- **Resend**: sends our sign-in emails, and our own alerts about refunds and disputes, from the
  United States.
- **Stripe**: takes payments for Pro and keeps its invoices (Stripe Payments Europe, in Ireland).
  For preventing fraud and meeting its own legal duties, Stripe decides for itself how it uses that
  data, as described in [Stripe's privacy policy](https://stripe.com/privacy).
- **Vercel**: serves this website.
- **PostHog**: this website's analytics, in its EU cloud.
- **Apple** and **Google**: deliver notifications to your phone, with your push token.

**Google's ML Kit, on Android.** The Android app scans the pairing code your computer shows with
Google's ML Kit. The picture stays on your phone, but ML Kit sends Google details of the device and
the app, a per-installation identifier, and how the scanner performed, which Google uses to measure,
maintain and improve it and to detect misuse
([Google's description](https://developers.google.com/ml-kit/android-data-disclosure)). The iPhone
app scans with the system's own camera framework.

**Outside the EU.** Our servers and databases are in the EU. Resend, Stripe, Vercel, Apple and Google can
handle what they process for us in the United States; where they do, it is under the EU–US Data
Privacy Framework for providers certified under it, or the European Commission's standard
contractual clauses in their data processing terms.

## Your rights

Under the GDPR you can ask us for a copy of what we keep about you, to correct it, to delete it, to
restrict or object to how we use it, and to receive it in a form you can take elsewhere; where we
rely on your consent, you can withdraw it at any time. In practice:

- **Export** what the server keeps of your account from the app or the desktop (**Export my
  account's data…**). Your email and name are our sign-in service's, and we send them on request.
- **Delete** your account as above.
- For anything else, write to [nurttech@gmail.com](mailto:nurttech@gmail.com). We answer within one
  month.

You can also complain to the data protection authority where you live or work.

## Children

The service is for developers and is not directed at children under 16. We do not knowingly keep
data about anyone under 16; if you believe we do, write to us and we will delete it.

## A server of your own

If you sign the apps in to a server that someone else runs, that server's operator, not us, is
responsible for what it keeps.

## Changes

We will post changes here and update the date at the top. If a change affects what we keep about
your account or why, we will tell you by email before it takes effect.
