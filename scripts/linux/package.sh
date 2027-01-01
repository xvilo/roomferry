#!/bin/sh
# Builds dist/linux/RoomFerry-<version>-linux-x86_64.tar.gz, one program for most desktop
# distributions. Run it in Ubuntu 20.04: the program needs at least the glibc it was built
# with. docs/releasing.md has the command.
#
# It can't be fully static, because it loads the system's graphics driver. The keyboard
# libraries are built in. libxcb is not, as the driver has to share it.
set -eu
cd "$(dirname "$0")/../.."
root=$PWD
target=x86_64-unknown-linux-gnu
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
xkb=libxkbcommon-1.7.0
xkb_hash=65782f0a10a4b455af9c6baab7040e2f537520caa2ec2092805cdfd36863b247

export DEBIAN_FRONTEND=noninteractive
apt-get update -q
apt-get install -qy --no-install-recommends bison build-essential ca-certificates curl \
  libfontconfig-dev libx11-xcb-dev libxcb-xkb-dev libxcb1-dev meson pkg-config xkb-data xz-utils

work=$(mktemp -d)
curl -fsSLo "$work/$xkb.tar.xz" "https://xkbcommon.org/download/$xkb.tar.xz"
echo "$xkb_hash  $work/$xkb.tar.xz" | sha256sum -c
tar -xJf "$work/$xkb.tar.xz" -C "$work"
# The paths are where every distribution keeps its keyboard layouts.
meson setup "$work/build" "$work/$xkb" --prefix="$work/xkb" --libdir=lib --buildtype=release \
  --default-library=static -Denable-docs=false -Denable-wayland=false \
  -Denable-xkbregistry=false -Dxkb-config-root=/usr/share/X11/xkb \
  -Dx-locale-root=/usr/share/X11/locale
ninja -C "$work/build" install

# libxkbcommon-x11 uses the other two, so they follow it.
flags="-L native=$work/xkb/lib"
for library in "$work/xkb/lib/libxkbcommon-x11.a" "$work/xkb/lib/libxkbcommon.a" \
  "$(gcc -print-file-name=libxcb-xkb.a)"; do
  flags="$flags -C link-arg=$library"
done
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS=$flags \
  cargo build --release --locked -p roomferry --target $target
program=${CARGO_TARGET_DIR:-target}/$target/release/roomferry

echo "Needs:"
objdump -p "$program" | sed -n 's/^ *NEEDED *//p' | tee "$work/needed"
objdump -T "$program" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1
if grep -vE '^(libc|libm|libdl|libpthread|librt|libgcc_s|libxcb|ld-linux-x86-64)\.so\.[0-9]+$' "$work/needed"; then
  echo "This library isn't on every system" >&2
  exit 1
fi

name=RoomFerry-$version-linux-x86_64
mkdir -p "$work/$name" dist/linux
cp "$program" "$work/$name/"
cp LICENSE "$work/$name/LICENSE.txt"
# The program also takes this file as the sign that it came from a release and may update itself.
cp "$work/$xkb/LICENSE" "$work/$name/LICENSE-libxkbcommon.txt"
cp /usr/share/doc/libxcb-xkb-dev/copyright "$work/$name/LICENSE-libxcb.txt"
# Made by `cargo about`.
if [ -n "${LICENSES:-}" ]; then cp "$LICENSES" "$work/$name/THIRD-PARTY-LICENSES.html"; fi
tar -czf "$root/dist/linux/$name.tar.gz" --owner=0 --group=0 -C "$work" "$name"
ls -l dist/linux
