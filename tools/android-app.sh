#!/bin/bash
# Builds Doppler for Android phones, or with `check` the small app that only tries out a phone's graphics chip.
#
#   tools/android-app.sh          target/android/doppler.apk, signed with the key every update must have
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
build() { rune android build --manifest-path android/Cargo.toml --release --abi arm64-v8a --compile-sdk 36 "$@"; }

if [ "${1:-}" = check ]; then
    build --features check --android-manifest android/check/AndroidManifest.xml --out-dir target/android-check
    cp target/android-check/*.apk "$out/map-check.apk"
    echo "$out/map-check.apk"
    exit
fi
echo "Only the map check can be built yet" >&2
exit 1
