use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use semver::Version;
use serde::Deserialize;

const API: &str = "https://api.github.com/repos/carsondaly/OpenCAM/releases/latest";
pub const RELEASES: &str = "https://github.com/carsondaly/OpenCAM/releases/latest";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

impl Release {
    fn newer_version(&self, current: &Version) -> Option<Version> {
        if self.draft || self.prerelease {
            return None;
        }
        let tag = self.tag_name.strip_prefix('v').unwrap_or(&self.tag_name);
        let version = Version::parse(tag).ok()?;
        (version.pre.is_empty() && version.cmp_precedence(current).is_gt()).then_some(version)
    }
}

fn latest_release() -> Option<Version> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .max_redirects(0)
        .build();
    let mut response = ureq::Agent::new_with_config(config)
        .get(API)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", concat!("OpenCAM/", env!("CARGO_PKG_VERSION")))
        .call()
        .ok()?;
    let release: Release = response
        .body_mut()
        .with_config()
        .limit(256 * 1024)
        .read_json()
        .ok()?;
    release.newer_version(&Version::parse(env!("CARGO_PKG_VERSION")).ok()?)
}

pub fn check_in_background(context: eframe::egui::Context) -> Receiver<Option<Version>> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(latest_release());
        context.request_repaint();
    });
    receive
}

fn installer_preference_path() -> Option<PathBuf> {
    Some(
        std::env::current_exe()
            .ok()?
            .parent()?
            .join("opencam-updates.txt"),
    )
}

pub fn installer_preference() -> Option<bool> {
    match std::fs::read_to_string(installer_preference_path()?)
        .ok()?
        .trim()
    {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

pub fn save_installer_preference(enabled: bool) -> std::io::Result<()> {
    if let Some(path) = installer_preference_path().filter(|path| path.is_file()) {
        std::fs::write(path, if enabled { "1" } else { "0" })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_stable_release_tags_trigger_notification() {
        let current = Version::parse("0.0.2").unwrap();
        for (tag, draft, prerelease, expected) in [
            ("v0.0.10", false, false, true),
            ("0.1.0", false, false, true),
            ("v0.0.2+other-build", false, false, false),
            ("v0.0.1", false, false, false),
            ("v0.0.3-rc.1", false, false, false),
            ("v0.0.3", true, false, false),
            ("v0.0.3", false, true, false),
            ("invalid", false, false, false),
        ] {
            let release = Release {
                tag_name: tag.into(),
                draft,
                prerelease,
            };
            assert_eq!(release.newer_version(&current).is_some(), expected, "{tag}");
        }
    }
}
