# EDW Signer

An Android app that keeps a seed for the desktop wallet. It creates the seed, shows its 24 recovery words once, and stores it encrypted with a key that stays in the phone's secure chip (StrongBox). Every use of that key needs the phone's screen lock, a fingerprint, or a face unlock that Android rates as strong.

The app has its own workspace, so building the wallet does not need Dioxus or a web view library.

Dioxus talks to its web view over a local socket, so the app has Android's `INTERNET` permission. It makes no connections itself, but keep the phone in airplane mode.

Turning off the phone's screen lock deletes the key. The recovery words are then the only copy of the seed, and the app's data has to be cleared before it can create a new one.

## Build

These builds are for testing only: a computer allowed to debug the phone can read a debug app's data. Do not use one for a seed that holds funds.

Needs a phone with StrongBox and Android 12 or later, `dx` 0.7 (`cargo install dioxus-cli --locked`), JDK 21, the Android SDK (platform 34) and NDK r27, with `ANDROID_HOME` and `ANDROID_NDK_HOME` set.

```bash
rustup target add aarch64-linux-android
dx build --platform android --target aarch64-linux-android
adb install -r target/dx/edw-signer-app/debug/android/app/app/build/outputs/apk/debug/app-debug.apk
```
