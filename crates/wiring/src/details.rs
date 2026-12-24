//! A project's Details read from the system: IIS, its folder and web.config first, then its database. Blocks: call it
//! off the UI thread.

use std::path::Path;

use dnnm_application::iis::IisManager;
use dnnm_application::project::ProjectState;

pub use dnnm_diagnostics::database::DatabaseInspection;
pub use dnnm_diagnostics::model::reading;
pub use dnnm_diagnostics::tabs::{issues, tab};
pub use dnnm_diagnostics::{DetectedIssue, Health, ProjectSnapshot, Section, TabKind};

/// What IIS, web.config, the folders and `bin` say about the project.
pub fn read_local(project: &ProjectState, iis: &dyn IisManager) -> ProjectSnapshot {
    let backups = crate::backups::backups_folder(&project.name);
    dnnm_diagnostics::snapshot::read_local(project, iis, Some(&backups), None)
}

/// What its database says, asked with the site's own connection - None when web.config has none that can be read.
pub fn read_database(site_folder: &Path) -> Option<DatabaseInspection> {
    dnnm_infrastructure::web_config::read_database_connection(&site_folder.join("web.config"))
        .ok()
        .map(|c| crate::database_inspector::inspect_database(&c))
}
