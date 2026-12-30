//! The logs the Logs tab offers: DNN Manager's own, and a site's (DNN, IIS, Windows' event logs). Blocks - IIS is
//! asked where a site's logs are: call it off the UI thread.

use dnnm_application::iis::IisManager;
use dnnm_application::project::ProjectState;
use dnnm_application::web_server::WebServer;
use dnnm_logs::catalog;

pub use dnnm_logs::catalog::{SiteLogSource, logs_directory};
pub use dnnm_logs::search::{Match, SearchQuery};
pub use dnnm_logs::tail::{INITIAL_LINES, LogTail, MAX_LINES, TailUpdate};
pub use dnnm_logs::view;

pub fn of_app() -> Vec<SiteLogSource> {
    catalog::for_app(&catalog::logs_directory(), &catalog::hosts_file())
}

pub fn of_site(iis: &dyn IisManager, project: &ProjectState) -> Vec<SiteLogSource> {
    let iis_logs = iis.log_directory(&project.name);
    if WebServer::of_folder(&project.directory) == WebServer::Oxiis {
        return catalog::for_oxiis_site(&project.directory, iis_logs.as_deref());
    }
    catalog::for_site(project.site.id, &project.directory, &project.site.app_pool, iis_logs.as_deref())
}

/// The log file's size now - None for an event log, or while there is no file.
pub fn file_size(source: &SiteLogSource) -> Option<u64> {
    std::fs::metadata(source.file_path.as_ref()?).ok().map(|m| m.len())
}
