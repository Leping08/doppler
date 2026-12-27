#!/bin/bash
# Builds Doppler for Android phones, or with `check` the small app that only tries out a phone's graphics chip.
#
#   tools/android-app.sh          target/android/doppler.apk, signed with the key every update must have, from
#                                 ~/Library/Application Support/doppler-signing
#   tools/android-app.sh check    target/android/map-check.apk, signed with a throwaway key
#
# It needs Google's build tools in ~/Library/Android/sdk, and Java and Kotlin beside them. Nothing else on the Mac knows of
# them, so deleting ~/Library/Android takes them all away.
set -euo pipefail
cd "$(dirname "$0")/.."

tools="$HOME/Library/Android"
export ANDROID_HOME="$tools/sdk" JAVA_HOME="$tools/java-and-kotlin/jdk-17/Contents/Home"
export ANDROID_NDK_LATEST_HOME="$ANDROID_HOME/ndk/28.2.13676358"
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$JAVA_HOME/bin:$tools/java-and-kotlin/kotlinc/bin:$PATH"
[ -d "$ANDROID_HOME" ] || { echo "Google's build tools aren't in $ANDROID_HOME" >&2; exit 1; }

# Rust notes where its source was, for what it says when it stops. That needn't name whoever built it.
export RUSTFLAGS="--remap-path-prefix=$HOME=~"

out="${DOPPLER_ANDROID_OUT:-target/android}"
mkdir -p "$out"
# Google's tools don't know the newest Kotlin's notes about itself yet, and say so a thousand times. Nothing here reads them.
noise='^[[:space:]]+at |[Kk]otlin.?[Mm]etadata|kotlin metadata|Hv0: Should never be called|^$'
build() {
    rune android build --manifest-path android/Cargo.toml --release --abi arm64-v8a --compile-sdk 36 "$@" 2>&1 | { grep -vE "$noise" || true; }
}

if [ "${1:-}" = check ]; then
    build --features check --android-manifest android/check/AndroidManifest.xml --out-dir target/android-check
    cp target/android-check/*.apk "$out/map-check.apk"
    echo "$out/map-check.apk"
    exit
fi

# Android only updates an app with one signed by the same key. Losing it, or making another, would mean that everyone has to
# delete Doppler and its saved places first, so this never makes one.
key="$HOME/Library/Application Support/doppler-signing"
[ -f "$key/doppler.p12" ] && [ -f "$key/password" ] || { echo "The signing key isn't in $key. Put your copy of doppler.p12 and password back there." >&2; exit 1; }
export RUNE_ANDROID_KEYSTORE="$key/doppler.p12" RUNE_ANDROID_KEY_ALIAS=doppler
RUNE_ANDROID_STORE_PASS="$(cat "$key/password")"
export RUNE_ANDROID_STORE_PASS

# Android takes an update only if its number is no lower than the one before.
name="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)"
number="$(git rev-list --count HEAD)"
sed "s/VERSION_CODE/$number/; s/VERSION_NAME/$name/" android/AndroidManifest.xml >"$out/AndroidManifest.xml"

# Packed, it is half the size to send to someone.
build --android-manifest "$out/AndroidManifest.xml" --res android/res --source android/src --compress-native-libs --out-dir target/android-app
cp target/android-app/*.apk "$out/doppler.apk"
echo "$out/doppler.apk, version $name ($number)"
