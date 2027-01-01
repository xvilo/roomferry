//! Finds, downloads and installs newer versions from the project's GitHub releases.

#[cfg(any(test, not(target_os = "macos")))]
#[cfg(unix)]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(all(unix, not(target_os = "macos")))]
use self::linux as platform;
#[cfg(target_os = "macos")]
use self::macos as platform;
#[cfg(windows)]
use self::windows as platform;

use std::{
    fmt,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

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

/// A verified installer or package on disk.
#[derive(Clone, Debug)]
pub struct Ready {
    pub version: Version,
    installer: PathBuf,
}

/// Only a released copy can update itself; a self-built one can't.
pub fn supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| std::env::current_exe().is_ok_and(|exe| platform::released(&exe)))
}

/// Downloads the installer of the latest release if it is newer than `than`.
pub fn fetch(than: Version) -> anyhow::Result<Option<Ready>> {
    // Lets a test copy of the app use a local server.
    let test_url = std::env::var("ROOMFERRY_UPDATE_URL").ok();
    let downloads = dirs::cache_dir()
        .context("no folder for downloads")?
        .join("roomferry")
        .join("update");
    let from = Source {
        url: test_url.as_deref().unwrap_or(LATEST),
        https_only: test_url.is_none(),
        suffix: platform::SUFFIX,
    };
    from.fetch(than, &downloads)
}

/// Where the releases are listed and which of their files is for this system.
struct Source<'a> {
    url: &'a str,
    https_only: bool,
    /// How the file ends, after `RoomFerry-<version>`.
    suffix: &'a str,
}

impl Source<'_> {
    /// Leaves the verified file in `downloads`, which it empties first.
    fn fetch(&self, than: Version, downloads: &Path) -> anyhow::Result<Option<Ready>> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(self.https_only)
            .user_agent(concat!("roomferry/", env!("CARGO_PKG_VERSION")))
            .timeout_global(Some(Duration::from_secs(600)))
            .build()
            .into();
        let release: Release = match agent.get(self.url).call() {
            Ok(mut response) => response.body_mut().read_json()?,
            // Nothing has been released yet.
            Err(ureq::Error::StatusCode(404)) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let Some((version, asset)) = newer(&release, than, self.suffix) else {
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

        // Earlier downloads; the last one may have installed the version that runs now.
        let _ = std::fs::remove_dir_all(downloads);
        std::fs::create_dir_all(downloads)?;
        let installer = downloads.join(format!("RoomFerry-{version}{}", self.suffix));
        std::fs::write(&installer, bytes)?;
        Ok(Some(Ready { version, installer }))
    }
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
    /// Replaces this app with the new version and starts that. The new one closes this
    /// app, so this only returns if that failed.
    pub fn install(&self, show: bool) -> anyhow::Result<()> {
        log::info!("installing version {}", self.version);
        let relaunch = if show { "--open" } else { "--background" };
        platform::install(&self.installer, relaunch)
    }
}

/// Runs the shell script `restart` with `installed` as `$0` and `relaunch` as `$1`. The
/// script asks this app to quit and starts the new one, as the Windows installer does.
#[cfg(unix)]
fn restart(installed: &Path, restart: &str, relaunch: &str) -> anyhow::Result<()> {
    std::process::Command::new("/bin/sh")
        .args(["-c", restart])
        .arg(installed)
        .arg(relaunch)
        .spawn()?;
    std::thread::sleep(Duration::from_secs(60));
    bail!("the new version didn't start")
}

#[cfg(unix)]
fn run(command: &mut std::process::Command) -> anyhow::Result<()> {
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
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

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

    /// Serves a release with one file, like GitHub does, and returns its address.
    fn serve(file: &'static [u8], digest: String) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let release = format!(
            r#"{{"assets":[{{"name":"RoomFerry-9.9.9-test.bin","browser_download_url":"{address}/file","digest":"{digest}"}}]}}"#
        );
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut request = [0; 2048];
                let read = stream.read(&mut request).unwrap_or(0);
                let body = if request[..read].starts_with(b"GET /file") {
                    file
                } else {
                    release.as_bytes()
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        address
    }

    fn fetch_from(url: &str, than: Version, downloads: &Path) -> anyhow::Result<Option<Ready>> {
        let source = Source {
            url,
            https_only: false,
            suffix: "-test.bin",
        };
        source.fetch(than, downloads)
    }

    fn downloads(test: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("roomferry-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn a_newer_release_is_downloaded_and_checked() {
        let digest = format!("sha256:{:x}", Sha256::digest(b"new version"));
        let url = serve(b"new version", digest);
        let folder = downloads("fetch");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("older"), b"old").unwrap();

        let ready = fetch_from(&url, Version(0, 1, 0), &folder)
            .unwrap()
            .unwrap();
        assert_eq!(ready.version, Version(9, 9, 9));
        assert_eq!(std::fs::read(&ready.installer).unwrap(), b"new version");
        assert!(
            !folder.join("older").exists(),
            "earlier downloads are removed"
        );

        assert!(
            fetch_from(&url, Version(9, 9, 9), &folder)
                .unwrap()
                .is_none()
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_download_with_the_wrong_checksum_is_not_kept() {
        let digest = format!("sha256:{:x}", Sha256::digest(b"what was released"));
        let url = serve(b"something else", digest);
        let folder = downloads("damaged");
        assert!(fetch_from(&url, Version(0, 1, 0), &folder).is_err());
        assert!(!folder.exists());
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
