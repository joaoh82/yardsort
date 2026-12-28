# Releasing

A release is a **version tag**. Pushing `v0.2.0` makes GitHub Actions build installers for Linux,
macOS and Windows and publish them as a GitHub release — no further clicks.

While the builds run, the release exists only as a draft. It is made public by the last job, and
only if **every** platform built; if one fails, the draft stays hidden for you to inspect, fix and
re-run.

## Cutting a release

### First, the changelog

`just release` never reads `CHANGELOG.md`. Renaming `## Unreleased` to the version you are cutting
is a manual step — and it is where entries go astray.

A branch opened before that rename writes its bullets under `## Unreleased`. By the time it merges,
that heading has become a version, so git files the new bullet under a section that has **already
shipped**. Nothing conflicts and nothing warns. It has happened; check before tagging, not after.

```sh
git log --oneline v0.3.2..HEAD          # what this release actually contains
git diff v0.3.2 HEAD -- CHANGELOG.md    # bullets added under an already-released heading
```

The second command is the one that catches it: an added line inside a section at or below the last
tag belongs further up. Move it first. Once the tag is pushed the notes are wrong in two places at
once — the new release omits the entry, and a published one claims something it never contained.

```sh
just release 0.2.0
```

That recipe checks the tree is clean and on `main`, runs `just check`, sets the version in
`Cargo.toml`, `package.json` and `src-tauri/tauri.conf.json`, commits `Release v0.2.0`, tags it and
pushes both. Then:

1. Watch the run: `just ci-watch`, or the repository's _Actions_ tab. About 20 minutes.
2. The release appears under _Releases_ with notes generated from the commits since the last tag.
   Edit them afterwards if you like.

If a build fails: fix the cause, then re-run the failed jobs from the _Actions_ tab (or run the
_Release_ workflow by hand from the same tag, as below). To abandon the attempt instead, delete the draft
and the tag: `gh release delete v0.2.0 --cleanup-tag`.

Versions follow [semver](https://semver.org). A tag with a suffix — `v0.2.0-beta.1` — is marked as
a pre-release automatically.

To rebuild without a new tag, run the _Release_ workflow by hand **from that tag**: _Actions →
Release → Run workflow_, pick the tag under _Use workflow from_, and give the same tag below it. Or
`gh workflow run release.yml --ref v0.2.0 -f tag=v0.2.0`. A run from a branch is refused at once: the
images are signed as the workflow at the ref it runs from, and
[the guide](guide/headless-host.md#in-a-container) checks for the tag's.

## What gets built

| System                                   | Artifacts                                                               | Signing                                                                                |
| ---------------------------------------- | ----------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| Linux (x86_64)                           | `.AppImage`, `.deb`, `.rpm`; `yardsort-bin` on the AUR                  | —                                                                                      |
| macOS (universal: Apple Silicon + Intel) | `.dmg`, `.app.tar.gz`                                                   | Signed and notarized when the Apple secrets below are set; otherwise an unsigned build |
| Windows (x86_64)                         | `-setup.exe` (NSIS), `.msi`                                             | Not signed yet — users see a SmartScreen warning                                       |
| Linux headless host (x86_64, aarch64)    | `yardsort-host-<version>-linux-<arch>.tar.gz`                           | —                                                                                      |
| Headless host images (amd64, arm64)      | `ghcr.io/joaoh82/yardsort-host` and `-full`, `:<version>` and `:latest` | Sigstore, keyless, with an SBOM and provenance                                         |

Each platform first builds **`ys`**, the [command-line client](guide/cli.md), with
`scripts/sidecar.mjs`, which puts it in `src-tauri/binaries/` under its target triple.
`src-tauri/tauri.bundle.conf.json` names it as a sidecar, so every installer carries `ys` next to
the app's own executable: `/usr/bin/ys` in the `.deb` and `.rpm` (and so the AUR package),
`Contents/MacOS/ys` in the macOS app, beside `Yardsort.exe` on Windows, inside the AppImage. The
Homebrew cask links the macOS one onto `PATH`; elsewhere the app offers to
([`src-tauri/src/ys.rs`](../src-tauri/src/ys.rs)). It is a separate binary from the app — the
app's has no console on Windows — built from the same commit in the same job. `just build` and
`just bundle` do the same locally.

On Linux the binaries keep their **symbols** (`CARGO_PROFILE_RELEASE_STRIP=debuginfo`), where
`[profile.release]` strips them everywhere else, so that a crash's backtrace names functions
rather than addresses. The app is also built with line tables, and
`scripts/split-debug.mjs` — the `beforeBundleCommand` in `src-tauri/tauri.release.conf.json` —
moves them out of the binary into `yardsort.debug` before Tauri bundles it, leaving a
`.gnu_debuglink` to it and the build ID that gdb checks it against. That file is attached to the
release as `yardsort-<version>-linux-x86_64.debug`. Kept in the binary, the line tables would make
the `.deb` 53 MB instead of 15; the symbols alone add 0.7 MB to it, compressed.
[Troubleshooting](guide/troubleshooting.md#when-yardsort-crashes-on-linux) says how to use them.

The same binary is also attached as a plain archive: `ys-<version>-linux-x86_64.tar.gz`,
`ys-<version>-macos-universal.tar.gz` and `ys-<version>-windows-x86_64.zip`. The macOS one is
`lipo`'d from both architectures.

On macOS the archive does not carry the binary as it was built, but the copy **taken back out of
the finished app**. `tauri-action` imports the certificate into a keychain of its own for its own
run, so no identity is available to a later step — but it signs `Contents/MacOS/ys` along with the
bundle, and Apple's notary service issues a ticket for every executable in what it is sent, not
only for the app. That file is therefore signed and notarized in its own right. The job checks the
signature, the team and both architectures before attaching it, and asks Apple for the ticket; a
failed ticket lookup is a warning, not a failed release. A ticket cannot be stapled to a bare
executable, so Gatekeeper looks it up online the first time a quarantined copy runs. Without the
Apple secrets the archive carries the unsigned build, as the app does.

**The headless host** gets a tarball per architecture, `yardsort-host-<version>-linux-x86_64.tar.gz`
and `yardsort-host-<version>-linux-aarch64.tar.gz`: `yardsort-host`, `ys`, the systemd user service and
a README, made by `scripts/host-package.sh`. Its own job builds each on Ubuntu 22.04, the oldest
runner there is, on that architecture's own runner, so the glibc it needs is 22.04's. The job runs
both programs with an empty environment before attaching the tarball, and the release is published
only once both are attached. Pull requests that can
affect them build the same tarballs, and both container images, in CI's **Host package** job.

**Its container images** go to the GitHub Container Registry, since a release cannot carry them:
`ghcr.io/joaoh82/yardsort-host`, the slim one (`crates/host/Dockerfile`), and
`ghcr.io/joaoh82/yardsort-host-full`, built on it (`crates/host/Dockerfile.full`). The **image** job
builds both for each architecture on its own runner, with an SBOM and provenance, and pushes them by
digest only. The **images** job then tags each with the version and, unless the tag is a pre-release,
`latest`; signs each with Sigstore (`cosign sign`, keyless, as this workflow); and adds a
**Container images** section to the release notes. The release is published only once that has run.
Re-running the workflow for a tag pushes and tags the images again.

The first release that pushed them, 0.30.0, created the two packages. Their
`org.opencontainers.image.source` label linked each to the repository, and each came out public, as
the repository is. Each package's settings, under the account's **Packages**, are where that would be
changed.

**The full image's pins.** Its tools are pinned by version and checksum in `Dockerfile.full`, and the
harnesses it ships with their whole dependency tree in `crates/host/agents/package-lock.json`. Each
version is at least two weeks old when it is picked. To move one, change the version and both
architectures' checksums together, from the publisher's own list that the line names; for the
harnesses, change `crates/host/agents/package.json` and run `npm install --package-lock-only` there.
`crates/host/tests/packaging.rs` refuses a package in that tree under a licence not known to allow
redistribution, and `NOTICE.md` beside it lists the versions. Only a harness whose licence lets anyone
redistribute it goes in; the others are `yardsort-host install-agent`'s.

`scripts/notarization-ticket.py <file>…` asks the same question from any system, with nothing but
Python: it prints each architecture's signer and whether Apple holds a ticket for it. Run it on
the `ys` from a published archive to confirm a release.

## macOS signing and notarization

Needs a paid Apple Developer account. Set these repository secrets
(_Settings → Secrets and variables → Actions_); the workflow picks them up with no other change:

| Secret                       | What it is                                                                                                                                    |
| ---------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| `APPLE_CERTIFICATE`          | Your **Developer ID Application** certificate, exported from Keychain Access as a `.p12`, then base64-encoded: `base64 -i cert.p12 \| pbcopy` |
| `APPLE_CERTIFICATE_PASSWORD` | The password you gave the `.p12` export                                                                                                       |
| `APPLE_SIGNING_IDENTITY`     | e.g. `Developer ID Application: Your Name (TEAMID)` — `security find-identity -v -p codesigning` lists it                                     |
| `APPLE_ID`                   | The Apple ID email of the developer account                                                                                                   |
| `APPLE_PASSWORD`             | An **app-specific password** for that Apple ID, from [account.apple.com](https://account.apple.com) → _Sign-In and Security_                  |
| `APPLE_TEAM_ID`              | The ten-character team id, from the developer portal's _Membership_ page                                                                      |

### The account that signs

Releases are signed and notarized by one Apple Developer team. The secrets above decide which, and
no code or workflow file names it.

| Releases       | Team                                                         | Certificate                                                                    |
| -------------- | ------------------------------------------------------------ | ------------------------------------------------------------------------------ |
| 0.31.0 onwards | `8935C3P62X`, Joao Henrique Machado Silva (individual)       | `Developer ID Application: Joao Henrique Machado Silva (8935C3P62X)`           |
| Up to 0.30.0   | `9ML54U6JYH`, ROCK FLOW JP LTDA (the owner's former company) | `Developer ID Application: ROCK FLOW JP LTDA (9ML54U6JYH)`, expires 2027-02-01 |

The iOS app is on the same team as the macOS app, `8935C3P62X`, through its own secrets (see
`.github/workflows/testflight.yml`).

**Do not revoke the old team's certificate.** Gatekeeper can refuse to open apps signed with a
revoked Developer ID certificate, and every installed copy up to 0.30.0 carries it. Let it expire.

To see which team signed a published build, without a Mac, read the certificate out of the
binary's signature:

```sh
gh release download v0.31.0 -p '*.app.tar.gz' -D /tmp/sig && tar xzf /tmp/sig/*.app.tar.gz -C /tmp/sig
python3 -c 'import sys; d=open(sys.argv[1],"rb").read(); i=d.find(b"\xfa\xde\x0b\x01"); n=int.from_bytes(d[i+4:i+8],"big"); sys.stdout.buffer.write(d[i+8:i+n])' \
  /tmp/sig/Yardsort.app/Contents/MacOS/ys | openssl pkcs7 -inform DER -print_certs -noout | grep 'subject=UID'
```

### Creating the certificate

Only the team's **Account Holder** can create a Developer ID Application certificate. An Admin
cannot, and Xcode can list the Account Holder as Admin. On the current team, Xcode refused with
"This operation can only be performed by the Account Holder" while App Store Connect → _Users and
Access_ showed that same Apple ID as _Account Holder, Admin_. The developer portal works when Xcode
refuses:

1. Keychain Access → _Certificate Assistant → Request a Certificate From a Certificate Authority…_,
   _Saved to disk_. The private key stays in the login keychain.
2. [developer.apple.com/account](https://developer.apple.com/account) → _Certificates_ → **+** →
   _Developer ID Application_ (G2 Sub-CA). Upload the request and download the `.cer`.
3. Open the `.cer` on the same Mac. It appears under _My Certificates_ with its key.
4. Select it there → _Export_, as `cert.p12` with a password.

`security find-identity -v -p codesigning` then prints the value for `APPLE_SIGNING_IDENTITY`: the
quoted name on the _Developer ID Application_ line, not the _Apple Development_ or _Apple
Distribution_ ones.

Where Xcode does let you: _Settings → Accounts → Manage Certificates → + → Developer ID
Application_, then export it the same way.

### When notarization fails

The macOS job signs, then sends the app to Apple's notary service and waits. Two failures look
alarming and are not about the code:

- **`HTTP status code: 403. A required agreement is missing or has expired.`** Apple has a new
  developer program agreement, and nothing is notarized until the Account Holder accepts it on
  [developer.apple.com/account](https://developer.apple.com/account) for the team in the secrets.
  This is what stopped 0.31.0 on the old team.
- **`The Internet connection appears to be offline`** (`NSURLErrorDomain Code=-1009`), after a
  submission id is printed. The runner lost its network while it waited for Apple. Re-run the
  failed job.

After either, `gh run rerun <run id> --failed` builds macOS again and reads the secrets afresh; the
release publishes itself if that passes.

### Changing the account

Set all six secrets for the new team, then rerun or release. The signature changes, and nothing
else does: the bundle id, the update signing key (`TAURI_SIGNING_PRIVATE_KEY`, which the updater
checks instead of Apple's) and the Homebrew cask stay as they are, so an installed copy updates
across the change. Keychain items the old build saved — the TypeSafe key and the Remote sign-in —
trust the old signature, so macOS is expected to ask once per Mac whether the new build may use
them. Say so in the release notes, as 0.31.0's do.

### Setting the secrets

With `gh`:

```sh
gh secret set APPLE_CERTIFICATE < <(base64 -i cert.p12)
gh secret set APPLE_CERTIFICATE_PASSWORD
gh secret set APPLE_SIGNING_IDENTITY --body "Developer ID Application: Your Name (TEAMID)"
gh secret set APPLE_ID --body "you@example.com"
gh secret set APPLE_PASSWORD
gh secret set APPLE_TEAM_ID --body "ABCDE12345"
```

Until they are set, macOS builds still succeed but are unsigned, and Gatekeeper will refuse them
unless the user removes the quarantine attribute (see
[troubleshooting](guide/troubleshooting.md#macos)).

## Arch Linux: the AUR package

Each full release (not pre-releases) is also published to the
[Arch User Repository](https://aur.archlinux.org/packages/yardsort-bin) as **`yardsort-bin`**, which
repackages the release's `.deb`. The last job of the workflow renders `packaging/aur/PKGBUILD.in`
with the version and checksums, **builds the package in an Arch container to prove it works**, and
pushes `PKGBUILD` and `.SRCINFO` to the AUR.

It needs one secret, `AUR_SSH_PRIVATE_KEY`: the private half of an SSH key whose public half is
registered on the maintainer's AUR account (_My Account → SSH Public Key_). Use a key made only
for this:

```sh
ssh-keygen -t ed25519 -N "" -C "yardsort release workflow" -f aur_deploy_key
gh secret set AUR_SSH_PRIVATE_KEY < aur_deploy_key
cat aur_deploy_key.pub          # paste this into your AUR account, then delete both files
```

Without the secret the job fails, saying which secret is missing. To publish by hand instead:

```sh
git clone ssh://aur@aur.archlinux.org/yardsort-bin.git /tmp/yardsort-bin
scripts/aur-render.sh 0.2.0 /tmp/yardsort-bin      # writes PKGBUILD and .SRCINFO
cd /tmp/yardsort-bin && makepkg -f && git add PKGBUILD .SRCINFO && git commit -m "Update to 0.2.0" && git push
```

The name is `yardsort-bin` because it ships a prebuilt binary; a build-from-source `yardsort`
package is welcome from anyone who wants to maintain one.

## Homebrew

macOS users can `brew install --cask joaoh82/yardsort/yardsort`. The cask lives in its own tap
repository, [joaoh82/homebrew-yardsort](https://github.com/joaoh82/homebrew-yardsort), and is
generated from `packaging/homebrew/yardsort.rb.in`.

The **Homebrew** job runs on macOS and proves the cask before publishing it: `brew update`, so
the check runs against the Homebrew users have rather than the one in the runner image, then
`brew style`, `brew audit --strict --online`, a real `brew install`, `codesign --verify`,
Gatekeeper's verdict (`spctl`, which must say _Notarized Developer ID_) and the installed
version. Only then does it push to the tap.

The cask says `depends_on :macos` and names no minimum version. The app's own minimum is older
than any macOS Homebrew still runs on, and Homebrew refuses a `depends_on macos:` that names a
release it has dropped — which is how the cask stopped installing in September 2026 (#90). Since
October 2026 `brew style` also rejects a named minimum at or below Homebrew's oldest release as
redundant, and requires the bare stanza on every cask that installs an app; leaving it out broke
the 0.18.0 tap update.

Homebrew has refused to load a non-official tap's cask until it is trusted since 6.0.0. A user's
`brew install --cask joaoh82/yardsort/yardsort` trusts that cask by naming it in full, so nothing
changes for them, but `brew audit` does not, so the job runs `brew trust --cask` first. Without it,
the 0.21.0 tap update failed.

It needs `HOMEBREW_TAP_DEPLOY_KEY`: the private half of an SSH **deploy key** registered, with
write access, on the tap repository only — it can touch nothing else.

```sh
ssh-keygen -t ed25519 -N "" -C "yardsort release workflow (homebrew tap)" -f tap_key
gh repo deploy-key add tap_key.pub -R joaoh82/homebrew-yardsort --allow-write --title "yardsort release workflow"
gh secret set HOMEBREW_TAP_DEPLOY_KEY -R joaoh82/yardsort < tap_key
```

The cask declares `auto_updates true`, because the app updates itself; `brew upgrade` therefore
leaves it alone unless given `--greedy`.

## winget

Windows users can `winget install joaoh82.Yardsort` once Microsoft has accepted the package. Each
version is a pull request against [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs)
adding three manifests under `manifests/j/joaoh82/Yardsort/<version>/`, generated from
`packaging/winget/*.in`. Microsoft's pipeline validates it (it installs the package in a sandbox)
and a moderator merges it — hours to days, longer for a first submission.

The **winget** job opens that pull request through the API (`scripts/winget-submit.sh`). It does
nothing while an earlier Yardsort pull request is still open. It needs `WINGET_TOKEN`: a
**classic** personal access token with the `public_repo` scope, from the account that owns the
`winget-pkgs` fork ([create one](https://github.com/settings/tokens/new?scopes=public_repo&description=yardsort%20winget)):

```sh
gh secret set WINGET_TOKEN -R joaoh82/yardsort      # paste the token
```

The first contribution from an account also needs Microsoft's CLA: the bot asks in the pull
request, and the answer is a comment saying `@microsoft-github-policy-service agree`.

## Publishing to package managers by hand

**A job that cannot publish fails**, rather than warning and exiting 0 as these once did — the
result of that was a green run that had published nothing, which misled a reader within a day of
shipping.

**A channel waiting on somebody else is switched off instead**, so it does not fail every release
for weeks. Each is a repository variable, `true` to enable:

| Variable         | Enable it when                                                              |
| ---------------- | --------------------------------------------------------------------------- |
| `PUBLISH_AUR`    | An AUR account exists and the deploy key's public half is registered on it. |
| `PUBLISH_WINGET` | `microsoft/winget-pkgs` has the package merged, and `WINGET_TOKEN` is set.  |

```sh
gh variable set PUBLISH_AUR --body true
```

With one unset, that job does not run — and the **Channels** job says so on every release, as a
notice naming what did not ship. A green run is therefore not a silent one. Switching a channel
_on_ is the statement that it should work from now on: if it then cannot publish, the run is red,
which is the whole point.

**A red package job does not mean the release failed.** This workflow runs _after_ the release is
public and nothing waits on it, so the installers are out and the download links work. Fix the
credential and re-run the workflow with the same tag, below.

"Already at this version" is still a success: nothing to push is not the same as nothing being
able to push.

All three jobs live in `.github/workflows/packages.yml`, which the Release workflow calls once a
release is public. It can also be run alone — _Actions → Package managers → Run workflow_, or
`gh workflow run packages.yml -f tag=v0.3.1` — to publish or re-publish an existing release
without rebuilding anything: after adding a missing credential, say, or once winget has merged an
earlier version. (Re-running the _Release_ workflow itself is different: it rebuilds and re-uploads
the installers, which changes their checksums. Avoid it for a release that is already public.)

## Windows signing

Deliberately not set up: certificates cost money and the project has none. If that changes,
Tauri's [Windows signing guide](https://tauri.app/distribute/sign/windows/) applies and the
workflow needs the certificate passed to the build step.

## Updates: signing and `latest.json`

Installed copies of Yardsort find new versions by reading
`https://github.com/joaoh82/yardsort/releases/latest/download/latest.json`, and install one only
if its signature verifies against the public key in `src-tauri/tauri.conf.json`
(`plugins.updater.pubkey`).

The release workflow builds with `src-tauri/tauri.release.conf.json`, which turns on
`createUpdaterArtifacts`: the self-updating bundles (AppImage, the macOS `.app.tar.gz`, the NSIS
and MSI installers) each get a `.sig`, and `latest.json` lists them. The publish job **refuses to
make a release public if `latest.json` is missing a platform** — such a release would silently
strand everyone on older versions.

It needs two secrets: `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.

> **This key is the project's most important secret.** If it is **lost**, no installed copy can
> ever auto-update again — users must reinstall by hand. If it **leaks**, anyone who can also
> publish a release here can ship code to every user. Keep an offline backup. To rotate it, ship a
> release signed with the _old_ key whose app carries the _new_ public key, then switch the secrets.

Local builds (`just build`) do not create updater artifacts and need no key. Which copies update
themselves is decided by how they were packaged (`src-tauri/src/updates.rs`): `.deb`, `.rpm` and
the AUR package are owned by a package manager and are only told that a new version exists.

To rehearse the whole flow against your own server, start a release build with
`YARDSORT_UPDATE_ENDPOINT=https://…/latest.json`.

## Not there yet

- **More package managers** — Flatpak, Scoop, Chocolatey.
