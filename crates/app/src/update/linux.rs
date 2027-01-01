// Also built for the tests on macOS, where only the unpacking is used.
#![cfg_attr(target_os = "macos", allow(dead_code))]

use std::{path::Path, process::Command};

use anyhow::Context;

use super::{restart, run};

pub const SUFFIX: &str = "-linux-x86_64.tar.gz";

/// The release package has this file next to the program; a build folder doesn't.
pub fn released(exe: &Path) -> bool {
    cfg!(all(target_os = "linux", target_arch = "x86_64"))
        && exe.with_file_name("LICENSE-libxkbcommon.txt").exists()
}

/// Puts the files from the package where this program is and starts the new one.
pub fn install(package: &Path, relaunch: &str) -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    unpack_over(package, exe.parent().context("no parent folder")?)?;
    restart(&exe, r#""$0" --quit; exec "$0" "$1""#, relaunch)
}

/// Replaces the files in `folder` with those in the package and leaves the others.
fn unpack_over(package: &Path, folder: &Path) -> anyhow::Result<()> {
    // In the folder itself, so that moving a file in place can't cross to another disk.
    let unpacked = folder.join(".roomferry-update");
    let _ = std::fs::remove_dir_all(&unpacked);
    std::fs::create_dir(&unpacked)?;
    // Without the package's top folder, whose name has the version in it.
    run(Command::new("tar")
        .arg("-xzf")
        .arg(package)
        .args(["--strip-components=1", "-C"])
        .arg(&unpacked))?;
    // Linux keeps the running program alive when its file is replaced.
    for file in std::fs::read_dir(&unpacked)? {
        let file = file?;
        std::fs::rename(file.path(), folder.join(file.file_name()))?;
    }
    let _ = std::fs::remove_dir_all(&unpacked);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_replaces_the_program_and_keeps_other_files() {
        let work = std::env::temp_dir().join(format!("roomferry-unpack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        let (new, installed) = (work.join("RoomFerry-9.9.9-linux-x86_64"), work.join("app"));
        std::fs::create_dir_all(&new).unwrap();
        std::fs::create_dir_all(&installed).unwrap();
        std::fs::write(new.join("roomferry"), "new").unwrap();
        std::fs::write(new.join("LICENSE.txt"), "licence").unwrap();
        std::fs::write(installed.join("roomferry"), "old").unwrap();
        std::fs::write(installed.join("notes.txt"), "mine").unwrap();
        let package = work.join("package.tar.gz");
        run(Command::new("tar")
            .arg("-czf")
            .arg(&package)
            .arg("-C")
            .arg(&work)
            .arg("RoomFerry-9.9.9-linux-x86_64"))
        .unwrap();

        unpack_over(&package, &installed).unwrap();

        let read = |name| std::fs::read_to_string(installed.join(name)).unwrap();
        assert_eq!(read("roomferry"), "new");
        assert_eq!(read("LICENSE.txt"), "licence");
        assert_eq!(read("notes.txt"), "mine");
        assert!(!installed.join(".roomferry-update").exists());
        let _ = std::fs::remove_dir_all(work);
    }
}
