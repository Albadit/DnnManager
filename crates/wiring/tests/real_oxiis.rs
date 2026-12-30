//! A site on oxiis against real Docker and a real SQL Server: DNN installed in its container, opened, stopped, started,
//! restarted, its logs read, a set-up cancelled half-way, and removed. Needs Docker Desktop with the `oxiis` image and
//! the internet, takes several minutes, and runs only when `DNNM_REAL_OXIIS` names a throwaway SQL Server container as
//! `container:port:sa-password`. How to run it: `.docs/testing.md`.
//!
//! It touches only its own: containers and volumes named `dnnmanager-oxiis-zz-dnnm-…`, that container's databases, and
//! the data folder `DNNMANAGER_GPUI_DATA` names. IIS is a stand-in without sites.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dnnm_application::operation::{CancelToken, Operation, Outcome, Prompt, Reporter, run};
use dnnm_application::project::ProjectState;
use dnnm_application::records::InstallMode;
use dnnm_application::settings::Settings;
use dnnm_application::use_cases::remove_project::{RemoveProjectRequest, SiteToRemove};
use dnnm_application::use_cases::setup_project::{DnnAccount, SetupProjectRequest};
use dnnm_application::use_cases::{SiteAction, control_sites};
use dnnm_application::web_server::{WebServer, oxiis_name, oxiis_site_folder};
use dnnm_wiring::app_data::StandInSystem;
use dnnm_wiring::backups::backups_root;
use dnnm_wiring::oxiis::SiteServers;
use dnnm_wiring::{AppDatabase, Services};

const SITE: &str = "zz-dnnm-oxiis";
const CANCELLED: &str = "zz-dnnm-oxiis-cancelled";
const PORT: u16 = 18090;
const VERSION: &str = "v10.4.1";

/// Prints what an operation says, and cancels it at the stage named.
#[derive(Default)]
struct Output {
    cancel_at: Option<(&'static str, CancelToken)>,
}

impl Reporter for Output {
    fn step(&mut self, title: &str) {
        println!("  == {title}");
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
    }
    fn fail(&mut self, text: &str) {
        println!("  XX {text}");
    }
}

/// Says yes, but only about the test's own.
struct OwnOnly;

impl Prompt for OwnOnly {
    fn confirm(&self, question: &str, yes: &str, _: &str, _: bool) -> bool {
        println!("  ?? {} [{yes}]", question.replace(['\r', '\n'], " "));
        question.contains("zz-dnnm")
    }
    fn choose(&self, _: &str, _: &[&str]) -> Option<usize> {
        None
    }
}

fn docker(args: &[&str]) -> String {
    let out = Command::new("docker").args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Pc {
    services: Services,
    sql_container: String,
    password: String,
    failures: Vec<String>,
}

impl Pc {
    fn check(&mut self, what: &str, ok: bool) {
        println!("{} {what}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            self.failures.push(what.into());
        }
    }

    fn run(
        &self,
        title: &str,
        cancel_at: Option<&'static str>,
        work: impl FnOnce(&Services, &mut Operation) -> Result<(), String>,
    ) -> Outcome {
        println!("\n#### {title}");
        let (started, token) = (Instant::now(), CancelToken::new());
        let mut output = Output { cancel_at: cancel_at.map(|stage| (stage, token.clone())) };
        let outcome = run(&mut output, &OwnOnly, token, &CancelToken::new(), |op| work(&self.services, op));
        println!("  -> {outcome:?} after {:.0} s", started.elapsed().as_secs_f32());
        outcome
    }

    fn setup(&self, name: &str, port: u16) -> SetupProjectRequest {
        SetupProjectRequest {
            project_name: name.into(),
            release_api_url: dnnm_wiring::upgrade_dnn::release_apis(&self.services.settings)[0].clone(),
            version: Some(VERSION.into()),
            host_name: None,
            port: Some(port),
            web_server: WebServer::Oxiis,
            install_mode: InstallMode::Automatic,
            account: Some(DnnAccount {
                user_name: "host".into(),
                password: "Zz-Dnnm-1st!pass".into(),
                email: "host@example.com".into(),
                website_name: "Throwaway".into(),
                language: "en-US".into(),
                template: "Default Website".into(),
            }),
            database: None,
        }
    }

    fn control(&mut self, action: SiteAction) {
        let outcome =
            self.run(&format!("{action:?}"), None, |s, op| control_sites(&*s.iis, &[SITE.to_string()], action, op));
        self.check(&format!("{action:?} finishes"), outcome == Outcome::Finished);
    }

    fn state(&self) -> String {
        self.services.iis.site_runtimes().unwrap_or_default().get(SITE).map(|s| s.state.clone()).unwrap_or_default()
    }

    fn answers(&mut self, when: &str) {
        let started = Instant::now();
        let answer =
            dnnm_dnn::connectivity::check(&format!("http://{SITE}.dnndev.me:{PORT}/"), 180, &CancelToken::new());
        println!("  {answer:?} after {:.0} s", started.elapsed().as_secs_f32());
        self.check(&format!("the site answers 200 {when}"), answer == Ok(200));
    }

    fn sql(&self, query: &str) -> String {
        let out = Command::new("docker")
            .args(["exec", "-e", "SQLCMDPASSWORD", &self.sql_container, "/opt/mssql-tools18/bin/sqlcmd", "-C", "-b"])
            .args(["-h", "-1", "-W", "-S", "localhost", "-U", "sa", "-Q", &format!("SET NOCOUNT ON; {query}")])
            .env("SQLCMDPASSWORD", &self.password)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Nothing of the project is left.
    fn gone(&mut self, site: &str) {
        let name = oxiis_name(site);
        let filter = format!("name=^/?{name}$");
        self.check(&format!("{site}: no container"), docker(&["ps", "-aq", "--filter", &filter]).is_empty());
        self.check(&format!("{site}: no volume"), !docker(&["volume", "ls", "-q"]).lines().any(|v| v == name));
        let databases = self.sql(&format!("SELECT COUNT(*) FROM sys.databases WHERE name = '{site}'"));
        self.check(&format!("{site}: no database ({databases})"), databases == "0");
        let logins = self.sql(&format!("SELECT COUNT(*) FROM sys.server_principals WHERE name = 'dnn_{site}'"));
        self.check(&format!("{site}: no SQL login ({logins})"), logins == "0");
    }
}

/// The services of one test, with a data folder of its own (the tests run side by side); None when it isn't asked for.
fn pc(folder: &str) -> Option<Pc> {
    let Ok(spec) = std::env::var("DNNM_REAL_OXIIS") else {
        eprintln!("DNNM_REAL_OXIIS isn't set - skipped");
        return None;
    };
    let mut parts = spec.splitn(3, ':');
    let (container, port, password) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
    assert!(container.starts_with("zz-dnnm"), "a throwaway container only, named zz-dnnm-…");
    let data = PathBuf::from(std::env::var("DNNMANAGER_GPUI_DATA").expect("DNNMANAGER_GPUI_DATA: a folder of its own"));
    assert!(backups_root().starts_with(&data), "set DNNMANAGER_GPUI_FIXTURE too, or the user's own folder is used");
    let data = data.join(folder);
    let fixture = data.join("no-sites.xml");
    std::fs::create_dir_all(data.join("projects")).unwrap();
    std::fs::write(&fixture, "<appcmd></appcmd>").unwrap();

    let mut settings = Settings::default();
    let projects = data.join("projects");
    for (key, value) in [
        ("projects.baseDirectory", projects.to_str().unwrap()),
        ("sqlServer.port", port),
        ("sqlServer.saPassword", password),
        ("docker.containerName", container),
    ] {
        settings.set(key, value);
    }
    let own = Arc::new(StandInSystem::default());
    let iis = dnnm_wiring::start::open_iis(Some(&fixture)).unwrap();
    Some(Pc {
        services: Services {
            iis: Arc::new(SiteServers::new(iis)),
            db: AppDatabase::new(data.join("dnnmanager.db")),
            settings,
            secrets: own.clone(),
            sign_in: own,
        },
        sql_container: container.into(),
        password: password.into(),
        failures: Vec::new(),
    })
}

#[test]
fn a_site_on_oxiis_from_new_project_to_remove() {
    let Some(mut pc) = pc("whole") else { return };
    let request = pc.setup(SITE, PORT);
    let outcome = pc.run("Create", None, |s, op| dnnm_wiring::setup_project::setup_project(s, request, op));
    pc.check("Create finishes", outcome == Outcome::Finished);
    if outcome == Outcome::Finished {
        use_it(&mut pc);
    }
    let site = SiteToRemove { name: SITE.into(), directory: oxiis_site_folder(SITE), in_projects_folder: true };
    let outcome = pc.run("Remove", None, |s, op| {
        dnnm_wiring::remove_project::remove_project(s, RemoveProjectRequest { sites: vec![site] }, op)
    });
    pc.check("Remove finishes", outcome == Outcome::Finished);
    pc.gone(SITE);
    assert!(pc.failures.is_empty(), "{:#?}", pc.failures);
}

#[test]
fn a_cancelled_set_up_leaves_nothing() {
    let Some(mut pc) = pc("cancelled") else { return };
    let request = pc.setup(CANCELLED, PORT + 1);
    let outcome = pc.run("Create, cancelled", Some("Configuring DNN"), |s, op| {
        dnnm_wiring::setup_project::setup_project(s, request, op)
    });
    pc.check("a cancelled set-up is cancelled", outcome == Outcome::Cancelled);
    pc.gone(CANCELLED);
    assert!(pc.failures.is_empty(), "{:#?}", pc.failures);
}

fn use_it(pc: &mut Pc) {
    pc.answers("after the set-up");
    let folder = oxiis_site_folder(SITE);
    let runtime = pc.services.iis.site_runtimes().unwrap()[SITE].clone();
    let mut project = ProjectState::from_site(SITE.into(), runtime);
    dnnm_infrastructure::site_folder::read_folder(&mut project, pc.services.settings.base_directory().as_ref());
    println!("  {:?} {:?} {:?}", project.dnn_version, project.database_name, project.database_server);
    pc.check("its DNN version is read", project.dnn_version.as_deref().is_some_and(|v| VERSION.contains(v)));
    pc.check("its database is read", project.database_name.as_deref() == Some(SITE));
    pc.check("Remove may delete its files", project.in_projects_folder);

    let logs = dnnm_wiring::site_logs::of_site(&*pc.services.iis, &project);
    let titles: Vec<_> = logs.iter().map(|l| l.title.clone()).collect();
    println!("  {titles:?}");
    pc.check("its request log is listed", titles.iter().any(|t| t.starts_with("oxiis requests")));

    pc.control(SiteAction::Stop);
    let state = pc.state();
    pc.check(&format!("it is stopped ({state})"), state == "Stopped");
    let answer = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], PORT).into(), Duration::from_secs(3));
    pc.check("nothing answers", answer.is_err());

    let taken = pc.setup(CANCELLED, PORT);
    let outcome = pc.run("Create on its port", None, |s, op| dnnm_wiring::setup_project::setup_project(s, taken, op));
    let said = matches!(&outcome, Outcome::Failed(e) if e.contains("is used by the site"));
    pc.check("a stopped site keeps its port", said);

    // Changed from Windows, so Docker's root owns it until the start gives it back.
    let config = folder.join("web.config");
    let text = std::fs::read(&config).unwrap();
    std::fs::remove_file(&config).unwrap();
    std::fs::write(&config, text).unwrap();
    pc.control(SiteAction::Start);
    pc.answers("after Start");
    let owner = docker(&["exec", &oxiis_name(SITE), "stat", "-c", "%u:%g", "/srv/c/inetpub/site/web.config"]);
    pc.check(&format!("web.config is the pool's again ({owner})"), owner == "2000:2000");
    pc.control(SiteAction::Restart);
    pc.answers("after Restart");
}
