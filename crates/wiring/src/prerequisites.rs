//! What DNN Manager needs on this PC, for Settings: IIS's features, Docker, the database server's test and the
//! encrypted settings.

use dnnm_sql::DatabaseCheckOptions;

pub use dnnm_dnn::install::{LANGUAGES, TEMPLATES, generate_password, password_problem};
pub use dnnm_sql::docker::{render as render_compose, status as docker_status};
pub use dnnm_sql::{
    CheckOutcome, DatabaseCheckReport, DatabaseConnection, DatabaseKind, DockerOptions, DockerStatus, SqlAuthentication,
};
pub use dnnm_system::files::folder_guard::projects_folder_problem;
pub use dnnm_system::prereq::{
    IisFeature, default_features, ensure_iis_features, get_iis_feature_states, install_docker_desktop,
    is_iis_feature_name, start_docker_desktop,
};
pub use dnnm_system::secrets::{CredentialStore, SA_PASSWORD_KEY, is_protected, protect, store_name, unprotect};

/// Database server → Test: the checks Test connection runs, on the server alone.
pub fn test_server(connection: &DatabaseConnection) -> Result<DatabaseCheckReport, String> {
    let options = DatabaseCheckOptions { server_only: true, ..DatabaseCheckOptions::new(true) };
    dnnm_sql::provisioner::DatabaseProvisioner.check(connection, &options, None)
}
