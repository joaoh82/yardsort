# What the stores are given

Everything the App Store and Google Play show about the phone app, besides the app: the listing's
words, the screenshots, Play's feature graphic and icon (46 §16). The privacy answers are in
[`docs/privacy/`](../../../docs/privacy/data.md).

| File                                               | What                                                                               |
| -------------------------------------------------- | ---------------------------------------------------------------------------------- |
| [`listing.md`](listing.md)                         | Name, subtitle, descriptions, keywords and the review notes: a draft for the owner |
| `screenshots/android/`                             | Play's phone screenshots, 1080×2160                                                |
| `screenshots/iphone-6.9/`, `screenshots/ipad-13/`  | The App Store's, from the **Store screenshots** workflow's artifact                |
| `screenshots/iphone-6.3/`                          | The App Store's required iPhone size, 1206×2622, scaled down from `iphone-6.9/`    |
| `feature-graphic.png`, from `feature-graphic.html` | Play's feature graphic, 1024×500                                                   |
| `play-icon.png`                                    | Play's 512×512 icon, the app's own scaled down                                     |
| `flows/`                                           | The Maestro flows the screenshots are taken with                                   |

## The screenshots

Nothing in them is real. `scripts/store-shots.ts` starts the stand-in dressed as a demo
(`YARDSORT_STAND_IN_DEMO=1`: a computer called Workstation, made-up projects and workspaces, an
agent's finished turn in its terminal, `alex@example.com` on a server called Yardsort), signs the
app in, pairs it, raises two notifications, and walks [`flows/`](flows) with
[Maestro](https://maestro.dev): a computer's workspaces, one workspace, its agent's terminal, and
Notifications. The status bar shows 9:41, full signal and battery, and no notifications.

The app is its **screenshots build**, `APP_VARIANT=shots`: the release's name and identifier, and
plain HTTP allowed to this machine, where the stand-in serves. It is built for this and never
uploaded.

**iPhone and iPad**: run **Store screenshots** from Actions. It builds the screenshots build for the
simulator, takes them on the newest 6.9" iPhone and 13" iPad its Xcode has, in dark mode, and keeps
them as the run's artifact for 30 days. Copy them into `screenshots/` here.

App Store Connect now asks first for the 6.1" or 6.3" iPhone ("iPhone with Dynamic Island, medium
display"), and takes no 6.9" shot in that slot. Make those from the 6.9" ones, from this folder:

```sh
mkdir -p screenshots/iphone-6.3
for f in screenshots/iphone-6.9/*.png; do
  magick "$f" -resize '1206x2622!' "screenshots/iphone-6.3/$(basename "$f")"
done
```

The two sizes are the same shape to within a pixel, so nothing is stretched.

**Android**, on this computer, with the SDK, JDK 17 and an emulator as
[`../README.md#on-android`](../README.md#on-android) says, and Maestro on `PATH`:

```sh
cargo build -p yardsort-server --example stand-in
cd apps/mobile
APP_VARIANT=shots bunx expo prebuild --platform android --clean
(cd android && ./gradlew assembleRelease)
adb install -r android/app/build/outputs/apk/release/app-release.apk
bun scripts/store-shots.ts android store/screenshots/android
```

The script sets the emulator's display to 1080×2160 first: Play refuses a screenshot more than twice
as long as it is wide, and a Pixel 7's 1080×2400 is. `adb shell wm size reset` puts it back. A
development build also on the emulator makes Android ask which app opens a sign-in's return:
`adb shell pm disable-user --user 0 dev.yardsort.mobile.development` while taking them.

Maestro is installed from its GitHub release at a pinned version, its checksum checked, as the
workflow does; its own installer also edits the shell's startup files.

## The feature graphic

`feature-graphic.html` is the app icon's mark and the app's own fonts. From this folder:

```sh
chromium --headless=new --hide-scrollbars --force-device-scale-factor=1 --window-size=1024,500 \
  --allow-file-access-from-files --screenshot="$PWD/feature-graphic.png" "file://$PWD/feature-graphic.html"
```
