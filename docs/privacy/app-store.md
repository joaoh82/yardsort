# The App Store's privacy answers

What to answer in App Store Connect, **App Privacy**, for `dev.yardsort.mobile`, each from
[what Yardsort keeps](data.md). A draft for the owner to check before submitting; Apple's own
definitions are in [App privacy details](https://developer.apple.com/app-store/app-privacy-details/).

iOS scans the pairing code with the system's own camera framework, so Android's ML Kit
diagnostics (data.md) have no part in these answers.

Apple counts data as **collected** when it leaves the device and is kept longer than it takes to
serve the request in real time, by the developer or a partner, and that includes the service the
app signs in to. What passes through the relay to the person's own computer is not kept, so it is
not collected (data.md, _What is never collected_).

## Data collection

**Do you or your third-party partners collect data from this app?** Yes.

## The types collected

Every type below: **linked to the user** (it belongs to their account), **not used for tracking**,
and its only purpose **App Functionality**. None is used for analytics, advertising, product
personalisation or anything else.

| Apple's type                      | What it is, in Yardsort                                                                                            |
| --------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| **Contact Info → Email Address**  | The address the person signs in with, held by Yardsort's identity provider; the server passes it to the phone once |
| **Contact Info → Name**           | The given and family name the identity provider holds for every account                                            |
| **Identifiers → User ID**         | The account's id at the identity provider, and the server's own account and device ids                             |
| **Usage Data → Other Usage Data** | Per day: bytes through the relay, peak streams, sync bytes, devices active. Kept 400 days, for limits and billing  |
| **Other Data → Other Data Types** | The device's name, its kind and platform; computers' names; notification switches; the push token                  |

Not collected, though nearby: **Photos or Videos** (a picked picture goes through to the person's
computer and is not kept), **Other User Content** (terminal input and Chat likewise), **Crash
Data**, **Performance Data**, **Other Diagnostic Data** (diagnostics stay on the phone unless the
person shares them, and then go where they choose), **Device ID** (no advertising or vendor
identifier is read), **Location**, **Contacts**, **Browsing History**, **Search History**,
**Purchases**, **Financial Info**, **Health**, **Sensitive Info**.

The synced projects, notes and workspaces are the desktop app's: the phone never sends them, and
receives them only inside an export the person asks for.

## Elsewhere in App Store Connect

- **Privacy Policy URL**: the published policy, once counsel has read [the draft](policy-draft.md).
  Until then the app cannot be submitted for review.
- **Account deletion** (App Review Guideline 5.1.1(v)): in the app, **Settings → Your account →
  Delete my account**, and on the web at `https://remote.yardsort.sh/account/delete`
  ([deleting your account](../guide/delete-account.md)).
- **Export compliance**: already answered in the build, `usesNonExemptEncryption: false`
  (`apps/mobile/app.config.ts`): the app uses only the system's HTTPS.
- **In-app purchases**: none. The app shows no prices and links to no purchase (46 §3, question 4).
