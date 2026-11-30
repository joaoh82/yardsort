# Accounts: signing out, keeping out, deleting

What to do when someone asks for something about their account that they cannot do themselves:
signed out everywhere, kept out, or deleted. People do all three from their own devices first
([Deleting your account](../guide/delete-account.md), and revoking a device in Settings → Remote);
this is for when they cannot: a lost or stolen device, no device left, a request by email.

## First: whose account

The server knows an account by its **subject** at the identity provider: ZITADEL's user id, not
an email. The server keeps no email.

1. **Be sure who is asking.** A request by email comes from the address the account signed in
   with, and is answered there. Ask nothing that the provider does not already hold.
2. **Find the user** in the environment's ZITADEL console (production:
   `https://auth.yardsort.sh/ui/console`; staging:
   `https://yardsort-staging-pegnzh.eu1.zitadel.cloud/ui/console`), _Users_, by their email. Their page shows the **user
   id**, a long number. That is the subject.

Every command below runs on one of the environment's Machines, where the database and the
journal's settings already are, and takes the subject:

```sh
fly ssh console -a yardsort-remote -C "/usr/local/bin/yardsort-server <command> --subject <user id>"
```

Staging is the same with `-a yardsort-remote-staging`. The issuer is the environment's own
(`YARDSORT_OIDC_ISSUER`); `--issuer` names another. `fly` first prints a `Connecting to …` line of
its own; the command's answer follows. An error looks like this:

```text
… ERROR yardsort_server: no account for <user id> at <issuer>: that subject has never signed in here
Error: ssh shell: Process exited with status 1
```

The first line is the server's: that user never signed in here, so check the id and the
environment. The second is `fly`'s, and says only that the command failed.

## Signing someone out everywhere

For a lost or stolen device, or a credential that may have leaked:

```sh
fly ssh console -a yardsort-remote -C "/usr/local/bin/yardsort-server revoke-account --subject <user id>"
```

It says how many devices it revoked, journals it, and the running servers close those devices'
live connections at once. Each device is told it was signed out, and nothing on it is deleted.
The person **can sign in again** straight away, on the devices they still have, which is usually
what they want.

## Keeping someone out

To stop them signing in again, as well: **deactivate the user** in ZITADEL's console (their page,
_Deactivate_), then sign them out everywhere as above. Deactivating alone stops new sign-ins, and
leaves devices already signed in working until they are revoked. _Reactivate_ undoes it; their
devices then have to sign in again.

## Deleting an account for someone

For a person who asks for their account to be deleted and cannot do it from a device or from
`/account/delete`. First, without `--yes`: it says what the account has, and deletes nothing.

```sh
fly ssh console -a yardsort-remote -C "/usr/local/bin/yardsort-server delete-account --subject <user id>"
```

```text
The account for <user id> at https://auth.yardsort.sh has 3 devices (2 signed in) and 1 host.
Nothing was deleted. Run this again with --yes to delete the account and everything the server keeps of it, for every device. Nothing on their devices is deleted.
```

Check that is the person, then again with `--yes`:

```sh
fly ssh console -a yardsort-remote -C "/usr/local/bin/yardsort-server delete-account --subject <user id> --yes"
```

It deletes the account as the person's own deletion does (46 §10): its devices, hosts, pairing,
push routes and every synced record, in one step, journaled so that a restore cannot bring it
back; the running servers close its links at once, and each device is told the account was
deleted. Nothing on their devices is deleted.

It does not delete the user at the identity provider. If they asked to be forgotten there too,
delete the user in ZITADEL's console afterwards (their page, _Delete_). Signing in again before
that makes a new, empty account. ZITADEL then stops using their email and name, but keeps the
events that recorded them, as it keeps every event ([what Yardsort
keeps](../privacy/data.md#the-identity-provider)): say so if they ask what is left.

Answer the person at the address they wrote from: it was deleted, when, and that what is on their
devices is theirs to remove.

## Afterwards

Write a line in the environment's own record, kept outside this repository: the date, which of
these, and the user id. Never the person's name or email here.
