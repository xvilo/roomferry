#!/bin/sh
# Builds dist/RoomFerry.app with the audio driver inside. Run on macOS.
set -eu
cd "$(dirname "$0")/../.."
cargo build --release -p roomferry -p roomferry-driver
target="${CARGO_TARGET_DIR:-target}/release"
app=dist/RoomFerry.app
driver=$app/Contents/Resources/RoomFerry.driver
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$driver/Contents/MacOS"
cp "$target/roomferry" "$app/Contents/MacOS/"
cp crates/app/Info.plist "$app/Contents/"
cp "$target/libroomferry_driver.dylib" "$driver/Contents/MacOS/RoomFerry"
cp crates/driver-macos/Info.plist "$driver/Contents/"
# "-" signs for this Mac only. Set a Developer ID to distribute the app.
codesign --force --sign "${SIGN_IDENTITY:--}" "$driver"
codesign --force --sign "${SIGN_IDENTITY:--}" "$app"
echo "Built $app"
