# Google Play's data safety answers

What to answer in the Play Console, **App content → Data safety**, for `dev.yardsort.mobile`, each
from [what Yardsort keeps](data.md). A draft for the owner to check before submitting; Google's own
definitions are in
[Provide information for Google Play's Data safety section](https://support.google.com/googleplay/android-developer/answer/10787469).

Two things make Play's answers longer than Apple's:

- **Play counts data that leaves the device even when it is only passed on**, which it calls
  **processed ephemerally**. So a picture or a Chat message sent to the person's own computer
  through the relay is declared, and marked ephemeral.
- **Play counts what an SDK in the app sends.** On Android the camera library scans the pairing
  code with Google's **ML Kit**, which sends Google diagnostics: device and app details, a
  per-installation identifier, performance metrics and error codes
  ([Google's disclosure](https://developers.google.com/ml-kit/android-data-disclosure)). Google
  says it encrypts them, gives them to no third party, and that the developer is "solely
  responsible" for how the form declares them. They are in the table below.

## Data collection and security

| Question                                                              | Answer                                                                                                                      |
| --------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| Does your app collect or share any of the required user data types?   | Yes                                                                                                                         |
| Is all of the user data collected by your app encrypted in transit?   | Yes: HTTPS and WSS to the server and from it to the computer; ML Kit's over HTTPS                                           |
| Do you provide a way for users to request that their data is deleted? | Yes: in the app, and at `https://remote.yardsort.sh/account/delete`, which is also the **Delete account URL** Play asks for |

**Shared** (Play's sense: given to a third party): nothing of Yardsort's. The services that run the
service for Yardsort (Fly, Neon, Resend, FCM) are service providers, which Play does not count as
sharing. **The owner's call:** ML Kit's diagnostics go to Google, which uses them for its own API's
performance and misuse. Google calls this collection, not sharing; declaring them **shared** as
well is the cautious answer.

## The types collected

Every type: purpose **App functionality** only, apart from ML Kit's, which are **Analytics**
(Google's word for diagnostics of its API). Collection is **required** unless it says optional:
the app cannot sign in without the account's identity.

| Play's category → type                     | Ephemeral | Required or optional | What it is                                                                                                            |
| ------------------------------------------ | --------- | -------------------- | --------------------------------------------------------------------------------------------------------------------- |
| **Personal info → Email address**          | No        | Required             | The address the person signs in with, held by the identity provider                                                   |
| **Personal info → Name**                   | No        | Required             | The given and family name the identity provider holds for every account                                               |
| **Personal info → User IDs**               | No        | Required             | The account's id at the identity provider, the server's account and device ids                                        |
| **Personal info → Other info**             | No        | Required             | The device's name, which the phone suggests from the system's and is often the owner's name; computers' names         |
| **Photos and videos → Photos**             | Yes       | Optional             | A picture the person picks, sent to their own computer, not kept                                                      |
| **Messages → Other in-app messages**       | Yes       | Optional             | Chat messages and terminal input to the person's own computer, not kept                                               |
| **App activity → App interactions**        | No        | Required             | Per day: relay bytes, peak streams, sync bytes, devices active, kept 400 days; notification switches                  |
| **App info and performance → Diagnostics** | No        | Required             | ML Kit's: device make, model and OS, the app's package and version, performance metrics, error codes. Analytics       |
| **Device or other IDs**                    | No        | Required             | ML Kit's per-installation id (Analytics); the FCM push token, only once notifications are allowed (App functionality) |

What the person's computers sync (projects, notes, workspaces) is not declared for the phone: the
phone never sends it, and receives it only inside an export the person asks for.

Not collected: location, financial info, health, contacts, calendar, files and docs, audio, web
browsing, crash logs, and advertising ids.

## Elsewhere in the Play Console

- **Privacy policy**: `https://yardsort.sh/privacy/`, [the policy](policy.md) as the website renders
  it. It has to name ML Kit's processing: Google's terms ask the app to.
- **Permissions**: exactly those in
  [`apps/mobile/android-permissions.txt`](../../apps/mobile/android-permissions.txt). The camera is
  declared for scanning a pairing code; no microphone, storage, location or background location.
- **Ads**: none. **In-app purchases**: none (46 §3, question 4).
- **Target audience**: adults, developers. Not for children.
