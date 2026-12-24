//! What the window shows of this PC, read from the system: IIS's sites with what their folders say, their worker
//! processes' figures, and whether each site's SQL Server answers. Every read blocks: call it off the UI thread.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use dnnm_application::iis::{IisManager, IisServerState, IisSiteRuntime};
use dnnm_application::project::ProjectState;
use dnnm_application::settings::Settings;
use dnnm_infrastructure::site_folder::{folder_projects, folder_size, read_folder};
use dnnm_infrastructure::web_config::read_database_connection;
use dnnm_sql::model::DatabaseServerOptions;
use dnnm_sql::tester::{SqlClientTester, ask, site_sql_connection};

pub use dnnm_infrastructure::host_resources::{HostResources, HostSampler};
pub use dnnm_infrastructure::process_stats::ProcessSampler;
pub use dnnm_sql::tester::SiteDatabaseCheck;
pub use dnnm_system::hosts::{HostsKeeper, Notice as HostsNotice};

/// Each site's last measured folder size, by site name.
pub type FolderSizes = HashMap<String, u64>;

/// What one read of IIS and the folders found.
pub struct Snapshot {
    pub projects: Result<Vec<ProjectState>, String>,
    pub iis_state: IisServerState,
    /// Every IIS site, DNN or not - New project checks an address against them.
    pub all_sites: Option<Vec<(String, IisSiteRuntime)>>,
}

/// One read: every IIS site with a DNN install (sites without `bin\DotNetNuke.dll` aren't listed), what its folder
/// says, its worker processes' figures and its last measured size.
pub fn read_snapshot(
    iis: &dyn IisManager,
    projects_folder: &Path,
    sampler: &Mutex<ProcessSampler>,
    sizes: &Mutex<FolderSizes>,
) -> Snapshot {
    let iis_state = iis.server_state();
    let read = iis.site_runtimes().map_err(|e| e.0);
    let sizes = sizes.lock().map(|m| m.clone()).unwrap_or_default();
    // No IIS off Windows: the DNN folders in the projects folder are the projects.
    if !cfg!(windows) && read.is_err() {
        let mut projects = folder_projects(projects_folder);
        for p in &mut projects {
            p.size_bytes = sizes.get(&p.name).copied();
        }
        return Snapshot { projects: Ok(projects), iis_state, all_sites: None };
    }
    let all_sites = read.as_ref().ok().map(|sites| sites.iter().map(|(n, s)| (n.clone(), s.clone())).collect());
    let projects = read.map(|sites| {
        let mut sampler = sampler.lock().ok();
        let mut all_pids = HashSet::new();
        let mut projects: Vec<ProjectState> = sites
            .into_iter()
            .map(|(name, site)| {
                let mut p = ProjectState::from_site(name, site);
                read_folder(&mut p, projects_folder);
                p
            })
            .filter(|p| p.dnn_version.is_some())
            .collect();
        for p in &mut projects {
            all_pids.extend(p.site.worker_process_ids.iter().copied());
            if let Some(sampler) = sampler.as_mut() {
                p.stats = sampler.sample(&p.site.worker_process_ids);
            }
            p.size_bytes = sizes.get(&p.name).copied();
        }
        if let Some(sampler) = sampler.as_mut() {
            sampler.keep_only(&all_pids);
        }
        projects
    });
    Snapshot { projects, iis_state, all_sites }
}

/// The folders' sizes, by site name - walks every file, so only while they are shown.
pub fn measure_folders(folders: Vec<(String, PathBuf)>) -> FolderSizes {
    folders.into_iter().filter_map(|(name, dir)| folder_size(&dir).map(|size| (name, size))).collect()
}

/// The database server the settings name.
pub fn database_server(settings: &Settings) -> DatabaseServerOptions {
    DatabaseServerOptions {
        kind: settings.get("sqlServer.type").unwrap_or("container").to_string(),
        server: settings.get("sqlServer.server").unwrap_or_default().to_string(),
    }
}

/// Asks each site's SQL Server - with the site's own web.config connection - whether it answers and the database is
/// there. With Windows sign-in only a server on this PC or the one in the settings (`ServerStateMonitor`).
pub fn check_databases(settings: &Settings, folders: Vec<(String, PathBuf)>) -> HashMap<String, SiteDatabaseCheck> {
    let options = database_server(settings);
    let sites = folders
        .into_iter()
        .filter_map(|(name, dir)| {
            let config = read_database_connection(&dir.join("web.config")).ok()?;
            site_sql_connection(&config, &options).map(|c| (name, c))
        })
        .collect();
    ask(&SqlClientTester, &sites, None).into_iter().collect()
}

/// Keeps Windows' hosts file in step with the sites' names - None off Windows, where IIS has no sites.
pub fn hosts_keeper() -> Option<HostsKeeper> {
    cfg!(windows).then(|| HostsKeeper::new(dnnm_system::hosts::default_path()))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use dnnm_infrastructure::iis_fixture::FixtureIis;

    #[test]
    fn lists_only_dnn_sites_but_keeps_every_site_for_the_address_check() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let file = dir.path().join("sites.xml");
        let xml = format!(
            r#"<appcmd><SITE SITE.NAME="plain" SITE.ID="1" state="Started"><site name="plain" id="1">
               <bindings><binding protocol="http" bindingInformation="*:80:plain.me" /></bindings>
               <application path="/" applicationPool="plain"><virtualDirectory path="/" physicalPath="{}" /></application>
               </site></SITE></appcmd>"#,
            plain.display()
        );
        std::fs::write(&file, xml).unwrap();
        let iis = FixtureIis::load(&file).unwrap();
        let read = read_snapshot(&iis, dir.path(), &Mutex::default(), &Mutex::default());
        assert!(read.projects.unwrap().is_empty(), "no DotNetNuke.dll: not a project");
        assert_eq!(read.all_sites.unwrap()[0].0, "plain");
        assert_eq!(read.iis_state, IisServerState::Running);
    }

    #[test]
    fn a_site_without_a_web_config_is_not_asked() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check_databases(&Settings::default(), vec![("a".into(), dir.path().into())]).is_empty());
        assert_eq!(database_server(&Settings::default()).kind, "container");
    }
}
