#!/bin/bash
# Builds target/windows/Doppler-windows-x64.zip on a Mac: a folder with Doppler.exe, which runs on 64-bit
# Windows 10 and 11 without being installed. It isn't signed, so Windows warns before it first runs.
#
# Needs mingw-w64 (brew install mingw-w64) and Rust's x86_64-pc-windows-gnu target. CARGO can name what to run
# in place of cargo.
set -euo pipefail
cd "$(dirname "$0")/.."

target=x86_64-pc-windows-gnu
made="target/windows"
zip="Doppler-windows-x64.zip"

# Without its shaders compiled ahead, the app takes many seconds to start.
if ! "${CARGO:-cargo}" run --quiet -p doppler-shaders -- --check; then
  echo "The Windows shaders above are missing or out of date. Run cargo run -p doppler-shaders, then python tools/shaders/compile.py on a PC." >&2
  exit 1
fi

# The log names files as they are here, without the folders of whoever built it.
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="--remap-path-prefix=$HOME=. --remap-path-prefix=$PWD=doppler"
"${CARGO:-cargo}" build --release --target "$target"

# Everything it loads has to come with Windows.
if x86_64-w64-mingw32-objdump -p "target/$target/release/doppler.exe" | grep -iE 'DLL Name: (lib|d3dcompiler|vcruntime|msvcp)'; then
  echo "The exe needs the files above, which Windows doesn't have." >&2
  exit 1
fi

rm -rf "$made/Doppler" "$made/$zip"
mkdir -p "$made/Doppler"
# The names of functions stay, for the log. The linker's own names have the folders in them.
x86_64-w64-mingw32-objcopy --wildcard --strip-symbol='*_Users_*' --strip-symbol='*_home_*' "target/$target/release/doppler.exe" "$made/Doppler/Doppler.exe"
# Notepad has read plain line endings only since 2018.
sed $'s/$/\r/' "assets/windows/Read me first.txt" > "$made/Doppler/Read me first.txt"
(cd "$made" && zip -qrX "$zip" Doppler)
echo "$made/$zip"
