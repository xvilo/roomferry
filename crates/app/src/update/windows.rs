use std::{path::Path, process::Command};

use anyhow::bail;

pub const SUFFIX: &str = "-setup.exe";

/// The installer leaves its uninstaller next to the program; a build folder has none.
pub fn released(exe: &Path) -> bool {
    exe.with_file_name("unins000.exe").exists()
}

/// Runs the installer, which closes this app and starts the new version.
pub fn install(installer: &Path, relaunch: &str) -> anyhow::Result<()> {
    let status = Command::new(installer)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .arg(format!("/RELAUNCH={relaunch}"))
        .status()?;
    bail!("the installer stopped ({status})")
}
