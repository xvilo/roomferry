#!/bin/sh
# Builds dist/RoomFerry.app with the audio driver inside. Run on macOS.
# TARGETS="aarch64-apple-darwin x86_64-apple-darwin" makes one app for both kinds of Mac.
#
# STORE=1 builds dist/store/RoomFerry.app for the Mac App Store instead: in the sandbox, and
# without the driver and the updater. With SIGN_IDENTITY, INSTALLER_IDENTITY and PROFILE (the
# provisioning profile) it also makes RoomFerry.pkg, to upload. BUILD_NUMBER has to go up with
# every upload.
set -eu
cd "$(dirname "$0")/../.."
store="${STORE:-}"
minimum=13.0 # as in Info.plist
[ -z "$store" ] || minimum=14.2 # the first with process taps
export MACOSX_DEPLOYMENT_TARGET=$minimum
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
targets="${TARGETS:-$(rustc -vV | sed -n 's/^host: //p')}"
for target in $targets; do
  if [ -n "$store" ]; then
    cargo build --release --locked -p roomferry --features app-store --target "$target"
  else
    cargo build --release --locked -p roomferry -p roomferry-driver --target "$target"
  fi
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
app=dist/${store:+store/}RoomFerry.app
plist=$app/Contents/Info.plist
driver=$app/Contents/Resources/RoomFerry.driver
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
join roomferry "$app/Contents/MacOS/roomferry"
cp crates/app/Info.plist "$plist"
plutil -replace CFBundleShortVersionString -string "$version" "$plist"
plutil -replace CFBundleVersion -string "$version" "$plist"
if [ -n "$store" ]; then
  plutil -replace CFBundleVersion -string "${BUILD_NUMBER:-1}" "$plist"
  plutil -replace LSMinimumSystemVersion -string "$minimum" "$plist"
  # Only virtual devices are read like a microphone.
  plutil -remove NSMicrophoneUsageDescription "$plist"
else
  mkdir -p "$driver/Contents/MacOS"
  join libroomferry_driver.dylib "$driver/Contents/MacOS/RoomFerry"
  cp crates/driver-macos/Info.plist "$driver/Contents/"
  plutil -replace CFBundleShortVersionString -string "$version" "$driver/Contents/Info.plist"
  plutil -replace CFBundleVersion -string "$version" "$driver/Contents/Info.plist"
fi
cp crates/app/icons/roomferry.icns "$app/Contents/Resources/"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
# Made by `cargo about`.
if [ -n "${LICENSES:-}" ]; then cp "$LICENSES" "$app/Contents/Resources/THIRD-PARTY-LICENSES.html"; fi
# "-" signs for this Mac only. SIGN_IDENTITY="Developer ID Application" signs for everyone,
# with the hardened runtime and timestamp that Apple's notary service asks for.
set -- --force --sign "${SIGN_IDENTITY:--}"
if [ -z "$store" ]; then
  [ -z "${SIGN_IDENTITY:-}" ] || set -- "$@" --options runtime --timestamp
  codesign "$@" "$driver"
  codesign "$@" --entitlements scripts/macos/roomferry.entitlements "$app"
elif [ -z "${SIGN_IDENTITY:-}" ]; then
  codesign "$@" --entitlements scripts/macos/store.entitlements "$app"
else
  team=U7B984A2DY # as in crates/app/src/update/macos.rs
  cp "$PROFILE" "$app/Contents/embedded.provisionprofile"
  # The store refuses files that are still marked as downloaded.
  xattr -cr "$app"
  entitlements=$(mktemp)
  cp scripts/macos/store.entitlements "$entitlements"
  /usr/libexec/PlistBuddy \
    -c "Add :com.apple.application-identifier string $team.app.roomferry.desktop" \
    -c "Add :com.apple.developer.team-identifier string $team" "$entitlements"
  codesign "$@" --entitlements "$entitlements" "$app"
  rm "$entitlements"
  productbuild --sign "$INSTALLER_IDENTITY" --component "$app" /Applications dist/store/RoomFerry.pkg
fi
echo "Built $app"
