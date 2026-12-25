//! Which SQL Servers DNN Manager may sign in to with the user's Windows account without asking.

pub use dnnm_infrastructure::sql_address::{DEFAULT_PORT, SqlServerAddress};

use crate::model::DatabaseServerOptions;

/// Whether DNN Manager may sign in to `server` with the user's Windows account without asking: a server on this
/// PC, or the SQL Server chosen in Settings → Database server - not just any a site's web.config names.
pub fn may_sign_in_as_user(server: &str, chosen: &DatabaseServerOptions) -> bool {
    if SqlServerAddress::is_on_this_machine(server) {
        return true;
    }
    !chosen.is_container()
        && !chosen.is_local_db_file()
        && !chosen.server.is_empty()
        && SqlServerAddress::parse(server).same_server_as(&SqlServerAddress::parse(&chosen.server))
}

/// The question asked before signing in to `server` as the user, when [`may_sign_in_as_user`] isn't so.
pub fn sign_in_question(server: &str, why: &str) -> String {
    format!(
        "{why} signs in to {server} with your Windows account. That server is named by the site's web.config - not on \
         this PC, and not the one in Settings → Database server - and gets your Windows sign-in.\n\nSign in to it as you?"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signing_in_as_the_user_only_here_or_to_the_chosen_server() {
        let chosen = DatabaseServerOptions { kind: "sqlServer".into(), server: "db.example.com".into() };
        assert!(may_sign_in_as_user(r".\SQLEXPRESS", &chosen));
        assert!(may_sign_in_as_user("db.example.com", &chosen));
        assert!(!may_sign_in_as_user("evil.example", &chosen));
        assert!(!may_sign_in_as_user(r"\\evil.example\pipe\sql\query", &chosen));
        let container = DatabaseServerOptions { kind: "container".into(), server: "db.example.com".into() };
        assert!(!may_sign_in_as_user("db.example.com", &container));
        assert!(sign_in_question("evil.example", "Opening it").contains("evil.example"));
    }
}
