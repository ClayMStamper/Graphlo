//! New versions, from the releases on GitHub. The installer is only run when
//! its size and SHA-256 are the ones GitHub published for it.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

const API: &str = "https://api.github.com/repos/ClayMStamper/Graphlo/releases/latest";
const RELEASES: &str = "https://github.com/ClayMStamper/Graphlo/releases";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MOST: u64 = 256 * 1024 * 1024;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Debug, PartialEq)]
struct Installer {
    version: String,
    name: String,
    size: u64,
    sha256: String,
}

#[derive(Serialize)]
pub struct Versions {
    current: &'static str,
    /// A newer version, if there is one.
    newer: Option<String>,
    /// Graphlo can install it by itself on this system.
    installs: bool,
}

fn version(v: &str) -> Option<[u32; 3]> {
    let mut parts = v.split('.').map(|p| p.parse().ok().filter(|n: &u32| n.to_string() == p));
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

fn asset_name(system: &str, version: &str) -> Option<String> {
    match system {
        "windows" => Some(format!("Graphlo_{version}_x64-setup.exe")),
        "macos" => Some(format!("Graphlo_{version}_universal.dmg")),
        _ => None,
    }
}

/// The version of a release, if it is newer than `current`.
fn newer(r: &Release, current: &str) -> Result<Option<String>, String> {
    let odd = "The latest release has a version Graphlo cannot read.";
    let tag = r.tag_name.strip_prefix('v').ok_or(odd)?;
    let is_newer = version(tag).ok_or(odd)? > version(current).ok_or(odd)?;
    Ok((is_newer && !r.draft && !r.prerelease).then(|| tag.to_string()))
}

fn installer(r: &Release, system: &str, version: &str) -> Result<Installer, String> {
    let name = asset_name(system, version).ok_or("Get the new version from the releases page on this system.")?;
    let a = r.assets.iter().find(|a| a.name == name).ok_or("This release has no installer for this system.")?;
    let sha256 = a
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("GitHub did not publish a checksum for this installer.")?
        .to_ascii_lowercase();
    if !(1..=MOST).contains(&a.size) {
        return Err("GitHub reports an odd size for this installer.".into());
    }
    Ok(Installer { version: version.into(), name, size: a.size, sha256 })
}

fn is_intact(bytes: &[u8], i: &Installer) -> bool {
    let sum: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    bytes.len() as u64 == i.size && sum == i.sha256
}

fn http() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("graphlo-update")
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())
}

async fn latest() -> Result<Release, String> {
    let r = http()?.get(API).header("Accept", "application/vnd.github+json").send().await;
    let r = r.map_err(|_| "GitHub could not be reached. Check your connection.")?;
    match r.status().as_u16() {
        200 => r.json().await.map_err(|e| format!("Could not read the latest release: {e}")),
        404 => Err("Graphlo has no published release yet.".into()),
        403 | 429 => Err("GitHub is limiting checks from this network. Try again in an hour.".into()),
        s => Err(format!("GitHub answered with error {s}.")),
    }
}

pub async fn check() -> Result<Versions, String> {
    let newer = newer(&latest().await?, CURRENT)?;
    Ok(Versions { current: CURRENT, newer, installs: asset_name(std::env::consts::OS, "").is_some() })
}

/// Downloads the newest installer, checks it and opens it. The app has to
/// close after this, or there would be nothing to replace.
pub async fn install() -> Result<(), String> {
    let release = latest().await?;
    let version = newer(&release, CURRENT)?.ok_or("You already have the latest version.")?;
    let i = installer(&release, std::env::consts::OS, &version)?;
    let url = format!("{RELEASES}/download/v{}/{}", i.version, i.name);
    let broken = |e: reqwest::Error| format!("The download failed: {}", e.without_url());
    let mut r = http()?.get(url).send().await.and_then(|r| r.error_for_status()).map_err(broken)?;
    let mut bytes = Vec::with_capacity(i.size as usize);
    while let Some(some) = r.chunk().await.map_err(broken)? {
        bytes.extend_from_slice(&some);
        if bytes.len() as u64 > i.size {
            break;
        }
    }
    if !is_intact(&bytes, &i) {
        return Err("The download is not what GitHub says it should be, so it was not opened. Try again.".into());
    }
    open(&save(&bytes, &i.name)?)
}

/// Into a new folder with a name nobody could have prepared.
fn save(bytes: &[u8], name: &str) -> Result<PathBuf, String> {
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(|e| e.to_string())?;
    let tail: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let folder = std::env::temp_dir().join(format!("graphlo-update-{tail}"));
    std::fs::create_dir(&folder).map_err(|e| e.to_string())?;
    let path = folder.join(name);
    std::fs::write(&path, bytes).map_err(|e| format!("Could not save the installer: {e}"))?;
    Ok(path)
}

fn open(path: &Path) -> Result<(), String> {
    let mut command = if cfg!(windows) {
        let mut c = std::process::Command::new(path);
        // Show progress only, and start Graphlo again at the end.
        c.args(["/P", "/R", "/UPDATE"]);
        c
    } else {
        let mut c = std::process::Command::new("/usr/bin/open");
        c.arg(path);
        c
    };
    command.spawn().map(drop).map_err(|e| format!("Could not open the installer: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> Release {
        let digest = Some(format!("sha256:{}", "Ab".repeat(32)));
        let assets = ["Graphlo_0.4.0_x64-setup.exe", "Graphlo_0.4.0_universal.dmg"];
        let assets = assets.map(|n| Asset { name: n.into(), size: 3, digest: digest.clone() }).into();
        Release { tag_name: tag.into(), draft: false, prerelease: false, assets }
    }

    #[test]
    fn only_newer_finished_versions_count() {
        assert_eq!(newer(&release("v0.4.0"), "0.3.9"), Ok(Some("0.4.0".into())));
        assert_eq!(newer(&release("v0.10.0"), "0.9.0"), Ok(Some("0.10.0".into())));
        for old in ["v0.3.9", "v0.3.0"] {
            assert_eq!(newer(&release(old), "0.3.9"), Ok(None));
        }
        assert_eq!(newer(&Release { prerelease: true, ..release("v1.0.0") }, "0.3.0"), Ok(None));
        for odd in ["0.4.0", "v0.4", "v0.4.0.1", "v0.04.0", "v../../x"] {
            assert!(newer(&release(odd), "0.3.0").is_err(), "{odd}");
        }
    }

    #[test]
    fn an_installer_needs_a_checksum_that_matches() {
        let mut r = release("v0.4.0");
        let i = installer(&r, "windows", "0.4.0").unwrap();
        assert_eq!((i.name.as_str(), i.sha256.as_str()), ("Graphlo_0.4.0_x64-setup.exe", "ab".repeat(32).as_str()));
        assert!(!is_intact(b"abc", &i));
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(is_intact(b"abc", &Installer { sha256: sum.into(), ..i }));
        assert!(installer(&r, "macos", "0.4.0").is_ok());
        assert!(installer(&r, "linux", "0.4.0").is_err());
        r.assets[0].digest = None;
        assert!(installer(&r, "windows", "0.4.0").is_err());
    }

    /// The updater looks for the names that the bundler and the release
    /// workflow give the files.
    #[test]
    fn the_release_workflow_uses_the_same_names() {
        let flow = include_str!("../../.github/workflows/release.yml");
        assert!(flow.contains("Graphlo_${version}_x64-setup.exe"));
        assert!(flow.contains("Graphlo_${version}_universal.dmg"));
        assert!(version(CURRENT).is_some());
    }
}
