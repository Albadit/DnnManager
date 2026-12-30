//! Every operation on a project against real IIS and a real SQL Server: DNN installed, edited, backed up, restored,
//! cloned, imported, exported, renamed, upgraded and removed. Needs administrator rights and the internet, takes about
//! twenty minutes, and runs only when `DNNM_REAL_IIS` names a throwaway SQL Server container as
//! `container:port:sa-password`. How to run it: `.docs/testing.md`.
//!
//! It touches only its own: sites named `zz-dnnm-…`, a projects folder of its own, that container's databases, and
//! the data folder `DNNMANAGER_GPUI_DATA` names. Set up docker-compose isn't here - its Compose project is the user's.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use dnnm_application::iis::IisManager;
use dnnm_application::operation::{CancelToken, Operation, Outcome, Prompt, Reporter, run};
use dnnm_application::project::ProjectState;
use dnnm_application::records::InstallMode;
use dnnm_application::settings::Settings;
use dnnm_application::use_cases::change_database_connection::ChangeConnectionRequest;
use dnnm_application::use_cases::change_host_password::HostPasswordRequest;
use dnnm_application::use_cases::clear_site_cache::ClearSiteCacheRequest;
use dnnm_application::use_cases::database_connection;
use dnnm_application::use_cases::edit_app_pool::EditAppPoolRequest;
use dnnm_application::use_cases::edit_bindings::{EditBindingsRequest, HttpBindingEdit};
use dnnm_application::use_cases::export_for_deployment::ExportForDeploymentRequest;
use dnnm_application::use_cases::host_project::ImportRequest;
use dnnm_application::use_cases::remove_project::{RemoveProjectRequest, SiteToRemove};
use dnnm_application::use_cases::rename_project::RenameProjectRequest;
use dnnm_application::use_cases::setup_project::{DatabaseConnection, DatabaseKind, DnnAccount, SetupProjectRequest};
use dnnm_application::use_cases::upgrade_dnn::UpgradeDnnRequest;
use dnnm_application::web_server::WebServer;
use dnnm_infrastructure::dnn_install::dnn_version;
use dnnm_wiring::app_data::StandInSystem;
use dnnm_wiring::backups::{BackupKind, backups_root, list_backups, now};
use dnnm_wiring::restore_backup::RestoreChoice;
use dnnm_wiring::{AppDatabase, Services};

const ONE: &str = "zz-dnnm-one";
const TWO: &str = "zz-dnnm-two";
const THREE: &str = "zz-dnnm-three";
const FOUR: &str = "zz-dnnm-four";
const BROKEN: &str = "zz-dnnm-broken";
const FIRST_VERSION: &str = "v9.13.9";
const LAST_VERSION: &str = "v10.4.1";
const HOST_PASSWORD: &str = "Zz-Dnnm-1st!pass";

/// Prints what an operation says, keeps its problems, and cancels it at the stage named.
#[derive(Default)]
struct Output {
    problems: Vec<String>,
    cancel_at: Option<(&'static str, CancelToken)>,
}

impl Reporter for Output {
    fn step(&mut self, title: &str) {
        println!("  == {title}");
        // Cancelled on purpose: what counts from here is whether everything is put back.
        if self.cancel_at.is_some() && title == "Undo" {
            self.problems.clear();
        }
        if let Some((stage, token)) = &self.cancel_at
            && title.contains(stage)
        {
            println!("  (cancelled here)");
            token.cancel();
        }
    }
    fn info(&mut self, text: &str) {
        println!("     {text}");
    }
    fn success(&mut self, text: &str) {
        println!("  ok {text}");
    }
    fn warn(&mut self, text: &str) {
        println!("  !! {text}");
        self.problems.push(text.into());
    }
    fn fail(&mut self, text: &str) {
        println!("  XX {text}");
        self.problems.push(text.into());
    }
}

/// Says yes, but only about the test's own - and never to closing somebody's programs.
struct OwnOnly;

impl Prompt for OwnOnly {
    fn confirm(&self, question: &str, yes: &str, _: &str, _: bool) -> bool {
        let answer = question.contains("zz-dnnm") && !question.contains("programs are using");
        println!("  ?? {} [{yes}] -> {answer}", question.replace(['\r', '\n'], " "));
        answer
    }
    fn choose(&self, question: &str, answers: &[&str]) -> Option<usize> {
        println!("  ?? {question} {answers:?} -> none");
        None
    }
}

struct Pc {
    services: Services,
    projects: PathBuf,
    container: String,
    port: u16,
    password: String,
    failures: Vec<String>,
}

impl Pc {
    fn folder(&self, site: &str) -> PathBuf {
        self.projects.join(site)
    }

    fn check(&mut self, what: &str, ok: bool) {
        println!("{} {what}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            self.failures.push(what.into());
        }
    }

    fn run_with(
        &self,
        title: &str,
        output: &mut Output,
        cancel: CancelToken,
        work: impl FnOnce(&Services, &mut Operation) -> Result<(), String>,
    ) -> Outcome {
        println!("\n#### {title}");
        let started = std::time::Instant::now();
        let outcome = run(output, &OwnOnly, cancel, &CancelToken::new(), |op| work(&self.services, op));
        println!("  -> {outcome:?} after {:.0} s", started.elapsed().as_secs_f32());
        outcome
    }

    /// Runs an operation that has to finish.
    fn finish(&mut self, title: &str, work: impl FnOnce(&Services, &mut Operation) -> Result<(), String>) {
        let mut output = Output::default();
        let outcome = self.run_with(title, &mut output, CancelToken::new(), work);
        self.check(&format!("{title}: finishes"), outcome == Outcome::Finished);
    }

    /// Runs an operation that has to be refused or fail, and says why it did.
    fn refuse(
        &mut self,
        title: &str,
        because: &str,
        work: impl FnOnce(&Services, &mut Operation) -> Result<(), String>,
    ) {
        let mut output = Output::default();
        let outcome = self.run_with(title, &mut output, CancelToken::new(), work);
        let said = matches!(&outcome, Outcome::Failed(e) if e.contains(because));
        self.check(&format!("{title}: is refused ({because})"), said);
    }

    fn sql(&self, database: &str, query: &str) -> String {
        let out = Command::new("docker")
            .args([
                "exec",
                "-e",
                "SQLCMDPASSWORD",
                &self.container,
                "/opt/mssql-tools18/bin/sqlcmd",
                "-C",
                "-b",
                "-h",
                "-1",
            ])
            .args(["-W", "-S", "localhost", "-U", "sa", "-d", database, "-Q", &format!("SET NOCOUNT ON; {query}")])
            .env("SQLCMDPASSWORD", &self.password)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn database_exists(&self, name: &str) -> bool {
        self.sql("master", &format!("SELECT COUNT(*) FROM sys.databases WHERE name = '{name}'")) == "1"
    }

    fn aliases(&self, database: &str) -> String {
        self.sql(database, "SELECT HTTPAlias FROM PortalAlias ORDER BY 1")
    }

    fn in_iis(&self, site: &str) -> bool {
        self.services.iis.site_runtimes().unwrap().contains_key(site)
    }

    /// The site's page: the status DNN answers with, tried again while it starts.
    fn answers(&mut self, host: &str) {
        let mut last = String::new();
        for _ in 0..4 {
            match dnnm_dnn::connectivity::check(&format!("http://{host}/"), 180, &CancelToken::new()) {
                Ok(200) => return self.check(&format!("http://{host}/ answers 200"), true),
                other => last = format!("{other:?}"),
            }
            std::thread::sleep(Duration::from_secs(5));
        }
        self.check(&format!("http://{host}/ answers 200, not {last}"), false);
    }

    fn setup(&self, name: &str, version: &str, database: Option<DatabaseConnection>) -> SetupProjectRequest {
        SetupProjectRequest {
            project_name: name.into(),
            release_api_url: dnnm_wiring::upgrade_dnn::release_apis(&self.services.settings)[0].clone(),
            version: Some(version.into()),
            host_name: None,
            port: None,
            web_server: WebServer::Iis,
            install_mode: InstallMode::Automatic,
            account: Some(DnnAccount {
                user_name: "host".into(),
                password: HOST_PASSWORD.into(),
                email: "host@example.com".into(),
                website_name: "Throwaway".into(),
                language: "en-US".into(),
                template: "Default Website".into(),
            }),
            database,
        }
    }

    /// Nothing of the project is left.
    fn gone(&mut self, site: &str) {
        self.check(&format!("{site}: no site in IIS"), !self.in_iis(site));
        self.check(&format!("{site}: no folder"), !self.folder(site).exists());
        self.check(&format!("{site}: no database"), !self.database_exists(site));
        let logins =
            self.sql("master", &format!("SELECT COUNT(*) FROM sys.server_principals WHERE name LIKE '%{site}%'"));
        self.check(&format!("{site}: no SQL login ({logins})"), logins == "0");
    }

    fn remove(&mut self, sites: &[&str]) {
        let sites: Vec<_> = sites
            .iter()
            .map(|s| SiteToRemove { name: s.to_string(), directory: self.folder(s), in_projects_folder: true })
            .collect();
        self.finish(&format!("Remove {}", sites.len()), |s, op| {
            dnnm_wiring::remove_project::remove_project(s, RemoveProjectRequest { sites }, op)
        });
    }
}

/// The sites that aren't the test's: name, state, pool, folder and bindings.
fn others(iis: &dyn IisManager) -> Vec<String> {
    iis.site_runtimes()
        .unwrap()
        .into_iter()
        .filter(|(name, _)| !name.starts_with("zz-dnnm"))
        .map(|(name, s)| format!("{name} {} {} {:?} {:?}", s.state, s.app_pool, s.physical_path, s.bindings))
        .collect()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[test]
fn every_operation_on_real_iis_and_sql_server() {
    let Ok(spec) = std::env::var("DNNM_REAL_IIS") else {
        eprintln!("DNNM_REAL_IIS isn't set - skipped");
        return;
    };
    let mut parts = spec.splitn(3, ':');
    let (container, port, password) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
    assert!(container.starts_with("zz-dnnm"), "a throwaway container only, named zz-dnnm-…");
    let data = PathBuf::from(std::env::var("DNNMANAGER_GPUI_DATA").expect("DNNMANAGER_GPUI_DATA: a folder of its own"));
    assert!(
        backups_root().starts_with(&data),
        "set DNNMANAGER_GPUI_FIXTURE too, or the backups go to the user's folder"
    );

    let projects = data.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    let mut settings = Settings::default();
    for (key, value) in [
        ("projects.baseDirectory", projects.to_str().unwrap()),
        ("sqlServer.port", port),
        ("sqlServer.saPassword", password),
        ("docker.containerName", container),
    ] {
        settings.set(key, value);
    }
    let own = Arc::new(StandInSystem::default());
    let mut pc = Pc {
        services: Services {
            iis: dnnm_wiring::start::open_iis(None).unwrap(),
            db: AppDatabase::new(data.join("dnnmanager.db")),
            settings,
            secrets: own.clone(),
            sign_in: own,
        },
        projects,
        container: container.into(),
        port: port.parse().unwrap(),
        password: password.into(),
        failures: Vec::new(),
    };
    log::set_logger(&Warnings).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
    let before = others(&*pc.services.iis);
    println!("{} sites that aren't the test's", before.len());

    create(&mut pc);
    if pc.failures.is_empty() {
        edits(&mut pc);
        backup_and_restore(&mut pc);
        copies(&mut pc);
        undo(&mut pc);
        upgrade(&mut pc);
    }
    let left: Vec<_> = [ONE, TWO, THREE, FOUR, BROKEN].into_iter().filter(|s| pc.in_iis(s)).collect();
    if let Some((last, rest)) = left.split_last() {
        pc.remove(rest);
        pc.remove(&[last]);
    }
    for site in [ONE, TWO, THREE, FOUR, BROKEN] {
        pc.gone(site);
    }
    let same = others(&*pc.services.iis) == before;
    pc.check("the other sites are as they were", same);
    println!("\n{} failure(s)", pc.failures.len());
    assert!(pc.failures.is_empty(), "{:#?}", pc.failures);
}

/// What DNN wrote about its installation and upgrade scripts, and its log.
fn print_dnn_logs(folder: &Path) {
    for logs in [r"Providers\DataProviders\SqlDataProvider", r"Portals\_default\Logs"] {
        for file in std::fs::read_dir(folder.join(logs)).into_iter().flatten().flatten() {
            let text = read(&file.path());
            if file.file_name().to_string_lossy().ends_with(".log.resources") && !text.trim().is_empty() {
                println!("---- {}\n{}", file.path().display(), text.chars().take(20_000).collect::<String>());
            }
        }
    }
}

/// `log::warn!` and worse, in the output: what the operations don't say.
struct Warnings;

impl log::Log for Warnings {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            println!("  [log] {}", record.args());
        }
    }
    fn flush(&self) {}
}

fn create(pc: &mut Pc) {
    let request = pc.setup(ONE, FIRST_VERSION, None);
    pc.finish("Create", |s, op| dnnm_wiring::setup_project::setup_project(s, request, op));
    if !pc.failures.is_empty() {
        // Nothing after it means anything without a working DNN: its own logs say why, before Remove takes them.
        print_dnn_logs(&pc.folder(ONE));
        return;
    }
    pc.check("the site is in IIS", pc.in_iis(ONE));
    pc.check("its database is there", pc.database_exists(ONE));
    let version = dnn_version(&pc.folder(ONE)).unwrap_or_default();
    pc.check(&format!("DNN 9.13.9 is in its folder ({version})"), version.starts_with("9.13.9"));
    let sa = read(&pc.folder(ONE).join("web.config")).to_lowercase().contains("user id=sa;");
    pc.check("web.config doesn't sign in as sa", !sa);
    pc.answers("zz-dnnm-one.dnndev.me");

    let config = read(&pc.folder(ONE).join("web.config"));
    let request = pc.setup(ONE, FIRST_VERSION, None);
    pc.refuse("Create over it", "exist", |s, op| dnnm_wiring::setup_project::setup_project(s, request, op));
    let kept = read(&pc.folder(ONE).join("web.config")) == config && pc.database_exists(ONE);
    pc.check("the refused create leaves the project alone", kept);

    let database = DatabaseConnection::sql_login(
        DatabaseKind::SqlServer,
        &format!("localhost,{}", pc.port),
        BROKEN,
        "nobody",
        "wrong",
    );
    let request = pc.setup(BROKEN, FIRST_VERSION, Some(database));
    pc.refuse("Create with a wrong SQL login", "", |s, op| dnnm_wiring::setup_project::setup_project(s, request, op));
    pc.gone(BROKEN);
}

fn edits(pc: &mut Pc) {
    let (iis, folder) = (pc.services.iis.clone(), pc.folder(ONE));
    let state = || iis.site_runtimes().unwrap()[ONE].state.clone();
    pc.check("Stop", iis.stop_site(ONE).is_ok() && state() == "Stopped");
    pc.check("Start", iis.start_site(ONE).is_ok() && state() == "Started");
    pc.check("Restart", iis.restart_site(ONE).is_ok() && state() == "Started");
    pc.answers("zz-dnnm-one.dnndev.me");

    let project = ProjectState::from_site(ONE.into(), iis.site_runtimes().unwrap()[ONE].clone());
    let facts = dnnm_wiring::details::read_local(&project, &*iis);
    pc.check("Details: IIS and the database's connection", facts.iis.is_some() && facts.connection.is_some());
    let database = dnnm_wiring::details::read_database(&folder);
    println!("{database:?}");
    let read_all = database.is_some_and(|d| d.problem.is_none() && d.dnn.is_some() && d.notes.is_empty());
    pc.check("Details: the database is read as the site's own login", read_all);

    let (_, mut pool) = dnnm_wiring::edit_app_pool::current_pool(&pc.services, ONE).unwrap();
    pool.idle_timeout = Duration::from_secs(45 * 60);
    pool.start_mode = "AlwaysRunning".into();
    pool.identity = "NetworkService".into();
    let request = EditAppPoolRequest { site_name: ONE.into(), directory: folder.clone(), settings: pool.clone() };
    pc.finish("Edit app pool", |s, op| dnnm_wiring::edit_app_pool::edit_app_pool(s, request, op));
    let saved = dnnm_wiring::edit_app_pool::current_pool(&pc.services, ONE).unwrap().1;
    pc.check(&format!("the pool has what was chosen ({saved:?})"), saved == pool);
    pc.answers("zz-dnnm-one.dnndev.me");

    let edit = |old: Option<&str>, host: &str| HttpBindingEdit {
        old_host: old.map(Into::into),
        old_port: old.map(|_| 80),
        host: host.into(),
        port: 80,
    };
    let bindings =
        vec![edit(Some("zz-dnnm-one.dnndev.me"), "zz-dnnm-one.dnndev.me"), edit(None, "zz-dnnm-extra.dnndev.me")];
    let request = EditBindingsRequest { site_name: ONE.into(), directory: folder.clone(), bindings };
    pc.finish("Edit host names", |s, op| dnnm_wiring::edit_bindings::edit_bindings(s, request, op));
    let aliases = pc.aliases(ONE);
    pc.check(&format!("DNN knows the new host name ({aliases:?})"), aliases.contains("zz-dnnm-extra.dnndev.me"));
    pc.answers("zz-dnnm-extra.dnndev.me");

    let stored = |pc: &Pc| {
        pc.sql(ONE, "SELECT m.Password + ' ' + m.PasswordSalt FROM aspnet_Membership m JOIN aspnet_Users u ON u.UserId = m.UserId WHERE u.UserName = 'host'")
    };
    // DNN itself stored this one: the algorithm has to be DNN's, or the new password wouldn't sign in.
    let is_hash_of = |stored: &str, password: &str| {
        stored.split_once(' ').is_some_and(|(hash, salt)| {
            dnnm_sql::membership::hash(password, salt, "SHA1").is_ok_and(|expected| expected == hash)
        })
    };
    let old = stored(pc);
    pc.check("DNN 9.13.9 stores its passwords as SHA1", is_hash_of(&old, HOST_PASSWORD));
    let accounts = dnnm_wiring::change_host_password::host_accounts(&folder, &pc.services.settings);
    pc.check(&format!("the host account is listed ({accounts:?})"), accounts.is_ok_and(|a| a == ["host"]));
    let request = HostPasswordRequest {
        site_name: ONE.into(),
        directory: folder.clone(),
        user_name: "host".into(),
        new_password: "Zz-Dnnm-2nd!pass".into(),
    };
    pc.finish("Change host password", |s, op| dnnm_wiring::change_host_password::change_host_password(s, request, op));
    let new = stored(pc);
    pc.check("the new password is stored as DNN stores it", old != new && is_hash_of(&new, "Zz-Dnnm-2nd!pass"));

    let request = ClearSiteCacheRequest { site: ONE.into(), directory: folder.clone() };
    pc.finish("Clear cache", |s, op| dnnm_wiring::clear_site_cache::clear_site_cache(s, request, op));
    pc.answers("zz-dnnm-one.dnndev.me");

    let config = folder.join("web.config");
    let kept = read(&config);
    let connection = |password: &str| {
        let server = format!("localhost,{}", pc.port);
        database_connection::DatabaseConnection::new(
            database_connection::DatabaseKind::SqlServer,
            &server,
            ONE,
            database_connection::SqlAuthentication::Sql,
        )
        .with_login("sa", password)
    };
    let (wrong, right) = (connection("wrong"), connection(&pc.password));
    let request = |connection| ChangeConnectionRequest { site_name: ONE.into(), directory: folder.clone(), connection };
    let (wrong, right) = (request(wrong), request(right));
    // Saved all the same, by design: the server may only be down. But it says so.
    let mut output = Output::default();
    let outcome = pc.run_with("Change connection to a wrong password", &mut output, CancelToken::new(), |s, op| {
        dnnm_wiring::change_database_connection::change_database_connection(s, wrong, op)
    });
    let warned = output.problems.iter().any(|p| p.starts_with("Saved anyway"));
    pc.check("a wrong password is warned about", outcome == Outcome::Finished && warned);
    pc.finish("Change connection", |s, op| {
        dnnm_wiring::change_database_connection::change_database_connection(s, right, op)
    });
    pc.check("web.config has the new connection", read(&config) != kept);
    pc.answers("zz-dnnm-one.dnndev.me");
    // Back to the site's own login, for what follows.
    std::fs::write(&config, kept).unwrap();
}

fn backup_and_restore(pc: &mut Pc) {
    let folder = pc.folder(ONE);
    let marker = folder.join("Portals").join("zz-marker.txt");
    std::fs::write(&marker, "before").unwrap();
    pc.sql(ONE, "UPDATE Portals SET AdministratorRoleId = AdministratorRoleId; CREATE TABLE zz_marker (v int); INSERT zz_marker VALUES (1)");
    let (request, backup_folder) = dnnm_wiring::export_project::backup_request(ONE, &folder, BackupKind::Both, now());
    pc.finish("Back up", |s, op| dnnm_wiring::export_project::export_project(s, request, op));
    println!("{}", backup_folder.display());

    std::fs::write(&marker, "after").unwrap();
    std::fs::write(folder.join("Portals").join("zz-new.txt"), "new").unwrap();
    pc.sql(ONE, "UPDATE zz_marker SET v = 2");
    let backups = list_backups(ONE);
    pc.check(&format!("the backup is listed ({})", backups.len()), backups.len() == 1 && backups[0].is_complete());
    let Some(backup) = backups.into_iter().next().filter(|b| b.is_complete()) else { return };
    let choice = RestoreChoice { site_name: ONE.into(), directory: folder.clone(), backup };
    pc.finish("Restore", |s, op| dnnm_wiring::restore_backup::restore_backup(s, choice, op));
    pc.check("the file is as in the backup", read(&marker) == "before");
    let value = pc.sql(ONE, "SELECT v FROM zz_marker");
    pc.check(&format!("the database is as in the backup ({value})"), value == "1");
    pc.answers("zz-dnnm-one.dnndev.me");
    let left = pc.sql("master", &format!("SELECT name FROM sys.databases WHERE name LIKE '{ONE}[_]%'"));
    pc.check(&format!("no database is left beside it ({left:?})"), left.is_empty());
}

fn copies(pc: &mut Pc) {
    let request = dnnm_wiring::clone_project::clone_request(&pc.folder(ONE), TWO);
    pc.finish("Clone", |s, op| dnnm_wiring::clone_project::clone_project(s, request, op));
    let aliases = pc.aliases(TWO);
    pc.check(&format!("the clone has its own address ({aliases:?})"), aliases.contains("zz-dnnm-two.dnndev.me"));
    pc.answers("zz-dnnm-two.dnndev.me");
    pc.sql(TWO, "UPDATE zz_marker SET v = 3");
    let value = pc.sql(ONE, "SELECT v FROM zz_marker");
    pc.check("the clone's database is its own", value == "1");

    let output_folder = dnnm_wiring::export_for_deployment::default_folder(ONE, now());
    let request = ExportForDeploymentRequest {
        project_name: ONE.into(),
        project_directory: pc.folder(ONE),
        output_folder: output_folder.clone(),
        domains: vec!["www.example.com".into(), "example.com".into()],
        https: true,
        connection_string: None,
        include_database: true,
    };
    let (site, aliases) = (read(&pc.folder(ONE).join("web.config")), pc.aliases(ONE));
    pc.finish("Export for deployment", |s, op| {
        dnnm_wiring::export_for_deployment::export_for_deployment(s, request, op)
    });
    for file in ["zz-dnnm-one.zip", "zz-dnnm-one.bacpac", "DEPLOY.txt"] {
        pc.check(&format!("the package has {file}"), output_folder.join(file).metadata().is_ok_and(|m| m.len() > 0));
    }
    let untouched = read(&pc.folder(ONE).join("web.config")) == site && pc.aliases(ONE) == aliases;
    pc.check("the export leaves the site alone", untouched);

    let Some(backup) = list_backups(ONE).into_iter().next().filter(|b| b.is_complete()) else { return };
    let request = ImportRequest {
        project_name: THREE.into(),
        zip_path: backup.site_zip.unwrap(),
        backup_file: backup.database.unwrap(),
        host_name: None,
        port: None,
    };
    pc.finish("Import", |s, op| dnnm_wiring::host_project::import_project(s, request, op));
    pc.answers("zz-dnnm-three.dnndev.me");

    let request = RenameProjectRequest {
        site_name: THREE.into(),
        directory: pc.folder(THREE),
        new_name: FOUR.into(),
        rename_host: true,
        rename_database: true,
    };
    pc.finish("Rename", |s, op| dnnm_wiring::rename_project::rename_project(s, request, op));
    pc.check("the renamed site and database are there", pc.in_iis(FOUR) && pc.database_exists(FOUR));
    pc.check("the old name is gone", !pc.in_iis(THREE) && !pc.database_exists(THREE) && !pc.folder(THREE).exists());
    pc.answers("zz-dnnm-four.dnndev.me");
}

fn undo(pc: &mut Pc) {
    for stage in ["Copy", "Rewrite web.config"] {
        let cancel = CancelToken::new();
        let mut output = Output { cancel_at: Some((stage, cancel.clone())), ..Output::default() };
        let request = dnnm_wiring::clone_project::clone_request(&pc.folder(ONE), BROKEN);
        let title = format!("Clone, cancelled at '{stage}'");
        let outcome =
            pc.run_with(&title, &mut output, cancel, |s, op| dnnm_wiring::clone_project::clone_project(s, request, op));
        pc.check(&format!("{title}: is cancelled"), outcome == Outcome::Cancelled);
        pc.check(&format!("{title}: all undone ({:?})", output.problems), output.problems.is_empty());
        pc.gone(BROKEN);
    }
}

fn upgrade(pc: &mut Pc) {
    let request = UpgradeDnnRequest {
        site_name: ONE.into(),
        directory: pc.folder(ONE),
        release_api_url: dnnm_wiring::upgrade_dnn::release_apis(&pc.services.settings)[0].clone(),
        version: LAST_VERSION.into(),
    };
    pc.finish("Upgrade DNN", |s, op| dnnm_wiring::upgrade_dnn::upgrade_dnn(s, request, op));
    let version = dnn_version(&pc.folder(ONE)).unwrap_or_default();
    pc.check(&format!("DNN 10.4.1 is in its folder ({version})"), version.starts_with("10.4.1"));
    pc.answers("zz-dnnm-one.dnndev.me");
    let value = pc.sql(ONE, "SELECT v FROM zz_marker");
    pc.check("the upgrade keeps the site's data", value == "1");
}
