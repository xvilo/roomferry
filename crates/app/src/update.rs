//! Finds, downloads and installs newer versions from the project's GitHub releases.

#[cfg(unix)]
use std::path::Path;
use std::{fmt, path::PathBuf, process::Command, sync::OnceLock, time::Duration};

use anyhow::{Context, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// GitHub answers with the newest published release: never a draft, a pre-release or a bare tag.
const LATEST: &str = "https://api.github.com/repos/xvilo/roomferry/releases/latest";
const MAX_SIZE: u64 = 200 * 1024 * 1024;
/// How the release file for this system ends, after `RoomFerry-<version>`.
const SUFFIX: &str = if cfg!(windows) {
    "-setup.exe"
} else if cfg!(target_os = "macos") {
    "-macos.zip"
} else {
    "-linux-x86_64.tar.gz"
};
/// Matches apps that Apple notarized for the team that releases RoomFerry. A stolen
/// GitHub login alone can't publish an update that passes this.
#[cfg(target_os = "macos")]
const SIGNED_BY_US: &str = "-R=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"U7B984A2DY\"";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u32, u32, u32);

impl Version {
    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("the version in Cargo.toml is x.y.z")
    }

    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|p| p.parse().ok());
        let version = Self(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Deserialize)]
struct Release {
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    /// `sha256:<hex>`, computed by GitHub when the file was uploaded.
    digest: Option<String>,
}

/// A verified installer or package on disk.
#[derive(Clone, Debug)]
pub struct Ready {
    pub version: Version,
    installer: PathBuf,
}

/// Only a released copy can update itself; a self-built one can't.
pub fn supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| std::env::current_exe().is_ok_and(|exe| released(&exe)))
}

#[cfg(windows)]
fn released(exe: &std::path::Path) -> bool {
    exe.with_file_name("unins000.exe").exists()
}

/// macOS runs a downloaded app that was never moved from a read-only copy of it.
#[cfg(target_os = "macos")]
fn released(exe: &Path) -> bool {
    bundle(exe).is_some_and(|app| !app.starts_with("/private/var/folders") && signed_by_us(app))
}

/// The release package has this file next to the program; a build folder doesn't.
#[cfg(all(unix, not(target_os = "macos")))]
fn released(exe: &Path) -> bool {
    cfg!(all(target_os = "linux", target_arch = "x86_64"))
        && exe.with_file_name("LICENSE-libxkbcommon.txt").exists()
}

/// The `.app` folder that `exe` is in.
#[cfg(target_os = "macos")]
fn bundle(exe: &Path) -> Option<&Path> {
    let app = exe.parent()?.parent()?.parent()?;
    (app.extension()? == "app").then_some(app)
}

#[cfg(target_os = "macos")]
fn signed_by_us(app: &Path) -> bool {
    Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict", SIGNED_BY_US])
        .arg(app)
        .output()
        .is_ok_and(|output| output.status.success())
}

/// Downloads the installer of the latest release if it is newer than `than`.
pub fn fetch(than: Version) -> anyhow::Result<Option<Ready>> {
    // Lets tests use a local server.
    let test_url = std::env::var("ROOMFERRY_UPDATE_URL").ok();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(test_url.is_none())
        .user_agent(concat!("roomferry/", env!("CARGO_PKG_VERSION")))
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into();
    let release: Release = match agent.get(test_url.as_deref().unwrap_or(LATEST)).call() {
        Ok(mut response) => response.body_mut().read_json()?,
        // Nothing has been released yet.
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let Some((version, asset)) = newer(&release, than, SUFFIX) else {
        return Ok(None);
    };
    log::info!("downloading version {version}");
    let bytes = agent
        .get(&asset.browser_download_url)
        .call()?
        .body_mut()
        .with_config()
        .limit(MAX_SIZE)
        .read_to_vec()?;
    verify(&bytes, asset.digest.as_deref())?;

    let dir = dirs::cache_dir()
        .context("no folder for downloads")?
        .join("roomferry")
        .join("update");
    // Earlier downloads; the last one may have installed the version that runs now.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let installer = dir.join(format!("RoomFerry-{version}{SUFFIX}"));
    std::fs::write(&installer, bytes)?;
    Ok(Some(Ready { version, installer }))
}

/// The version comes from the file's name, which the build takes from Cargo.toml.
fn newer<'a>(release: &'a Release, than: Version, suffix: &str) -> Option<(Version, &'a Asset)> {
    release
        .assets
        .iter()
        .filter_map(|asset| {
            let name = asset.name.strip_prefix("RoomFerry-")?;
            Some((Version::parse(name.strip_suffix(suffix)?)?, asset))
        })
        .filter(|(version, _)| *version > than)
        .max_by_key(|(version, _)| *version)
}

fn verify(bytes: &[u8], digest: Option<&str>) -> anyhow::Result<()> {
    let expected = digest
        .and_then(|d| d.strip_prefix("sha256:"))
        .context("GitHub gave no checksum for the update")?;
    if !format!("{:x}", Sha256::digest(bytes)).eq_ignore_ascii_case(expected) {
        bail!("the downloaded update is damaged");
    }
    Ok(())
}

impl Ready {
    /// Runs the installer, which closes this app and starts the new version. So this
    /// only returns if that failed.
    #[cfg(windows)]
    pub fn install(&self, show: bool) -> anyhow::Result<()> {
        log::info!("installing version {}", self.version);
        let relaunch = if show { "--open" } else { "--background" };
        let status = Command::new(&self.installer)
            .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .arg(format!("/RELAUNCH={relaunch}"))
            .status()?;
        bail!("the installer stopped ({status})")
    }

    /// Puts the new version where this one is and starts it. The new one asks this app
    /// to quit, as the Windows installer does. So this only returns if that failed.
    #[cfg(unix)]
    pub fn install(&self, show: bool) -> anyhow::Result<()> {
        log::info!("installing version {}", self.version);
        let exe = std::env::current_exe()?;
        let (installed, restart) = self.replace(&exe)?;
        Command::new("/bin/sh")
            .args(["-c", restart])
            .arg(installed)
            .arg(if show { "--open" } else { "--background" })
            .spawn()?;
        std::thread::sleep(Duration::from_secs(60));
        bail!("the new version didn't start")
    }

    /// Returns what was replaced and the shell script that restarts it, as `$0`.
    #[cfg(target_os = "macos")]
    fn replace(&self, exe: &Path) -> anyhow::Result<(PathBuf, &'static str)> {
        let app = bundle(exe).context("not running from an app")?;
        // Next to the app, so that moving it in place can't cross to another disk.
        let unpacked = app.with_extension("update");
        let old = app.with_extension("old");
        let _ = std::fs::remove_dir_all(&unpacked);
        let _ = std::fs::remove_dir_all(&old);
        run(Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(&self.installer)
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
        let restart =
            r#""$0/Contents/MacOS/roomferry" --quit; exec /usr/bin/open -n "$0" --args "$1""#;
        Ok((app.to_owned(), restart))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    fn replace(&self, exe: &Path) -> anyhow::Result<(PathBuf, &'static str)> {
        let folder = exe.parent().context("no parent folder")?;
        // Next to the program, so that moving it in place can't cross to another disk.
        let unpacked = folder.join(".roomferry-update");
        let _ = std::fs::remove_dir_all(&unpacked);
        std::fs::create_dir(&unpacked)?;
        // Without the package's top folder, whose name has the version in it.
        run(Command::new("tar")
            .arg("-xzf")
            .arg(&self.installer)
            .args(["--strip-components=1", "-C"])
            .arg(&unpacked))?;
        // Linux keeps the running program alive when its file is replaced.
        for file in std::fs::read_dir(&unpacked)? {
            let file = file?;
            std::fs::rename(file.path(), folder.join(file.file_name()))?;
        }
        let _ = std::fs::remove_dir_all(&unpacked);
        Ok((exe.to_owned(), r#""$0" --quit; exec "$0" "$1""#))
    }
}

#[cfg(unix)]
fn run(command: &mut Command) -> anyhow::Result<()> {
    let output = command.output()?;
    if !output.status.success() {
        bail!(
            "{}",
            String::from_utf8_lossy(&output.stderr).trim().to_owned()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(names: &[&str]) -> Release {
        let assets = names.iter().map(|name| Asset {
            name: (*name).into(),
            browser_download_url: String::new(),
            digest: None,
        });
        Release {
            assets: assets.collect(),
        }
    }

    #[test]
    fn only_newer_installers_count() {
        let found = |names: &[&str]| {
            newer(&release(names), Version(0, 9, 0), "-setup.exe")
                .map(|(version, _)| version.to_string())
        };
        assert_eq!(
            found(&["RoomFerry-0.10.0-setup.exe"]),
            Some("0.10.0".into())
        );
        assert_eq!(found(&["RoomFerry-0.9.0-setup.exe"]), None);
        assert_eq!(found(&["RoomFerry-0.8.9-setup.exe"]), None);
        assert_eq!(found(&["SHA256SUMS.txt", "RoomFerry-1.0-setup.exe"]), None);
        assert_eq!(found(&[]), None);
        assert_eq!(found(&["RoomFerry-0.10.0-macos.zip"]), None);
    }

    #[test]
    fn unverified_downloads_are_refused() {
        let good = "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        assert!(verify(b"hello", Some(good)).is_ok());
        assert!(verify(b"hellO", Some(good)).is_err());
        assert!(verify(b"hello", Some("md5:5d41402abc4b2a76b9719d911017c592")).is_err());
        assert!(verify(b"hello", None).is_err());
    }
}
