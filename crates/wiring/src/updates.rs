//! Updating DNN Manager: GitHub asked for a newer release, its package downloaded and checked, and - on Windows, for
//! the DNN Manager the .msi installed - the helper that installs it once DNN Manager has closed.

use std::path::PathBuf;

use dnnm_application::operation::Operation;
use dnnm_system::updates;

pub use dnnm_system::update_helper::UpdateResult;
pub use dnnm_system::updates::{AppRelease, AppReleaseAsset, REPOSITORY, Version, is_newer};

/// Where an update is downloaded to and where its helper, plan, log and result are kept.
pub fn update_folder() -> Result<PathBuf, String> {
    Ok(dnnm_sql::dirs::temp()?.join("update"))
}

#[cfg(windows)]
fn result_file(folder: &std::path::Path) -> PathBuf {
    folder.join("result.json")
}

/// Whether Update installs the .msi itself: on Windows, for the DNN Manager the .msi installed, in a release build.
pub fn installs_itself() -> bool {
    cfg!(windows) && !cfg!(debug_assertions) && std::env::current_exe().is_ok_and(|exe| updates::installed_by_msi(&exe))
}

/// `version` (this build's) as the tags are compared: a pre-release's suffix (2.6.0-rc1) doesn't count.
pub fn parse_version(version: &str) -> Version {
    updates::try_parse_version(version).unwrap_or(Version { major: 0, minor: 0, build: None, revision: None })
}

/// The newest release on GitHub. Blocks.
pub fn latest() -> Result<AppRelease, String> {
    updates::get_latest(updates::LATEST_RELEASE_URL)
}

/// Downloads the release's package and checks its size and SHA-256, with a line every 10 %.
pub fn download(release: &AppRelease, asset: &AppReleaseAsset, op: &mut Operation) -> Result<PathBuf, String> {
    let folder = update_folder()?;
    op.report.step(&format!("Download {}", asset.name));
    let cancel = op.cancel.clone();
    let mut last = -1i64;
    let mut progress = |share: f64| {
        let tenth = (share * 10.0).floor() as i64;
        if tenth > last {
            last = tenth;
            op.report.info(&format!("{} %", tenth * 10));
        }
    };
    let path = updates::download(release, asset, &folder, &mut progress, &cancel)?;
    op.report.success(&format!("Downloaded and checked: {} (size and SHA-256 as GitHub lists them)", asset.name));
    Ok(path)
}

/// Starts the helper that installs `package` once this DNN Manager (`from_version`) has closed.
#[cfg(windows)]
pub fn start_helper(release: &AppRelease, package: PathBuf, from_version: &str) -> Result<(), String> {
    use dnnm_system::update_helper::{UpdatePlan, failed_log_path, start_helper};
    let folder = update_folder()?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let asset = release.package_here().ok_or("the release has no package for this system")?;
    let result = result_file(&folder);
    let _ = std::fs::remove_file(&result);
    let to_version = release.version.to_string();
    let plan = UpdatePlan {
        kind: updates::UpdateKind::Msi,
        package_sha256: asset.sha256.clone().unwrap_or_default(),
        package_size: asset.size,
        package,
        app_exe: exe.clone(),
        all_users: true,
        wait_for_process_id: std::process::id(),
        from_version: from_version.to_string(),
        log_file: folder.join("update.log"),
        result_file: result,
        failed_log_file: Some(failed_log_path(&dnnm_logs::catalog::logs_directory(), &to_version)),
        to_version,
    };
    start_helper(&plan, &exe, &folder.join("helper")).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
pub fn start_helper(_: &AppRelease, _: PathBuf, _: &str) -> Result<(), String> {
    Err("DNN Manager installs updates itself only on Windows".into())
}

/// How the update before this start went, when the helper started this DNN Manager - said once.
#[cfg(windows)]
pub fn take_result() -> Option<UpdateResult> {
    let file = result_file(&update_folder().ok()?);
    let result = UpdateResult::try_read(Some(&file))?;
    let _ = std::fs::remove_file(&file);
    Some(result)
}

/// Off Windows there is no helper.
#[cfg(not(windows))]
pub fn take_result() -> Option<UpdateResult> {
    None
}
