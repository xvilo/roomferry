# RoomFerry: stream PC audio to Sonos

RoomFerry plays your computer's sound on Sonos speakers. It is a free, open-source
tray app that sends everything your PC plays, whether that is Spotify, YouTube, a
browser or a game, to one or more Sonos rooms over your own network.

![The RoomFerry pop-up with three Sonos rooms, volume sliders and a Start streaming button](docs/popup.png)

- **No driver needed on Windows.** It captures the system sound directly.
- **Rooms and groups.** Pick a room, group and ungroup rooms, and set their volume.
- **No account.** It finds your speakers on the local network.
- **No echo.** It can mute the computer while Sonos plays.

## Download

Get the file for your system from the
[latest release](https://github.com/xvilo/roomferry/releases/latest):

- **Windows** 10 (1809) or later: run `RoomFerry-…-setup.exe`.
- **macOS** 13 or later, Apple or Intel: unzip `RoomFerry-…-macos.zip` and move RoomFerry
  to Applications.
- **Linux** on a 64-bit Intel or AMD computer: unpack `RoomFerry-…-linux-x86_64.tar.gz` and
  run `./roomferry`. It works on most desktop distributions since 2020 (glibc 2.31 or later) and
  needs `pulseaudio-utils`. It doesn't run on Alpine and other systems without glibc.

Then choose a room and select **Start streaming**. The macOS and Linux versions are newer
and have had less testing.

## Questions

**How do I play my PC's sound on Sonos?** Sonos has no input for a computer's sound on
most speakers. RoomFerry captures it and offers it to the speaker as a live stream.

**Is there a delay?** Yes, a second or more, because Sonos buffers live streams. That is
fine for music, radio and podcasts but not for video or games.

**Can I send only one app to Sonos?** Yes, with a virtual cable such as VB-CABLE; see
below.

**Why does Windows warn about the download?** The app is new and not signed yet.

## Where the sound comes from

| System | Source | Setup |
| --- | --- | --- |
| Linux | "RoomFerry", created while the app runs | `pactl` and `parec` (package `pulseaudio-utils`); works with PulseAudio and PipeWire |
| macOS | "RoomFerry", from the bundled driver | Choose **Install driver** once. BlackHole also works |
| Windows | Everything the computer plays, or VB-CABLE if installed | None |

On Windows, RoomFerry needs no driver: it captures the current output directly, follows
it when you switch, and mutes the computer while streaming so you don't hear an echo.
You can turn the muting off.

A virtual cable is only useful to send *some* apps to Sonos and keep the rest on the
computer. If [VB-CABLE](https://vb-audio.com/Cable/) is installed, RoomFerry uses it by
default. Otherwise you can install it from the device list; RoomFerry downloads it from
its maker and checks the signature first. VB-CABLE is donationware by VB-Audio.
RoomFerry has no Windows driver of its own, because Windows only loads drivers signed
through a Microsoft hardware developer account.

## Use

1. Choose a room in RoomFerry and select **Start streaming**.
2. If you use a virtual device, make it your system's output (**Sound settings**, or
   **Use for all sound** on Linux).

Allow incoming connections on TCP port 47810 if your firewall asks: speakers fetch the
audio from this computer.

## Updates

RoomFerry asks GitHub once a day whether a newer release is published. It downloads the
file for your system, compares it with the checksum GitHub lists, and installs it once
you haven't used RoomFerry for a minute and nothing is streaming. **Restart to update** in
the pop-up does it right away. On macOS it also checks that the new app is signed by
RoomFerry's developer.

Right-click the tray icon, or open the settings page, to check now or to turn off
**Update automatically**. Copies that
you built yourself don't update. On Linux the update replaces the files in the folder you
unpacked, so you need to be allowed to write there. The macOS and Linux versions up to
0.2.1 can't update themselves: download the next release once.

## Good to know

Starting RoomFerry again opens the pop-up of the running one. That helps on desktops
without a tray, such as GNOME without the AppIndicator extension.

On Linux, the window can stay empty on a computer without a graphics card, such as a
virtual machine, if its graphics drivers (Mesa) are older than version 24. Start RoomFerry
with `VK_DRIVER_FILES=/none ./roomferry` to use OpenGL instead of Vulkan.

## Build

Rust is pinned in `rust-toolchain.toml`.

```
cargo run --release -p roomferry
```

- Linux needs `libfontconfig-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev
  libx11-xcb-dev`.
- macOS: `scripts/macos/bundle.sh` builds `dist/RoomFerry.app` with the driver inside.
- Windows: if linking fails with `LNK1104`, the path is too long; set
  `CARGO_TARGET_DIR` to a short one. [Releasing](docs/releasing.md) covers the installer.

## Develop without disturbing anyone

```
cargo run -p roomferry-sonos --example mock_sonos --features mock
```

This runs a fake household and prints a `ROOMFERRY_PLAYERS=…` value; start RoomFerry
with that variable set. `MOCK_LOCKED=1` makes it demand a sign-in, and
`ROOMFERRY_KEEP_OPEN=1` keeps the pop-up open. `ROOMFERRY_UPDATE_URL` makes an installed
copy look for updates at another address, which answers like GitHub's `releases/latest`.
`ROOMFERRY_SONOS_SERVICE` does the same for the [Sonos sign-in](docs/sonos-login.md).
`ROOMFERRY_NO_KEYCHAIN=1` keeps a test copy away from your stored Sonos login.

```
cargo test --workspace                 # no hardware needed
cargo test -p roomferry -- --ignored    # end to end, needs a virtual device
cargo run -p roomferry-audio --example loopback
```

| Crate | Purpose |
| --- | --- |
| `crates/sonos` | Discovery, grouping, volume and playback, locally or through the Sonos cloud |
| `crates/audio` | Capture, resampling and the live WAV server |
| `crates/app` | Tray icon, pop-up and the engine connecting the two |
| `crates/driver-macos` | Core Audio plug-in behind the macOS device |

## Command line

`--background` starts with only the tray icon, as the installer's sign-in option and the
**Start when I sign in to this computer** setting do.
`--quit` closes the running copy, after stopping playback and unmuting the computer.

## Settings

The button next to the power button in the pop-up opens the settings page. It has the
Sonos sign-in, the audio driver, starting when you sign in to the computer, the version
and updates, and a button that opens the settings folder. That folder holds the settings
file and `roomferry.log`, which is useful when you report a problem.

![The pop-up with the settings button, and the settings page with the Sonos account, audio, starting, updates and help](docs/settings.png)

The settings file is `roomferry/config.json` in the user configuration folder. `players`
lists speaker addresses for networks that block discovery. `buffer_ms` adds buffering if
playback stutters. `auto_update` turns automatic updates on or off. `sonos` is only needed to
[sign in with your own Sonos developer credentials](docs/sonos-login.md).

## Licence

[MIT](LICENSE)

RoomFerry is written in Rust with [GPUI](https://github.com/zed-industries/gpui). It is an
independent project, not affiliated with or endorsed by Sonos, Inc. Sonos is a trademark
of Sonos, Inc.
