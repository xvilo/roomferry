#!/bin/sh
# Builds dist/RoomFerry.app with the audio driver inside. Run on macOS.
# TARGETS="aarch64-apple-darwin x86_64-apple-darwin" makes one app for both kinds of Mac.
set -eu
cd "$(dirname "$0")/../.."
export MACOSX_DEPLOYMENT_TARGET=13.0 # as in Info.plist
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
targets="${TARGETS:-$(rustc -vV | sed -n 's/^host: //p')}"
for target in $targets; do
  cargo build --release --locked -p roomferry -p roomferry-driver --target "$target"
done
# Joins the builds of one file for all targets into $2.
join() {
  file=$1 out=$2
  set --
  for target in $targets; do
    set -- "$@" "${CARGO_TARGET_DIR:-target}/$target/release/$file"
  done
  lipo -create "$@" -output "$out"
}
app=dist/RoomFerry.app
driver=$app/Contents/Resources/RoomFerry.driver
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$driver/Contents/MacOS"
join roomferry "$app/Contents/MacOS/roomferry"
cp crates/app/Info.plist "$app/Contents/"
join libroomferry_driver.dylib "$driver/Contents/MacOS/RoomFerry"
cp crates/driver-macos/Info.plist "$driver/Contents/"
for plist in "$app/Contents/Info.plist" "$driver/Contents/Info.plist"; do
  plutil -replace CFBundleShortVersionString -string "$version" "$plist"
  plutil -replace CFBundleVersion -string "$version" "$plist"
done
cp crates/app/icons/roomferry.icns "$app/Contents/Resources/"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
# Made by `cargo about`.
if [ -n "${LICENSES:-}" ]; then cp "$LICENSES" "$app/Contents/Resources/THIRD-PARTY-LICENSES.html"; fi
# "-" signs for this Mac only. SIGN_IDENTITY="Developer ID Application" signs for everyone,
# with the hardened runtime and timestamp that Apple's notary service asks for.
set -- --force --sign "${SIGN_IDENTITY:--}"
[ -z "${SIGN_IDENTITY:-}" ] || set -- "$@" --options runtime --timestamp
codesign "$@" "$driver"
codesign "$@" --entitlements scripts/macos/roomferry.entitlements "$app"
echo "Built $app"
