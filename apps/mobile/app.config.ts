// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

/**
 * The app's identity. A development build is its own app on the phone, beside a release one:
 * its own name and bundle identifier, the same `yardsort` scheme (31 §5). The system's sign-in
 * session hands its answer to the app that opened it, so two apps with one scheme do not mix.
 * `APP_VARIANT=release` builds the release identity, which `just mobile-testflight` does.
 * `APP_VARIANT=shots` builds it too, for the stores' screenshots only (scripts/store-shots.ts):
 * a release that may also reach a server on this machine over plain HTTP, as the stand-in serves.
 * Never uploaded anywhere.
 */

import type { ConfigContext, ExpoConfig } from "expo/config";
import { AndroidConfig, type ConfigPlugin, withAndroidManifest } from "expo/config-plugins";

const shots = process.env.APP_VARIANT === "shots";
const release = process.env.APP_VARIANT === "release" || shots;
const identifier = release ? "dev.yardsort.mobile" : "dev.yardsort.mobile.development";

/**
 * Permissions a library adds and the release does not use: the microphone (scanning records
 * nothing), storage (pictures come through the system's picker), the overlay, Wi-Fi details
 * (only whether there is a network), biometrics (credentials are not behind one), rescheduling at
 * boot (the app schedules nothing), the install referrer, and badge counts on a dozen launchers
 * (the app sets none).
 */
export const BLOCKED_PERMISSIONS = [
  "android.permission.RECORD_AUDIO",
  "android.permission.READ_EXTERNAL_STORAGE",
  "android.permission.WRITE_EXTERNAL_STORAGE",
  "android.permission.SYSTEM_ALERT_WINDOW",
  "android.permission.ACCESS_WIFI_STATE",
  "android.permission.USE_BIOMETRIC",
  "android.permission.USE_FINGERPRINT",
  "android.permission.RECEIVE_BOOT_COMPLETED",
  "android.permission.READ_APP_BADGE",
  "com.google.android.finsky.permission.BIND_GET_INSTALL_REFERRER_SERVICE",
  "com.anddoes.launcher.permission.UPDATE_COUNT",
  "com.android.launcher.permission.INSTALL_SHORTCUT",
  "com.android.launcher.permission.READ_SETTINGS",
  "com.android.launcher.permission.UNINSTALL_SHORTCUT",
  "com.android.launcher.permission.WRITE_SETTINGS",
  "com.htc.launcher.permission.READ_SETTINGS",
  "com.htc.launcher.permission.UPDATE_SHORTCUT",
  "com.huawei.android.launcher.permission.CHANGE_BADGE",
  "com.huawei.android.launcher.permission.READ_SETTINGS",
  "com.huawei.android.launcher.permission.WRITE_SETTINGS",
  "com.majeur.launcher.permission.UPDATE_BADGE",
  "com.oppo.launcher.permission.READ_SETTINGS",
  "com.oppo.launcher.permission.WRITE_SETTINGS",
  "com.sec.android.provider.badge.permission.READ",
  "com.sec.android.provider.badge.permission.WRITE",
  "com.sonyericsson.home.permission.BROADCAST_BADGE",
  "com.sonymobile.home.permission.PROVIDER_INSERT_BADGE",
  "me.everything.badger.permission.BADGE_COUNT_READ",
  "me.everything.badger.permission.BADGE_COUNT_WRITE",
];

/**
 * Firebase Messaging starts by itself as the app opens, and asks Google for a token and an
 * installation id whether or not the person allows notifications. Off, it waits until the app
 * asks for the token, which it does only once notifications are allowed (src/lib/push-token.ts).
 * Firebase Analytics, which nothing in the app includes, stays off should a library bring it.
 */
export const withoutMessagingAutoInit: ConfigPlugin = (config) =>
  withAndroidManifest(config, (manifest) => {
    const app = AndroidConfig.Manifest.getMainApplicationOrThrow(manifest.modResults);
    AndroidConfig.Manifest.addMetaDataItemToMainApplication(
      app,
      "firebase_messaging_auto_init_enabled",
      "false",
    );
    AndroidConfig.Manifest.addMetaDataItemToMainApplication(
      app,
      "firebase_analytics_collection_deactivated",
      "true",
    );
    return manifest;
  });

const app = ({ config }: ConfigContext): ExpoConfig => ({
  ...config,
  name: release ? "Yardsort" : "Yardsort Dev",
  slug: "yardsort",
  // A release build's comes from the `mobile-v` tags (scripts/version.ts); `package.json`'s is
  // where they started.
  version: process.env.YARDSORT_VERSION ?? "0.1.0",
  scheme: "yardsort",
  orientation: "default",
  userInterfaceStyle: "automatic",
  icon: "./assets/icon.png",
  ios: {
    bundleIdentifier: identifier,
    // TestFlight refuses a build number it has seen; `just mobile-testflight` gives each a new one.
    buildNumber: process.env.YARDSORT_BUILD_NUMBER ?? "1",
    ...(process.env.APPLE_TEAM_ID ? { appleTeamId: process.env.APPLE_TEAM_ID } : {}),
    supportsTablet: true,
    config: { usesNonExemptEncryption: false },
    // A release build talks to production APNs. A development build talks to the sandbox.
    entitlements: { "aps-environment": release ? "production" : "development" },
    ...(shots ? { infoPlist: { NSAppTransportSecurity: { NSAllowsLocalNetworking: true } } } : {}),
  },
  android: {
    package: identifier,
    // Play needs each upload's higher than the last; the Play workflow gives minutes since 2020.
    versionCode: Number(process.env.YARDSORT_BUILD_NUMBER ?? "1"),
    // What the libraries ask for that the app never uses, kept out of a release. The Play
    // workflow holds the built manifest to `android-permissions.txt`, so a new one fails there.
    // A development build keeps them: its own menu needs the overlay.
    ...(release ? { blockedPermissions: BLOCKED_PERMISSIONS } : {}),
    adaptiveIcon: { foregroundImage: "./assets/icon-foreground.png", backgroundColor: "#14171c" },
    // Placeholder credentials so the project configures FCM without a real key in the repo.
    // `GOOGLE_SERVICES_JSON` points at the file from Firebase when one is issued.
    googleServicesFile: process.env.GOOGLE_SERVICES_JSON ?? "./google-services.json",
  },
  plugins: [
    "expo-router",
    "expo-secure-store",
    "expo-web-browser",
    "expo-status-bar",
    [
      "expo-font",
      {
        // Each named as its PostScript name, which is how iOS finds it, and Android by its file's.
        fonts: [
          "./assets/fonts/Inter-Regular.ttf",
          "./assets/fonts/Inter-Medium.ttf",
          "./assets/fonts/Inter-SemiBold.ttf",
          "./assets/fonts/JetBrainsMono-Regular.ttf",
          "./assets/fonts/JetBrainsMono-Medium.ttf",
        ],
      },
    ],
    [
      "expo-splash-screen",
      {
        image: "./assets/splash.png",
        imageWidth: 160,
        backgroundColor: "#0f1115",
      },
    ],
    [
      // Before the camera's, whose words for the camera and the microphone are then the ones kept,
      // and which keeps Android from being given the microphone. The system's picker lends one
      // picture without access to the library; this is what iOS shows if it ever asks.
      "expo-image-picker",
      {
        photosPermission:
          "Yardsort sends a picture you choose to an agent on your computer, and nothing else.",
      },
    ],
    "expo-notifications",
    [
      "expo-camera",
      {
        cameraPermission: "Yardsort uses the camera to scan the code your computer shows to pair.",
        // Never asked: scanning records nothing. The library's code refers to the microphone, and
        // Apple refuses an upload whose code does and whose Info.plist has no words for it.
        microphonePermission: "Yardsort does not use the microphone.",
        recordAudioAndroid: false,
      },
    ],
  ],
});

/** A screenshots build reaches the stand-in on this machine, which serves plain HTTP. */
const withLocalHttp: ConfigPlugin = (config) =>
  withAndroidManifest(config, (manifest) => {
    const app = AndroidConfig.Manifest.getMainApplicationOrThrow(manifest.modResults);
    app.$["android:usesCleartextTraffic"] = "true";
    return manifest;
  });

export default (context: ConfigContext): ExpoConfig => {
  const config = withoutMessagingAutoInit(app(context));
  return shots ? withLocalHttp(config) : config;
};
