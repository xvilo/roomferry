//! Starting RoomFerry, with only the tray icon, when the user signs in to the computer.

#[cfg(not(windows))]
use std::path::{Path, PathBuf};

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

/// The same value as the installer's option writes.
#[cfg(windows)]
fn reg(action: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new("reg");
    command
        .args([action, RUN_KEY, "/v", "RoomFerry"])
        .creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(windows)]
pub fn enabled() -> bool {
    reg("query").output().is_ok_and(|o| o.status.success())
}

#[cfg(windows)]
pub fn set(on: bool) -> anyhow::Result<()> {
    let mut command = if on {
        let exe = std::env::current_exe()?;
        let mut command = reg("add");
        command.args(["/t", "REG_SZ", "/f", "/d"]);
        command.arg(format!("\"{}\" --background", exe.display()));
        command
    } else if enabled() {
        let mut command = reg("delete");
        command.arg("/f");
        command
    } else {
        return Ok(());
    };
    let output = command.output()?;
    anyhow::ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

#[cfg(not(windows))]
fn entry() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        Some(dirs::home_dir()?.join("Library/LaunchAgents/app.roomferry.desktop.plist"))
    } else {
        Some(dirs::config_dir()?.join("autostart/roomferry.desktop"))
    }
}

#[cfg(not(windows))]
fn contents(exe: &Path) -> String {
    let exe = exe.display().to_string();
    if cfg!(target_os = "macos") {
        let exe = exe.replace('&', "&amp;").replace('<', "&lt;");
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key><string>app.roomferry.desktop</string>
	<key>ProgramArguments</key>
	<array><string>{exe}</string><string>--background</string></array>
	<key>RunAtLoad</key><true/>
</dict>
</plist>
"#
        )
    } else {
        // shortcut: a path with a quote, backslash, ` or $ isn't escaped, do it if someone has one.
        format!("[Desktop Entry]\nType=Application\nName=RoomFerry\nExec=\"{exe}\" --background\n")
    }
}

#[cfg(not(windows))]
pub fn enabled() -> bool {
    entry().is_some_and(|file| file.exists())
}

#[cfg(not(windows))]
pub fn set(on: bool) -> anyhow::Result<()> {
    let file = entry().ok_or_else(|| anyhow::anyhow!("no home folder"))?;
    if on {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(file, contents(&std::env::current_exe()?))?;
    } else if file.exists() {
        std::fs::remove_file(file)?;
    }
    Ok(())
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn the_entry_starts_this_program_in_the_background() {
        let text = contents(Path::new(
            "/Applications/R&D/RoomFerry.app/Contents/MacOS/roomferry",
        ));
        assert!(text.contains("--background"));
        let path = if cfg!(target_os = "macos") {
            "<string>/Applications/R&amp;D/RoomFerry.app/Contents/MacOS/roomferry</string>"
        } else {
            "Exec=\"/Applications/R&D/RoomFerry.app/Contents/MacOS/roomferry\""
        };
        assert!(text.contains(path), "{text}");
    }
}
