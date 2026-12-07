//! Where to download the desktop app (decision 39): the newest release's
//! installer for Windows and disk image for macOS, found with each update
//! check, so the welcome's **Download** buttons fetch the file itself.
//!
//! GitHub's `releases/latest/download/` links skip pre-releases, and the
//! desktop app's releases are pre-releases for now, so the check reads
//! GitHub's list of releases instead.

use serde::{Deserialize, Serialize};

/// GitHub's list of the desktop app's releases, newest first.
pub(super) const GITHUB_RELEASES: &str =
    "https://api.github.com/repos/accordion-suite/accordion-desktop/releases?per_page=10";
/// Where the desktop app's release files are. A link anywhere else is
/// ignored.
pub(super) const GITHUB_DOWNLOADS: &str =
    "https://github.com/accordion-suite/accordion-desktop/releases/download/";

/// The list is a few kilobytes per release, mostly release notes.
pub(super) const LIST_LIMIT: usize = 512 * 1024;

/// Where to look for the desktop app's releases.
#[derive(Clone)]
pub struct DesktopSource {
    /// The list of releases, in GitHub's format.
    pub releases: String,
    /// The start every download link must have.
    pub downloads: String,
}

impl DesktopSource {
    pub fn github() -> Self {
        Self {
            releases: GITHUB_RELEASES.to_owned(),
            downloads: GITHUB_DOWNLOADS.to_owned(),
        }
    }
}

/// One file to download.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Download {
    /// Such as `0.1.0`.
    pub version: String,
    pub url: String,
}

/// The newest download for each computer, where a release has one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopDownloads {
    pub windows: Option<Download>,
    pub mac: Option<Download>,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

/// Reads GitHub's list of releases. Each computer gets the newest full
/// release that has a file for it, or the newest pre-release while there's
/// none.
pub(super) fn read(list: &[u8], downloads: &str) -> Result<DesktopDownloads, String> {
    let releases: Vec<GithubRelease> = serde_json::from_slice(list)
        .map_err(|_| "GitHub's list of the desktop app's releases wasn't readable".to_owned())?;
    let find = |is_file: fn(&str) -> bool| {
        let newest = |prerelease: bool| {
            releases
                .iter()
                .filter(|release| !release.draft && release.prerelease == prerelease)
                .find_map(|release| {
                    let asset = release.assets.iter().find(|asset| {
                        is_file(&asset.name) && asset.browser_download_url.starts_with(downloads)
                    })?;
                    Some(Download {
                        version: release.tag_name.trim_start_matches('v').to_owned(),
                        url: asset.browser_download_url.clone(),
                    })
                })
        };
        newest(false).or_else(|| newest(true))
    };
    Ok(DesktopDownloads {
        windows: find(|name| name.ends_with("-setup.exe")),
        mac: find(|name| name.ends_with(".dmg")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool, files: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "tag_name": tag,
            "draft": false,
            "prerelease": prerelease,
            "body": "Notes",
            "assets": files.iter().map(|name| serde_json::json!({
                "name": name,
                "browser_download_url": format!("{GITHUB_DOWNLOADS}{tag}/{name}"),
            })).collect::<Vec<_>>(),
        })
    }

    fn read_list(releases: &[serde_json::Value]) -> DesktopDownloads {
        read(
            serde_json::to_vec(releases).unwrap().as_slice(),
            GITHUB_DOWNLOADS,
        )
        .unwrap()
    }

    #[test]
    fn pre_releases_count_until_theres_a_full_release() {
        let found = read_list(&[
            release(
                "v0.2.0",
                true,
                &[
                    "Accordion-windows-setup.exe",
                    "Accordion-mac.dmg",
                    "SHA256SUMS",
                ],
            ),
            release(
                "v0.1.0",
                true,
                &[
                    "Accordion_0.1.0_x64-setup.exe",
                    "Accordion_0.1.0_universal.dmg",
                ],
            ),
        ]);
        assert_eq!(
            found.windows,
            Some(Download {
                version: "0.2.0".into(),
                url: format!("{GITHUB_DOWNLOADS}v0.2.0/Accordion-windows-setup.exe"),
            })
        );
        assert_eq!(
            found.mac.unwrap().url,
            format!("{GITHUB_DOWNLOADS}v0.2.0/Accordion-mac.dmg")
        );

        // A newer pre-release doesn't replace a full release.
        let found = read_list(&[
            release(
                "v0.3.0",
                true,
                &["Accordion-windows-setup.exe", "Accordion-mac.dmg"],
            ),
            release("v0.2.0", false, &["Accordion-windows-setup.exe"]),
        ]);
        assert_eq!(found.windows.unwrap().version, "0.2.0");
        // macOS has no full release, so it gets the pre-release.
        assert_eq!(found.mac.unwrap().version, "0.3.0");
    }

    #[test]
    fn ignores_drafts_and_links_elsewhere() {
        let mut draft = release("v0.2.0", false, &["Accordion-windows-setup.exe"]);
        draft["draft"] = true.into();
        let mut elsewhere = release("v0.1.1", false, &["Accordion-windows-setup.exe"]);
        elsewhere["assets"][0]["browser_download_url"] =
            "https://example.com/Accordion-windows-setup.exe".into();
        let found = read_list(&[
            draft,
            elsewhere,
            release("v0.1.0", true, &["Accordion-mac.dmg"]),
        ]);
        assert_eq!(found.windows, None);
        assert_eq!(found.mac.unwrap().version, "0.1.0");
    }

    #[test]
    fn refuses_a_list_it_cant_read() {
        assert!(read(b"<html>", GITHUB_DOWNLOADS).is_err());
        assert_eq!(
            read(b"[]", GITHUB_DOWNLOADS).unwrap(),
            DesktopDownloads::default()
        );
    }
}
