//! Self-update from the GitHub releases of AceMedia/ace-rig, through tauri-plugin-updater.
//!
//! Nothing here runs by itself: a check happens when the About page asks for one, and an
//! install only after the user confirms it. A build with no public key in `tauri.conf.json`
//! (`plugins.updater.pubkey`) can still check, but never downloads or installs anything.

use serde::Serialize;
use std::time::Duration;
use tauri::AppHandle;
use tauri_plugin_updater::{Error, Update, UpdaterExt};

#[derive(Serialize)]
pub struct UpdateInfo {
    current: String,
    available: Option<String>,
    notes: Option<String>,
    can_install: bool,
}

/// True when the build carries a public key to verify downloads against.
fn has_pubkey(app: &AppHandle) -> bool {
    pubkey_set(app.config().plugins.0.get("updater"))
}

fn pubkey_set(updater: Option<&serde_json::Value>) -> bool {
    updater
        .and_then(|u| u.get("pubkey"))
        .and_then(|k| k.as_str())
        .is_some_and(|k| !k.trim().is_empty())
}

fn explain(e: Error) -> String {
    match e {
        // Every endpoint answered with something other than a release: nothing published yet,
        // or the latest release has no latest.json.
        Error::ReleaseNotFound => "No published update was found on GitHub.".into(),
        Error::Reqwest(_) | Error::Network(_) => "Could not reach GitHub to check for updates.".into(),
        other => format!("Update check failed: {other}"),
    }
}

async fn find(app: &AppHandle) -> Result<Option<Update>, String> {
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(20))
        // The installer ends Ace Rig without the usual exit, and it cannot replace a library that
        // Explorer still has loaded.
        .on_before_exit({
            let app = app.clone();
            move || {
                crate::dock::stop();
                crate::notify::stop();
                crate::bar::stop();
                crate::windows_tools::stop();
                crate::gpu::stop();
                crate::modes::stop(&app);
                app.cleanup_before_exit();
            }
        })
        .build().map_err(explain)?;
    updater.check().await.map_err(explain)
}

#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<UpdateInfo, String> {
    let found = find(&app).await?;
    Ok(UpdateInfo {
        current: app.package_info().version.to_string(),
        available: found.as_ref().map(|u| u.version.clone()),
        notes: found.and_then(|u| u.body),
        can_install: has_pubkey(&app),
    })
}

/// Downloads the installer, checks its signature and runs it. On Windows the app exits as the
/// installer starts, so this only returns on failure or when there was nothing to install.
#[tauri::command]
pub async fn update_install(app: AppHandle) -> Result<(), String> {
    if !has_pubkey(&app) {
        return Err("This build has no update key, so it cannot install updates by itself.".into());
    }
    let Some(update) = find(&app).await? else {
        return Err("There is no newer version to install.".into());
    };
    let result = update.download_and_install(|_, _| {}, || {}).await;
    if result.is_err() && crate::bar::stopped() {
        // The installer did not start, but Ace Rig has already taken itself apart for it.
        app.restart();
    }
    result.map_err(|e| format!("The update was not installed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::pubkey_set;
    use serde_json::json;

    /// The installer ends Ace Rig without the usual exit, so it needs the same list.
    #[test]
    fn an_update_puts_back_what_quitting_does() {
        let (lib, own) = (include_str!("lib.rs"), include_str!("update.rs"));
        let quit = lib.split_once("tauri::RunEvent::Exit = event").unwrap().1;
        let update = own.split_once(".on_before_exit(").unwrap().1;
        for part in ["notify", "bar", "gpu", "windows_tools", "modes"] {
            let stop = format!("{part}::stop(");
            assert!(quit[..400].contains(&stop) && update[..600].contains(&stop), "{part}");
        }
    }

    #[test]
    fn empty_or_missing_pubkey_cannot_install() {
        assert!(!pubkey_set(None));
        assert!(!pubkey_set(Some(&json!({}))));
        assert!(!pubkey_set(Some(&json!({ "pubkey": "" }))));
        assert!(!pubkey_set(Some(&json!({ "pubkey": "  " }))));
        assert!(pubkey_set(Some(&json!({ "pubkey": "dW50cnVzdGVk" }))));
    }
}
