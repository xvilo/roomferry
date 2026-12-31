# Roomcast

Play this computer's sound on Sonos. Roomcast lives in the system tray, captures your
system's sound and streams it to your speakers. The pop-up shows the connection,
and lets you pick, group and ungroup rooms and set their volume.

Written in Rust with [GPUI](https://github.com/zed-industries/gpui).

## Where the sound comes from

| System | Source | Setup |
| --- | --- | --- |
| Linux | "Roomcast", created while the app runs | `pactl` and `parec` (package `pulseaudio-utils`); works with PulseAudio and PipeWire |
| macOS | "Roomcast", from the bundled driver | Choose **Install driver** once. BlackHole also works |
| Windows | Everything the computer plays, or VB-CABLE if installed | None |

On Windows, Roomcast needs no driver: it captures the current output directly, follows
it when you switch, and mutes the computer while streaming so you don't hear an echo.
You can turn the muting off.

A virtual cable is only useful to send *some* apps to Sonos and keep the rest on the
computer. If [VB-CABLE](https://vb-audio.com/Cable/) is installed, Roomcast uses it by
default. Otherwise you can install it from the device list; Roomcast downloads it from
its maker and checks the signature first. VB-CABLE is donationware by VB-Audio.
Roomcast has no Windows driver of its own, because Windows only loads drivers signed
through a Microsoft hardware developer account.

## Use

1. Choose a room in Roomcast and select **Start streaming**.
2. If you use a virtual device, make it your system's output (**Sound settings**, or
   **Use for all sound** on Linux).

Allow incoming connections on TCP port 47810 if your firewall asks: speakers fetch the
audio from this computer. Sonos buffers live streams, so expect a delay of a second or
more. That is fine for music but not for video or games.

Starting Roomcast again opens the pop-up of the running one. That helps on desktops
without a tray, such as GNOME without the AppIndicator extension.

## Build

Rust is pinned in `rust-toolchain.toml`.

```
cargo run --release -p roomcast
```

- Linux needs `libfontconfig-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev
  libx11-xcb-dev`.
- macOS: `scripts/macos/bundle.sh` builds `dist/Roomcast.app` with the driver inside.
- Windows: if linking fails with `LNK1104`, the path is too long; set
  `CARGO_TARGET_DIR` to a short one. [Releasing](docs/releasing.md) covers the installer.

## Develop without disturbing anyone

```
cargo run -p roomcast-sonos --example mock_sonos --features mock
```

This runs a fake household and prints a `ROOMCAST_PLAYERS=…` value; start Roomcast
with that variable set. `MOCK_LOCKED=1` makes it demand a sign-in, and
`ROOMCAST_KEEP_OPEN=1` keeps the pop-up open.

```
cargo test --workspace                 # no hardware needed
cargo test -p roomcast -- --ignored    # end to end, needs a virtual device
cargo run -p roomcast-audio --example loopback
```

| Crate | Purpose |
| --- | --- |
| `crates/sonos` | Discovery, grouping, volume and playback, locally or through the Sonos cloud |
| `crates/audio` | Capture, resampling and the live WAV server |
| `crates/app` | Tray icon, pop-up and the engine connecting the two |
| `crates/driver-macos` | Core Audio plug-in behind the macOS device |

## Command line

`--background` starts with only the tray icon, as the installer's sign-in option does.
`--quit` closes the running copy, after stopping playback and unmuting the computer.

## Settings

`roomcast/config.json` in the user configuration folder. `players` lists speaker
addresses for networks that block discovery. `buffer_ms` adds buffering if playback
stutters. `sonos` holds [sign-in credentials](docs/sonos-login.md).

## Licence

[MIT](LICENSE)
