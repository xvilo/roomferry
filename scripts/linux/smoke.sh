#!/bin/sh
# Opens the packaged program on a bare distribution in a container, without a real screen.
# Usage: smoke.sh <package.tar.gz> <folder for the log and screenshot> [opengl | no-window]
# Without a graphics card, Mesa before 24 shows nothing through Vulkan (use opengl) and
# Mesa 21 can't open the window at all (use no-window to only check that the app starts).
set -eu
export DEBIAN_FRONTEND=noninteractive
if command -v apt-get; then
  apt-get update -q
  apt-get install -qy --no-install-recommends xvfb mesa-vulkan-drivers libegl1 libgl1-mesa-dri fonts-dejavu-core imagemagick
elif command -v dnf; then
  dnf install -qy xorg-x11-server-Xvfb mesa-vulkan-drivers mesa-dri-drivers mesa-libEGL dejavu-sans-fonts ImageMagick
elif command -v pacman; then
  pacman -Syu --noconfirm --needed xorg-server-xvfb vulkan-swrast mesa ttf-dejavu imagemagick
elif command -v zypper; then
  zypper -nq install tar gzip xorg-x11-server-Xvfb libvulkan_lvp libvulkan1 Mesa-dri Mesa-libEGL1 dejavu-fonts ImageMagick
fi >/dev/null
out=$2
mkdir -p "$out" /tmp/app
tar -xzf "$1" -C /tmp/app --strip-components=1 --no-same-owner
if ldd /tmp/app/roomferry | grep 'not found'; then exit 1; fi

if [ "${3:-}" = opengl ]; then export VK_DRIVER_FILES=/none VK_ICD_FILENAMES=/none; fi
Xvfb :7 -screen 0 1024x768x24 >/dev/null 2>&1 &
export DISPLAY=:7 XDG_RUNTIME_DIR=/tmp RUST_LOG=info
sleep 2
/tmp/app/roomferry >"$out/log.txt" 2>&1 &
app=$!
sleep 12
import -window root "$out/screen.png"
cat "$out/log.txt"
running() { [ -d /proc/$app ] && ! grep -q '^State:.Z' /proc/$app/status; }
running || { echo "it stopped by itself"; exit 1; }
if [ "${3:-}" != no-window ] && [ "$(identify -format %k "$out/screen.png")" -lt 100 ]; then
  echo "the window is missing or empty"
  exit 1
fi
/tmp/app/roomferry --quit
sleep 3
if running; then echo "it did not quit"; exit 1; fi
echo ok
