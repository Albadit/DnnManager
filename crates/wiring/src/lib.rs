//! The one door between the window and the system. A use case lives in `dnnm-application` and sees the system through
//! the traits it defines; this crate implements those traits with the IIS, SQL, DNN and Windows crates, and gives the
//! window one function per use case to run as an operation:
//! `fn(&Services, request, &mut Operation) -> Result<(), String>`. What the window only reads or opens - the monitor,
//! Details, logs, the desktop - is here too, so no view depends on an adapter crate (`tests/architecture.rs` checks
//! that). The layers: `.docs/architecture.md`.

pub mod app_data;
pub mod backups;
pub mod change_database_connection;
pub mod change_host_password;
pub mod clear_site_cache;
pub mod clone_project;
pub mod database_inspector;
pub mod desktop;
pub mod details;
pub mod edit_app_pool;
pub mod edit_bindings;
pub mod export_for_deployment;
pub mod export_project;
pub mod host_project;
pub mod hosting;
pub mod machine;
pub mod monitor;
pub mod open_with;
pub mod oxiis;
pub mod prerequisites;
pub mod remove_project;
pub mod rename_project;
pub mod restore_backup;
pub mod setup_project;
pub mod site_logs;
pub mod source_control;
pub mod sql_container;
pub mod start;
pub mod updates;
pub mod upgrade_dnn;

/// DNN's versions and the upgrade path the user can edit - rules without I/O.
pub mod upgrade_path {
    pub use dnnm_dnn::upgrades::{
        DnnPathVersion, DnnRequirementKind, DnnUpgradeStep, MAX_UPGRADE_STOP_NOTE, NET_FRAMEWORK_CHOICES, SOURCE,
        SQL_SERVER_CHOICES, STEPS, UpgradeStop, VERSIONS, edits_for, is_manual, listed, net_framework_name, path_with,
        sql_server_name, upgrade_stop_version, upgrade_stops_problem,
    };
    pub use dnnm_dnn::version::Version;
}

/// Keep warm: the service that requests the sites, and how a site's state is shown.
pub mod keep_warm {
    pub use dnnm_keepwarm::{
        KeepWarmConfig, KeepWarmEvent, KeepWarmService, KeepWarmSettings, KeepWarmSite, KeepWarmStatus, view,
    };
}

use std::sync::Arc;

use dnnm_application::iis::IisManager;
use dnnm_application::settings::Settings;
use dnnm_application::use_cases::app_data::{SecretStore, SignInTask};
pub use dnnm_infrastructure::app_db::AppDatabase;

/// What every use case may use: IIS, DNN Manager's database, the settings as they are when it starts and what is the
/// user's own on this computer.
#[derive(Clone)]
pub struct Services {
    pub iis: Arc<dyn IisManager>,
    pub db: AppDatabase,
    pub settings: Settings,
    /// The user's password store and sign-in task - in memory with the stand-in IIS.
    pub secrets: Arc<dyn SecretStore>,
    pub sign_in: Arc<dyn SignInTask>,
}
