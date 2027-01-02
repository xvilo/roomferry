# Changed copies of dependencies

## gpui_platform_macos

Version 0.3.0 from crates.io, by Zed Industries, under the
[Apache License 2.0](gpui_platform_macos/LICENSE-APACHE). `[patch.crates-io]` in the
workspace's `Cargo.toml` puts it in place of the original.

Only `src/window.rs` differs. It no longer uses private AppKit methods and classes, which the
Mac App Store refuses. What that costs, none of which RoomFerry uses:

- Windows that drag their own title bar can't tell AppKit so.
- A restored window doesn't return to its Space on macOS 15 and later.
- "Fill" in a window's menu zooms instead.
- Diagonal resize cursors are plain arrows.
- Blurred windows keep the tint of the desktop.

When upgrading GPUI, copy the new version here and make the same changes, or drop this folder
if GPUI no longer needs them. CI looks for the private names in the app.
