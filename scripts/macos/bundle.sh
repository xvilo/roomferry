#!/bin/sh
# Builds dist/Roomcast.app with the audio driver inside. Run on macOS.
set -eu
cd "$(dirname "$0")/../.."
cargo build --release -p roomcast -p roomcast-driver
target="${CARGO_TARGET_DIR:-target}/release"
app=dist/Roomcast.app
driver=$app/Contents/Resources/Roomcast.driver
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$driver/Contents/MacOS"
cp "$target/roomcast" "$app/Contents/MacOS/"
cp crates/app/Info.plist "$app/Contents/"
cp "$target/libroomcast_driver.dylib" "$driver/Contents/MacOS/Roomcast"
cp crates/driver-macos/Info.plist "$driver/Contents/"
# "-" signs for this Mac only. Set a Developer ID to distribute the app.
codesign --force --sign "${SIGN_IDENTITY:--}" "$driver"
codesign --force --sign "${SIGN_IDENTITY:--}" "$app"
echo "Built $app"
