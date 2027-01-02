#!/bin/sh
# Looks in dist/store/RoomFerry.app for what the Mac App Store refuses. Run on macOS.
set -eu
cd "$(dirname "$0")/../.."
app=dist/store/RoomFerry.app
codesign --verify --deep --strict "$app"
codesign --display --entitlements - --xml "$app" | grep -q com.apple.security.app-sandbox
found=0
# Private AppKit names (see vendor/README.md), the driver's installer and the updater.
for name in _opaqueRectForWindowMoveWhenInTitlebar _windowRestorationOptions \
  NSWindowRestorationOptions _zoomFill _windowResizeNorth CAChameleonLayer \
  osascript coreaudiod /usr/bin/codesign api.github.com; do
  if strings -a "$app/Contents/MacOS/roomferry" | grep -F -e "$name"; then
    echo "The store version contains $name" >&2
    found=1
  fi
done
exit $found
