//! Finds, downloads and installs newer versions from the project's GitHub releases.

use std::{fmt, path::PathBuf, process::Command, time::Duration};

use anyhow::{Context, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// GitHub answers with the newest published release: never a draft, a pre-release or a bare tag.
const LATEST: &str = "https://api.github.com/repos/xvilo/roomferry/releases/latest";
const MAX_SIZE: u64 = 200 * 1024 * 1024;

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

/// A verified installer on disk.
#[derive(Clone, Debug)]
pub struct Ready {
    pub version: Version,
    installer: PathBuf,
}

/// Only the installed Windows app can update itself; a copied or self-built exe can't.
pub fn supported() -> bool {
    cfg!(windows)
        && std::env::current_exe().is_ok_and(|exe| exe.with_file_name("unins000.exe").exists())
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
    let Some((version, asset)) = newer(&release, than) else {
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
    let installer = dir.join(format!("RoomFerry-{version}-setup.exe"));
    std::fs::write(&installer, bytes)?;
    Ok(Some(Ready { version, installer }))
}

/// The version comes from the installer's name, which the build takes from Cargo.toml.
fn newer(release: &Release, than: Version) -> Option<(Version, &Asset)> {
    release
        .assets
        .iter()
        .filter_map(|asset| {
            let name = asset.name.strip_prefix("RoomFerry-")?;
            Some((Version::parse(name.strip_suffix("-setup.exe")?)?, asset))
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
    pub fn install(&self, show: bool) -> anyhow::Result<()> {
        log::info!("installing version {}", self.version);
        let relaunch = if show { "--open" } else { "--background" };
        let status = Command::new(&self.installer)
            .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .arg(format!("/RELAUNCH={relaunch}"))
            .status()?;
        bail!("the installer stopped ({status})")
    }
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
            newer(&release(names), Version(0, 9, 0)).map(|(version, _)| version.to_string())
        };
        assert_eq!(
            found(&["RoomFerry-0.10.0-setup.exe"]),
            Some("0.10.0".into())
        );
        assert_eq!(found(&["RoomFerry-0.9.0-setup.exe"]), None);
        assert_eq!(found(&["RoomFerry-0.8.9-setup.exe"]), None);
        assert_eq!(found(&["SHA256SUMS.txt", "RoomFerry-1.0-setup.exe"]), None);
        assert_eq!(found(&[]), None);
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
