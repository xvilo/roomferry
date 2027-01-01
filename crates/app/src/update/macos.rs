use std::{path::Path, process::Command};

use anyhow::{Context, bail};

use super::{restart, run};

pub const SUFFIX: &str = "-macos.zip";
/// Matches apps that Apple notarized for the team that releases RoomFerry. A stolen
/// GitHub login alone can't publish an update that passes this.
const SIGNED_BY_US: &str = "-R=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"U7B984A2DY\"";
const RESTART: &str =
    r#""$0/Contents/MacOS/roomferry" --quit; exec /usr/bin/open -n "$0" --args "$1""#;

/// macOS runs a downloaded app that was never moved from a read-only copy of it.
pub fn released(exe: &Path) -> bool {
    bundle(exe).is_some_and(|app| !app.starts_with("/private/var/folders") && signed_by_us(app))
}

/// Puts the app from the zip where this one is and starts it.
pub fn install(zip: &Path, relaunch: &str) -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let app = bundle(&exe).context("not running from an app")?;
    // Next to the app, so that moving it in place can't cross to another disk.
    let unpacked = app.with_extension("update");
    let old = app.with_extension("old");
    let _ = std::fs::remove_dir_all(&unpacked);
    let _ = std::fs::remove_dir_all(&old);
    run(Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(zip)
        .arg(&unpacked))?;
    let new = unpacked.join("RoomFerry.app");
    if !signed_by_us(&new) {
        let _ = std::fs::remove_dir_all(&unpacked);
        bail!("the update isn't signed by RoomFerry's developer");
    }
    std::fs::rename(app, &old)?;
    if let Err(e) = std::fs::rename(&new, app) {
        std::fs::rename(&old, app)?;
        return Err(e.into());
    }
    let _ = std::fs::remove_dir_all(&unpacked);
    let _ = std::fs::remove_dir_all(&old);
    restart(app, RESTART, relaunch)
}

/// The `.app` folder that `exe` is in.
fn bundle(exe: &Path) -> Option<&Path> {
    let app = exe.parent()?.parent()?.parent()?;
    (app.extension()? == "app").then_some(app)
}

fn signed_by_us(app: &Path) -> bool {
    Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict", SIGNED_BY_US])
        .arg(app)
        .output()
        .is_ok_and(|output| output.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_program_inside_an_app_has_a_bundle() {
        let inside = Path::new("/Applications/RoomFerry.app/Contents/MacOS/roomferry");
        assert_eq!(
            bundle(inside),
            Some(Path::new("/Applications/RoomFerry.app"))
        );
        assert_eq!(bundle(Path::new("/code/target/debug/roomferry")), None);
    }

    #[test]
    fn an_app_from_someone_else_is_not_ours() {
        assert!(!signed_by_us(Path::new(
            "/System/Applications/Calculator.app"
        )));
    }
}
