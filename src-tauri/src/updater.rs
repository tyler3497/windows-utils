//! GitHub Releases updater integration for the Windows Utility Hub.
//!
//! Check and install commands talk to `tauri-plugin-updater`. User settings in
//! `%APPDATA%\WindowsUtils\settings.db` are never rewritten by an update: the
//! plugin downloads to a temporary directory, verifies the minisign signature,
//! and only then launches the installer. A failed or interrupted download
//! leaves the running app and the SQLite database untouched.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;
use tracing::{info, warn};
use windows_utils_core::{UpdateChannel, UpdatePreferences};

use crate::state::AppState;

/// Placeholder committed until Tyler generates a real updater keypair.
pub const PLACEHOLDER_PUBKEY: &str = "REPLACE_WITH_TAURI_SIGNING_PUBLIC_KEY";

/// Stable channel feed published by the GitHub Release workflow.
pub const STABLE_ENDPOINT: &str =
    "https://github.com/tyler3497/windows-utils/releases/latest/download/latest.json";

/// GitHub Releases API used to resolve the newest preview (including prereleases).
pub const RELEASES_API: &str = "https://api.github.com/repos/tyler3497/windows-utils/releases";

pub const PROGRESS_EVENT: &str = "updater://progress";
pub const STATUS_EVENT: &str = "updater://status";

const UNCONFIGURED_PUBKEY_REASON: &str = "Updater signing is not configured yet. Generate a Tauri signing keypair, put the public key in src-tauri/tauri.conf.json, and publish a signed GitHub Release. See docs/RELEASING.md.";
const NO_RELEASE_REASON: &str = "No GitHub Release has been published yet. Update checks will start working after the first signed release is available.";
const OFFLINE_MESSAGE: &str =
    "Could not reach GitHub Releases. Check the network connection and try again.";

static INSTALL_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

/// Structured result returned by [`check_for_updates`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum UpdateCheckResult {
    #[serde(rename_all = "camelCase")]
    UpToDate {
        current_version: String,
        message: String,
    },
    #[serde(rename_all = "camelCase")]
    UpdateAvailable {
        version: String,
        notes: Option<String>,
        date: Option<String>,
        current_version: String,
    },
    #[serde(rename_all = "camelCase")]
    Unconfigured { reason: String },
    #[serde(rename_all = "camelCase")]
    Error { message: String, offline: bool },
}

/// Download / install progress emitted on [`PROGRESS_EVENT`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub phase: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub percent: Option<f64>,
    pub message: Option<String>,
}

/// Versions that a release tag must match before installers are published.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectVersions {
    pub package_json: String,
    pub cargo_workspace: String,
    pub tauri_conf: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

/// True when `pubkey` is a real minisign public key rather than the committed placeholder.
pub fn pubkey_is_configured(pubkey: &str) -> bool {
    let trimmed = pubkey.trim();
    if trimmed.is_empty() || trimmed == PLACEHOLDER_PUBKEY {
        return false;
    }
    if trimmed.contains("REPLACE_WITH") || trimmed.contains("YOUR_PUBLIC_KEY") {
        return false;
    }
    // Tauri stores the minisign public key as base64 text, often beginning with
    // the encoded "untrusted comment:" line.
    trimmed.len() >= 40 && !trimmed.contains(char::is_whitespace)
}

/// Strip a leading `v` / `V` and return a normalized semver string when valid.
pub fn normalize_semver(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if is_valid_semver(without_v) {
        Some(without_v.to_string())
    } else {
        None
    }
}

/// Accept `MAJOR.MINOR.PATCH` with an optional pre-release suffix.
pub fn is_valid_semver(value: &str) -> bool {
    let (core, pre) = match value.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (value, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3 {
        return false;
    }
    if !parts
        .iter()
        .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
    {
        return false;
    }
    match pre {
        Some(pre) => {
            !pre.is_empty()
                && pre
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-')
        }
        None => true,
    }
}

/// Confirm a `vX.Y.Z` tag matches every project version field.
#[cfg(test)]
pub fn verify_release_versions(tag: &str, versions: &ProjectVersions) -> Result<String, String> {
    let tag_version = normalize_semver(tag).ok_or_else(|| {
        format!("release tag '{tag}' is not a valid semver tag (expected vMAJOR.MINOR.PATCH)")
    })?;
    if !tag.trim().starts_with('v') && !tag.trim().starts_with('V') {
        return Err(format!(
            "release tag '{tag}' must start with 'v' (example: v0.1.0)"
        ));
    }

    let fields = [
        ("package.json", versions.package_json.as_str()),
        (
            "Cargo.toml workspace.package.version",
            versions.cargo_workspace.as_str(),
        ),
        ("src-tauri/tauri.conf.json", versions.tauri_conf.as_str()),
    ];

    for (label, raw) in fields {
        let normalized = normalize_semver(raw)
            .ok_or_else(|| format!("{label} version '{raw}' is not valid semver"))?;
        if normalized != tag_version {
            return Err(format!(
                "release tag {tag} resolves to {tag_version}, but {label} is {normalized}"
            ));
        }
    }

    Ok(tag_version)
}

/// Map a raw updater / network failure onto a structured, non-crashing status.
pub fn classify_check_failure(raw: &str) -> UpdateCheckResult {
    let lower = raw.to_ascii_lowercase();
    if looks_unconfigured_pubkey(&lower) {
        return UpdateCheckResult::Unconfigured {
            reason: UNCONFIGURED_PUBKEY_REASON.to_string(),
        };
    }
    if looks_like_missing_release(&lower) {
        return UpdateCheckResult::Unconfigured {
            reason: NO_RELEASE_REASON.to_string(),
        };
    }
    if looks_offline(&lower) {
        return UpdateCheckResult::Error {
            message: OFFLINE_MESSAGE.to_string(),
            offline: true,
        };
    }
    UpdateCheckResult::Error {
        message: format!("Update check failed: {raw}"),
        offline: false,
    }
}

pub fn looks_offline(lower: &str) -> bool {
    const NEEDLES: &[&str] = &[
        "offline",
        "network",
        "timed out",
        "timeout",
        "dns",
        "connection refused",
        "connection reset",
        "failed to connect",
        "error sending request",
        "unreachable",
        "name or service not known",
        "no such host",
        "failed to lookup",
        "temporary failure in name resolution",
    ];
    NEEDLES.iter().any(|needle| lower.contains(needle))
}

pub fn looks_like_missing_release(lower: &str) -> bool {
    lower.contains("404")
        || lower.contains("not found")
        || lower.contains("no release")
        || (lower.contains("latest.json") && lower.contains("could not fetch"))
}

fn looks_unconfigured_pubkey(lower: &str) -> bool {
    lower.contains("public key")
        || lower.contains("pubkey")
        || lower.contains("minisign")
        || lower.contains("invalid key")
}

pub fn preview_latest_json_url(tag: &str) -> String {
    format!("https://github.com/tyler3497/windows-utils/releases/download/{tag}/latest.json")
}

pub fn current_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

pub fn read_configured_pubkey(app: &AppHandle) -> String {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|value| value.get("pubkey"))
        .and_then(|value| value.as_str())
        .unwrap_or(PLACEHOLDER_PUBKEY)
        .to_string()
}

pub fn updater_is_configured(app: &AppHandle) -> bool {
    pubkey_is_configured(&read_configured_pubkey(app))
}

/// Decide whether a startup check should run for the stored preferences.
pub fn should_check_on_startup(prefs: &UpdatePreferences) -> bool {
    prefs.check_on_startup
}

/// Decide whether an available update should download without another click.
pub fn should_auto_install(prefs: &UpdatePreferences) -> bool {
    prefs.auto_download
}

pub fn emit_progress(app: &AppHandle, progress: UpdateProgress) {
    if let Err(err) = app.emit(PROGRESS_EVENT, progress) {
        warn!(error = %err, "failed to emit updater progress");
    }
}

pub fn emit_status(app: &AppHandle, status: &UpdateCheckResult) {
    if let Err(err) = app.emit(STATUS_EVENT, status) {
        warn!(error = %err, "failed to emit updater status");
    }
}

/// Check GitHub Releases for a newer signed build.
pub async fn check_for_updates(app: AppHandle) -> UpdateCheckResult {
    let current_version = current_app_version();
    if !updater_is_configured(&app) {
        let result = UpdateCheckResult::Unconfigured {
            reason: UNCONFIGURED_PUBKEY_REASON.to_string(),
        };
        store_check_result(&app, result.clone(), None);
        return result;
    }

    let prefs = load_preferences(&app);
    let endpoint = match resolve_endpoint(&prefs.channel).await {
        Ok(endpoint) => endpoint,
        Err(result) => {
            store_check_result(&app, result.clone(), None);
            return result;
        }
    };

    let parsed = match url::Url::parse(&endpoint) {
        Ok(url) => url,
        Err(err) => {
            let result = UpdateCheckResult::Error {
                message: format!("Updater endpoint is invalid: {err}"),
                offline: false,
            };
            store_check_result(&app, result.clone(), None);
            return result;
        }
    };

    let updater = match app
        .updater_builder()
        .endpoints(vec![parsed])
        .and_then(|builder| builder.timeout(Duration::from_secs(20)).build())
    {
        Ok(updater) => updater,
        Err(err) => {
            let result = classify_check_failure(&err.to_string());
            store_check_result(&app, result.clone(), None);
            return result;
        }
    };

    match updater.check().await {
        Ok(Some(update)) => {
            let result = UpdateCheckResult::UpdateAvailable {
                version: update.version.clone(),
                notes: update.body.clone(),
                date: update.date.map(|date| date.to_string()),
                current_version,
            };
            store_check_result(&app, result.clone(), Some(update));
            result
        }
        Ok(None) => {
            let result = UpdateCheckResult::UpToDate {
                current_version: current_version.clone(),
                message: format!("Windows Utils {current_version} is up to date."),
            };
            store_check_result(&app, result.clone(), None);
            result
        }
        Err(err) => {
            let result = classify_check_failure(&err.to_string());
            store_check_result(&app, result.clone(), None);
            result
        }
    }
}

/// Download, verify, and apply a pending update. Settings in app data are left alone.
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    if INSTALL_IN_PROGRESS.swap(true, Ordering::SeqCst) {
        return Err("An update is already being installed.".into());
    }

    let outcome = install_update_inner(app.clone()).await;
    INSTALL_IN_PROGRESS.store(false, Ordering::SeqCst);

    if let Err(message) = &outcome {
        emit_progress(
            &app,
            UpdateProgress {
                phase: "error".into(),
                downloaded: 0,
                total: None,
                percent: None,
                message: Some(message.clone()),
            },
        );
    }

    outcome
}

async fn install_update_inner(app: AppHandle) -> Result<(), String> {
    if !updater_is_configured(&app) {
        return Err(UNCONFIGURED_PUBKEY_REASON.to_string());
    }

    let pending = take_pending_update(&app);
    let update = match pending {
        Some(update) => update,
        None => match check_for_updates(app.clone()).await {
            UpdateCheckResult::UpdateAvailable { .. } => {
                take_pending_update(&app).ok_or_else(|| {
                    "No update is available to install. Check for updates and try again."
                        .to_string()
                })?
            }
            UpdateCheckResult::UpToDate { message, .. } => return Err(message),
            UpdateCheckResult::Unconfigured { reason } => return Err(reason),
            UpdateCheckResult::Error { message, .. } => return Err(message),
        },
    };

    emit_progress(
        &app,
        UpdateProgress {
            phase: "started".into(),
            downloaded: 0,
            total: None,
            percent: Some(0.0),
            message: Some(format!("Downloading Windows Utils {}…", update.version)),
        },
    );

    let mut downloaded: u64 = 0;
    let progress_app = app.clone();
    let finish_app = app.clone();

    // download_and_install verifies the minisign signature before the installer
    // runs. The payload is written to a temp directory, so a cancelled or
    // failed download cannot replace the installed app or settings.db.
    let install_result = update
        .download_and_install(
            move |chunk_length, content_length| {
                downloaded = downloaded.saturating_add(chunk_length as u64);
                let percent = content_length.and_then(|total| {
                    if total == 0 {
                        None
                    } else {
                        Some(((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0))
                    }
                });
                emit_progress(
                    &progress_app,
                    UpdateProgress {
                        phase: "downloading".into(),
                        downloaded,
                        total: content_length,
                        percent,
                        message: None,
                    },
                );
            },
            move || {
                emit_progress(
                    &finish_app,
                    UpdateProgress {
                        phase: "installing".into(),
                        downloaded: 0,
                        total: None,
                        percent: Some(100.0),
                        message: Some(
                            "Download verified. Installing the update and restarting…".into(),
                        ),
                    },
                );
            },
        )
        .await;

    match install_result {
        Ok(()) => {
            emit_progress(
                &app,
                UpdateProgress {
                    phase: "finished".into(),
                    downloaded: 0,
                    total: None,
                    percent: Some(100.0),
                    message: Some("Update installed. Restarting Windows Utils…".into()),
                },
            );
            info!("update installed; restarting");
            app.restart();
        }
        Err(err) => {
            warn!(error = %err, "update download or install failed");
            Err(format!(
                "The update could not be installed. The current app and saved settings were left unchanged. ({err})"
            ))
        }
    }
}

/// Honor SQLite update preferences after the hub finishes starting.
pub fn spawn_startup_update_check(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let prefs = load_preferences(&app);
        if !should_check_on_startup(&prefs) {
            info!("skipping startup update check; preference is disabled");
            return;
        }

        let status = check_for_updates(app.clone()).await;
        emit_status(&app, &status);

        if should_auto_install(&prefs) {
            if let UpdateCheckResult::UpdateAvailable { version, .. } = &status {
                info!(version, "auto-downloading update from startup preference");
                if let Err(err) = install_update(app.clone()).await {
                    warn!(error = %err, "automatic update install failed");
                    emit_status(
                        &app,
                        &UpdateCheckResult::Error {
                            message: err,
                            offline: false,
                        },
                    );
                }
            }
        }
    });
}

async fn resolve_endpoint(channel: &UpdateChannel) -> Result<String, UpdateCheckResult> {
    match channel {
        UpdateChannel::Stable => Ok(STABLE_ENDPOINT.to_string()),
        UpdateChannel::Preview => resolve_preview_endpoint().await,
    }
}

async fn resolve_preview_endpoint() -> Result<String, UpdateCheckResult> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("WindowsUtils-Updater")
        .build()
        .map_err(|err| classify_check_failure(&err.to_string()))?;

    let response = client
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|err| classify_check_failure(&err.to_string()))?;

    if response.status().as_u16() == 404 {
        return Err(UpdateCheckResult::Unconfigured {
            reason: NO_RELEASE_REASON.to_string(),
        });
    }
    if !response.status().is_success() {
        return Err(classify_check_failure(&format!(
            "GitHub Releases API returned HTTP {}",
            response.status()
        )));
    }

    let releases: Vec<GithubRelease> = response
        .json()
        .await
        .map_err(|err| classify_check_failure(&err.to_string()))?;

    let chosen = releases
        .into_iter()
        .find(|release| !release.draft)
        .ok_or_else(|| UpdateCheckResult::Unconfigured {
            reason: NO_RELEASE_REASON.to_string(),
        })?;

    if normalize_semver(&chosen.tag_name).is_none() {
        return Err(UpdateCheckResult::Error {
            message: format!(
                "Preview channel found release tag '{}', which is not valid semver.",
                chosen.tag_name
            ),
            offline: false,
        });
    }

    info!(
        tag = %chosen.tag_name,
        prerelease = chosen.prerelease,
        "resolved preview update channel"
    );
    Ok(preview_latest_json_url(&chosen.tag_name))
}

fn load_preferences(app: &AppHandle) -> UpdatePreferences {
    app.try_state::<AppState>()
        .and_then(|state| state.db.load_app_settings().ok())
        .map(|settings| settings.updates)
        .unwrap_or_default()
}

fn store_check_result(
    app: &AppHandle,
    result: UpdateCheckResult,
    pending: Option<tauri_plugin_updater::Update>,
) {
    if let Some(state) = app.try_state::<AppState>() {
        *state.last_update_check.lock() = Some(result);
        *state.pending_update.lock() = pending;
    }
}

fn take_pending_update(app: &AppHandle) -> Option<tauri_plugin_updater::Update> {
    app.try_state::<AppState>()
        .and_then(|state| state.pending_update.lock().take())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_pubkey_is_not_configured() {
        assert!(!pubkey_is_configured(""));
        assert!(!pubkey_is_configured(PLACEHOLDER_PUBKEY));
        assert!(!pubkey_is_configured(
            "REPLACE_WITH_TAURI_SIGNING_PUBLIC_KEY"
        ));
        assert!(!pubkey_is_configured("YOUR_PUBLIC_KEY"));
    }

    #[test]
    fn realistic_minisign_pubkey_is_configured() {
        let pubkey = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDRBQzEyM0FCQ0Q1NTY3ODkKUldTbGFzYmpwWXVjVEdGc2JHOWpZV3hzWVhOemQyOHlNREUzTURBd01EQXdNREF3TVE9PQo=";
        assert!(pubkey_is_configured(pubkey));
    }

    #[test]
    fn normalize_semver_accepts_tags_and_plain_versions() {
        assert_eq!(normalize_semver("v0.1.0").as_deref(), Some("0.1.0"));
        assert_eq!(normalize_semver("0.1.0").as_deref(), Some("0.1.0"));
        assert_eq!(
            normalize_semver("v1.2.3-beta.1").as_deref(),
            Some("1.2.3-beta.1")
        );
        assert_eq!(normalize_semver("1.2"), None);
        assert_eq!(normalize_semver("v1.2.3.4"), None);
        assert_eq!(normalize_semver("release-1"), None);
    }

    #[test]
    fn release_tag_must_match_every_manifest() {
        let versions = ProjectVersions {
            package_json: "0.1.0".into(),
            cargo_workspace: "0.1.0".into(),
            tauri_conf: "0.1.0".into(),
        };
        assert_eq!(
            verify_release_versions("v0.1.0", &versions).unwrap(),
            "0.1.0"
        );

        let mismatch = ProjectVersions {
            package_json: "0.1.0".into(),
            cargo_workspace: "0.2.0".into(),
            tauri_conf: "0.1.0".into(),
        };
        let err = verify_release_versions("v0.1.0", &mismatch).unwrap_err();
        assert!(err.contains("Cargo.toml"));

        assert!(verify_release_versions("0.1.0", &versions).is_err());
        assert!(verify_release_versions("v0.2.0", &versions).is_err());
    }

    #[test]
    fn classifies_offline_missing_release_and_placeholder_failures() {
        match classify_check_failure("error sending request for url: dns error") {
            UpdateCheckResult::Error { offline, message } => {
                assert!(offline);
                assert!(message.contains("network"));
            }
            other => panic!("expected offline error, got {other:?}"),
        }

        match classify_check_failure("404 Not Found fetching latest.json") {
            UpdateCheckResult::Unconfigured { reason } => {
                assert!(reason.contains("No GitHub Release"));
            }
            other => panic!("expected unconfigured, got {other:?}"),
        }

        match classify_check_failure("invalid public key: minisign pubkey is empty") {
            UpdateCheckResult::Unconfigured { reason } => {
                assert!(reason.contains("signing is not configured"));
            }
            other => panic!("expected unconfigured pubkey, got {other:?}"),
        }
    }

    #[test]
    fn startup_and_auto_install_follow_sqlite_preferences() {
        let mut prefs = UpdatePreferences::default();
        assert!(should_check_on_startup(&prefs));
        assert!(!should_auto_install(&prefs));

        prefs.check_on_startup = false;
        prefs.auto_download = true;
        assert!(!should_check_on_startup(&prefs));
        assert!(should_auto_install(&prefs));
    }

    #[test]
    fn preview_endpoint_uses_the_release_tag() {
        assert_eq!(
            preview_latest_json_url("v0.2.0-beta.1"),
            "https://github.com/tyler3497/windows-utils/releases/download/v0.2.0-beta.1/latest.json"
        );
        assert!(STABLE_ENDPOINT.ends_with("/releases/latest/download/latest.json"));
    }

    #[test]
    fn update_check_result_serializes_with_status_tag() {
        let available = UpdateCheckResult::UpdateAvailable {
            version: "0.2.0".into(),
            notes: Some("Fixes".into()),
            date: Some("2026-12-27T00:00:00Z".into()),
            current_version: "0.1.0".into(),
        };
        let json = serde_json::to_value(&available).unwrap();
        assert_eq!(json["status"], "updateAvailable");
        assert_eq!(json["version"], "0.2.0");
        assert_eq!(json["notes"], "Fixes");
        assert_eq!(json["date"], "2026-12-27T00:00:00Z");
    }
}
