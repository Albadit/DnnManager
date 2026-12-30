//! Sites on oxiis (experimental): each in a Docker container of its own, with its files and request logs in a volume of
//! its own. Docker's labels say which containers are DNN Manager's and where each site answers; nothing else keeps a
//! list of them. [`SiteServers`] joins them to IIS's sites, so the rest of DNN Manager sees one list.

use std::collections::{BTreeMap, HashMap};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use dnnm_application::iis::{
    IisBinding, IisError, IisManager, IisPoolSettings, IisServerAction, IisServerState, IisSiteDetails, IisSiteRuntime,
    states,
};
use dnnm_application::operation::CancelToken;
use dnnm_application::project::SiteTraffic;
use dnnm_application::web_server::{
    DOCKER_VOLUMES, WebServer, iis_only, oxiis_log_folder, oxiis_name, oxiis_site_folder, oxiis_volume,
};
use dnnm_domain::validate_project_name;
use dnnm_infrastructure::sql_address::{DEFAULT_PORT, SqlServerAddress};
use dnnm_infrastructure::web_config::DOCKER_HOST;
use dnnm_sql::programs::{ProcessResult, Run};

/// The image, built on this PC: it isn't published, so Docker never looks for it on the internet - there anyone could
/// have put one of that name.
const IMAGE: &str = "oxiis:latest";
/// Where the volume is in the container: drive C:'s inetpub.
const INETPUB: &str = "/srv/c/inetpub";
/// The account of the image's application pools.
const POOL_ACCOUNT: &str = "2000:2000";

const SITE_LABEL: &str = "dnnmanager.site";
const HOST_LABEL: &str = "dnnmanager.host";
const PORT_LABEL: &str = "dnnmanager.port";
const LIST_FORMAT: &str = "{{.Names}}\t{{.State}}\t{{.Label \"dnnmanager.site\"}}\t{{.Label \"dnnmanager.host\"}}\t{{.Label \"dnnmanager.port\"}}";

/// A question to Docker; Docker Desktop half started can leave one waiting for ever.
const ASK_LIMIT: Duration = Duration::from_secs(20);
/// Making, stopping and removing a container, or going over all files of a site.
const WORK_LIMIT: Duration = Duration::from_secs(120);
/// How long a started server may take to answer.
const START_LIMIT: Duration = Duration::from_secs(30);
/// The containers are read this often while there are any; and seldom while there are none, so that a PC without
/// oxiis sites pays next to nothing for them.
const READ_EVERY: Duration = Duration::from_secs(4);
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// The docker program, so the tests can stand in for it.
pub(crate) trait Docker: Send + Sync {
    /// Err only for a cancel, as [`Run::run`].
    fn run(&self, args: &[&str], limit: Duration, cancel: Option<&CancelToken>) -> Result<ProcessResult, String>;
}

pub(crate) struct DockerCli;

impl Docker for DockerCli {
    fn run(&self, args: &[&str], limit: Duration, cancel: Option<&CancelToken>) -> Result<ProcessResult, String> {
        let mut run = Run::new("docker", args).timeout(limit);
        run.cancel = cancel;
        run.run()
    }
}

/// What docker answered, or why it failed in words that say what to do.
fn ask(
    docker: &dyn Docker,
    args: &[&str],
    limit: Duration,
    cancel: Option<&CancelToken>,
) -> Result<ProcessResult, String> {
    let result = docker.run(args, limit, cancel)?;
    if result.success() { Ok(result) } else { Err(failure(&result)) }
}

fn failure(result: &ProcessResult) -> String {
    let error = result.stderr.trim();
    let lower = error.to_lowercase();
    if result.exit_code == -1 && lower.contains("isn't installed") {
        "Docker isn't installed. A site on oxiis needs Docker Desktop.".into()
    } else if ["cannot connect", "error during connect", "failed to connect", "docker desktop is unable"]
        .iter()
        .any(|words| lower.contains(words))
    {
        "Docker isn't running. Start Docker Desktop and try again.".into()
    } else if error.is_empty() {
        format!("Docker failed (exit code {}).", result.exit_code)
    } else {
        format!("Docker: {error}")
    }
}

// ─── What New project and Remove ask of Docker ───────────────────────────────

/// Whether an oxiis site can run on this PC, answering on `port`.
pub(crate) fn check(docker: &dyn Docker, port: u16, cancel: &CancelToken) -> Result<(), String> {
    ask(docker, &["version", "--format", "{{.Server.Version}}"], ASK_LIMIT, Some(cancel))?;
    let image = docker.run(&["image", "inspect", "--format", "{{.Id}}", IMAGE], ASK_LIMIT, Some(cancel))?;
    if !image.success() {
        return Err(format!(
            "Docker has no image {IMAGE}. Build it once, in the folder of the oxiis source: docker build -t oxiis -f docker/Dockerfile ."
        ));
    }
    if !Path::new(DOCKER_VOLUMES).is_dir() {
        return Err(format!(
            "Docker Desktop's storage isn't at {DOCKER_VOLUMES}. A site on oxiis needs Docker Desktop with its WSL 2 engine and Linux containers."
        ));
    }
    port_free(port)
}

fn port_free(port: u16) -> Result<(), String> {
    TcpListener::bind(("127.0.0.1", port))
        .map(|_| ())
        .map_err(|_| format!("Port {port} is in use on this PC (IIS has port 80). Choose another port."))
}

pub(crate) fn storage_exists(docker: &dyn Docker, site: &str, cancel: &CancelToken) -> Result<bool, String> {
    // The list, not an inspect: an inspect fails as well when Docker doesn't answer.
    let volumes = ask(docker, &["volume", "ls", "--quiet"], ASK_LIMIT, Some(cancel))?;
    let name = oxiis_name(site);
    Ok(volumes.stdout.lines().any(|v| v.trim().eq_ignore_ascii_case(&name)))
}

pub(crate) fn create_storage(docker: &dyn Docker, site: &str, cancel: &CancelToken) -> Result<(), String> {
    validate_project_name(site)?;
    let label = format!("{SITE_LABEL}={site}");
    ask(docker, &["volume", "create", "--label", &label, &oxiis_name(site)], ASK_LIMIT, Some(cancel)).map(|_| ())
}

/// Deletes the volume that holds `folder` - only one DNN Manager made for a site ([`oxiis_volume`]).
pub(crate) fn remove_storage(docker: &dyn Docker, folder: &Path, cancel: &CancelToken) -> Result<(), String> {
    let volume = oxiis_volume(folder).ok_or("This isn't the folder of an oxiis site.")?;
    ask(docker, &["volume", "rm", "--force", &volume], WORK_LIMIT, Some(cancel)).map(|_| ())
}

/// Gives every file of the site to its application pool: what Windows writes in the volume belongs to root, and DNN has
/// to be able to change its own web.config.
pub(crate) fn give_volume_to_pool(
    docker: &dyn Docker,
    volume: &str,
    cancel: Option<&CancelToken>,
) -> Result<(), String> {
    let mount = mount(volume);
    let folder = format!("{INETPUB}/site");
    let args = [
        "run",
        "--rm",
        "--pull",
        "never",
        "--network",
        "none",
        "--mount",
        &mount,
        "--entrypoint",
        "chown",
        IMAGE,
        "-hR",
        POOL_ACCOUNT,
        &folder,
    ];
    ask(docker, &args, WORK_LIMIT, cancel).map(|_| ())
}

fn mount(volume: &str) -> String {
    format!("type=volume,src={volume},dst={INETPUB},volume-nocopy")
}

/// A SQL Server on this PC as the site's container reaches it; one elsewhere as it is.
pub(crate) fn server_from_container(server: &str) -> String {
    let address = SqlServerAddress::parse(server);
    if address.on_this_machine() && !address.is_local_db {
        format!("{DOCKER_HOST},{}", address.port.unwrap_or(DEFAULT_PORT))
    } else {
        server.to_string()
    }
}

/// The server's applicationHost.config: this one site. Its pool never stops for being idle - the first page after that
/// takes half a minute.
fn server_config(site: &str, host: &str, port: u16) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<configuration>
  <system.applicationHost>
    <applicationPools>
      <add name="{site}" managedRuntimeVersion="v4.0">
        <processModel idleTimeout="00:00:00" />
      </add>
    </applicationPools>
    <sites>
      <site name="{site}" id="1">
        <application path="/" applicationPool="{site}">
          <virtualDirectory path="/" physicalPath="C:\inetpub\site" />
        </application>
        <bindings>
          <binding protocol="http" bindingInformation="*:{port}:{host}" />
        </bindings>
      </site>
    </sites>
  </system.applicationHost>
</configuration>
"#
    )
}

/// `docker ps`'s lines as sites. A container counts only when it has the name DNN Manager gives that site's.
fn parse_sites(list: &str) -> BTreeMap<String, IisSiteRuntime> {
    let mut sites = BTreeMap::new();
    for line in list.lines() {
        let parts: Vec<&str> = line.trim_end().split('\t').collect();
        let [name, state, site, host, port] = parts[..] else { continue };
        let Ok(port) = port.parse::<u16>() else { continue };
        if validate_project_name(site).is_err() || name != oxiis_name(site) {
            continue;
        }
        let state = match state {
            "running" => states::STARTED,
            "restarting" => states::STARTING,
            "removing" => states::STOPPING,
            _ => states::STOPPED,
        };
        let runtime = IisSiteRuntime {
            id: 1,
            state: state.into(),
            app_pool: "oxiis (experimental)".into(),
            app_pool_state: None,
            worker_process_ids: Vec::new(),
            bindings: vec![IisBinding::parse("http", &format!("*:{port}:{host}"), false)],
            physical_path: oxiis_site_folder(site),
        };
        sites.insert(site.to_string(), runtime);
    }
    sites
}

// ─── The sites ───────────────────────────────────────────────────────────────

#[derive(Default)]
struct Known {
    sites: BTreeMap<String, IisSiteRuntime>,
    read_at: Option<Instant>,
    reading: bool,
    /// Counts the changes made here: a list read before one is dropped.
    changes: u64,
}

/// The oxiis sites on this PC. The list is read in the background: the window never waits for Docker.
struct OxiisSites {
    docker: Arc<dyn Docker>,
    known: Arc<Mutex<Known>>,
}

fn lock(known: &Mutex<Known>) -> MutexGuard<'_, Known> {
    known.lock().unwrap_or_else(|e| e.into_inner())
}

/// None when Docker doesn't answer: its sites can't be shown then.
fn read(docker: &dyn Docker) -> Option<BTreeMap<String, IisSiteRuntime>> {
    let filter = format!("label={SITE_LABEL}");
    let args = ["ps", "--all", "--filter", &filter, "--format", LIST_FORMAT];
    ask(docker, &args, ASK_LIMIT, None).ok().map(|r| parse_sites(&r.stdout))
}

impl OxiisSites {
    fn new(docker: Arc<dyn Docker>) -> Self {
        Self { docker, known: Arc::default() }
    }

    /// The sites as last read; starts reading them again when that was a while ago.
    fn sites(&self) -> BTreeMap<String, IisSiteRuntime> {
        let mut known = lock(&self.known);
        let every = if known.sites.is_empty() { LOOK_EVERY } else { READ_EVERY };
        if !known.reading && known.read_at.is_none_or(|at| at.elapsed() >= every) {
            known.reading = true;
            let changes = known.changes;
            let (docker, shared) = (Arc::clone(&self.docker), Arc::clone(&self.known));
            std::thread::spawn(move || {
                let sites = read(docker.as_ref()).unwrap_or_default();
                let mut known = lock(&shared);
                known.reading = false;
                if known.changes == changes {
                    known.sites = sites;
                    known.read_at = Some(Instant::now());
                }
            });
        }
        known.sites.clone()
    }

    /// Reads them now: after a change, so that the rows show it at once.
    fn changed(&self) {
        let sites = read(self.docker.as_ref());
        let mut known = lock(&self.known);
        known.changes += 1;
        // Unread, the list stays as it was: what was just made can still be undone by its name.
        if let Some(sites) = sites {
            known.sites = sites;
            known.read_at = Some(Instant::now());
        }
    }

    fn has(&self, site: &str) -> bool {
        lock(&self.known).sites.contains_key(site)
    }

    fn docker(&self, args: &[&str]) -> Result<ProcessResult, IisError> {
        ask(self.docker.as_ref(), args, WORK_LIMIT, None).map_err(IisError)
    }

    /// Makes the container, not started yet. One of that name is replaced; the files are in the volume.
    fn create(&self, site: &str, host: &str, port: u16) -> Result<(), IisError> {
        validate_project_name(site).map_err(IisError)?;
        if host.is_empty() || !host.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-')) {
            return Err(IisError("The host name can only have letters, digits, '.' and '-'.".into()));
        }
        let name = oxiis_name(site);
        self.docker(&["rm", "--force", &name])?;
        let labels = [format!("{SITE_LABEL}={site}"), format!("{HOST_LABEL}={host}"), format!("{PORT_LABEL}={port}")];
        // This PC only, as the SQL container.
        let publish = format!("127.0.0.1:{port}:{port}");
        let mount = mount(&name);
        let made = self.docker(&[
            "create",
            "--pull",
            "never",
            "--name",
            &name,
            "--label",
            &labels[0],
            "--label",
            &labels[1],
            "--label",
            &labels[2],
            "--restart",
            "unless-stopped",
            "--security-opt",
            "no-new-privileges",
            "--publish",
            &publish,
            "--mount",
            &mount,
            IMAGE,
        ]);
        let configured = made.and_then(|_| self.configure(&name, &server_config(site, host, port)));
        self.changed();
        configured
    }

    fn give_to_pool(&self, volume: &str) -> Result<(), IisError> {
        give_volume_to_pool(self.docker.as_ref(), volume, None).map_err(IisError)
    }

    fn configure(&self, name: &str, config: &str) -> Result<(), IisError> {
        let file = dnnm_sql::dirs::temp().map_err(IisError)?.join(format!("{name}.config"));
        std::fs::write(&file, config).map_err(|e| IisError(format!("{}: {e}", file.display())))?;
        let target = format!("{name}:/etc/oxiis/applicationHost.config");
        let copied = self.docker(&["cp", &file.display().to_string(), &target]);
        let _ = std::fs::remove_file(&file);
        copied.map(|_| ())
    }

    fn start(&self, site: &str, command: &str) -> Result<(), IisError> {
        let name = oxiis_name(site);
        // Files changed from Windows since it last ran are the pool's again.
        let started = self
            .give_to_pool(&name)
            .and_then(|()| self.docker(&[command, &name]).map(|_| ()))
            .and_then(|()| self.wait_until_it_answers(&name));
        self.changed();
        started
    }

    fn wait_until_it_answers(&self, name: &str) -> Result<(), IisError> {
        let until = Instant::now() + START_LIMIT;
        loop {
            if self.docker(&["exec", name, "oxiis", "pool", "list"]).is_ok() {
                return Ok(());
            }
            if Instant::now() >= until {
                let log = self.docker(&["logs", "--tail", "5", name]).map(|r| format!("{}{}", r.stdout, r.stderr));
                let log = log.unwrap_or_default();
                return Err(IisError(format!(
                    "oxiis didn't answer within {} seconds. The end of its log: {}",
                    START_LIMIT.as_secs(),
                    log.trim()
                )));
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    fn stop(&self, site: &str) -> Result<(), IisError> {
        let stopped = self.docker(&["stop", &oxiis_name(site)]).map(|_| ());
        self.changed();
        stopped
    }

    fn recycle(&self, site: &str) -> Result<(), IisError> {
        if !self.sites().get(site).is_some_and(IisSiteRuntime::is_started) {
            return Ok(());
        }
        self.give_to_pool(&oxiis_name(site))?;
        self.docker(&["exec", &oxiis_name(site), "oxiis", "pool", "recycle", site]).map(|_| ())
    }

    /// The container only: the volume with the files goes with the site's folder.
    fn remove(&self, site: &str) -> Result<(), IisError> {
        let removed = self.docker(&["rm", "--force", &oxiis_name(site)]).map(|_| ());
        self.changed();
        removed
    }
}

/// IIS and the sites on oxiis, as one: an oxiis site is known by its name, a new one by its folder.
pub struct SiteServers {
    iis: Arc<dyn IisManager>,
    oxiis: OxiisSites,
}

impl SiteServers {
    pub fn new(iis: Arc<dyn IisManager>) -> Self {
        Self::with(iis, Arc::new(DockerCli))
    }

    pub(crate) fn with(iis: Arc<dyn IisManager>, docker: Arc<dyn Docker>) -> Self {
        Self { iis, oxiis: OxiisSites::new(docker) }
    }

    fn only_on_iis(&self, site: &str, what: &str) -> Result<(), IisError> {
        if self.oxiis.has(site) { Err(IisError(iis_only(what))) } else { Ok(()) }
    }
}

impl IisManager for SiteServers {
    fn is_available(&self) -> bool {
        self.iis.is_available()
    }
    fn server_state(&self) -> IisServerState {
        self.iis.server_state()
    }
    fn site_runtimes(&self) -> Result<BTreeMap<String, IisSiteRuntime>, IisError> {
        let on_oxiis = self.oxiis.sites();
        match self.iis.site_runtimes() {
            Ok(mut sites) => {
                sites.extend(on_oxiis);
                Ok(sites)
            }
            // Without IIS there are still these.
            Err(_) if !on_oxiis.is_empty() && !self.iis.is_available() => Ok(on_oxiis),
            Err(e) => Err(e),
        }
    }
    fn start_site(&self, site: &str) -> Result<(), IisError> {
        if self.oxiis.has(site) { self.oxiis.start(site, "start") } else { self.iis.start_site(site) }
    }
    fn stop_site(&self, site: &str) -> Result<(), IisError> {
        if self.oxiis.has(site) { self.oxiis.stop(site) } else { self.iis.stop_site(site) }
    }
    fn restart_site(&self, site: &str) -> Result<(), IisError> {
        if self.oxiis.has(site) { self.oxiis.start(site, "restart") } else { self.iis.restart_site(site) }
    }
    fn recycle_app_pool(&self, site: &str) -> Result<(), IisError> {
        if self.oxiis.has(site) { self.oxiis.recycle(site) } else { self.iis.recycle_app_pool(site) }
    }
    fn control_server(&self, action: IisServerAction) -> Result<(), IisError> {
        self.iis.control_server(action)
    }
    fn create_site(&self, site: &str, physical_path: &Path, host: &str, port: u16) -> Result<(), IisError> {
        match WebServer::of_folder(physical_path) {
            WebServer::Oxiis => self.oxiis.create(site, host, port),
            WebServer::Iis => self.iis.create_site(site, physical_path, host, port),
        }
    }
    fn remove_site(&self, site: &str) -> Result<(), IisError> {
        if self.oxiis.has(site) { self.oxiis.remove(site) } else { self.iis.remove_site(site) }
    }
    fn stop_site_and_wait(&self, site: &str, timeout: Duration) -> Result<(), IisError> {
        // docker stop returns once the container has ended.
        if self.oxiis.has(site) { self.oxiis.stop(site) } else { self.iis.stop_site_and_wait(site, timeout) }
    }
    fn log_directory(&self, site: &str) -> Option<PathBuf> {
        if self.oxiis.has(site) { Some(oxiis_log_folder(site)) } else { self.iis.log_directory(site) }
    }
    fn app_pool_identity(&self, site: &str) -> String {
        self.iis.app_pool_identity(site)
    }
    fn enable_user_profile(&self, site: &str) -> Result<(), IisError> {
        self.only_on_iis(site, "LocalDB")?;
        self.iis.enable_user_profile(site)
    }
    fn site_traffic(&self) -> HashMap<String, SiteTraffic> {
        self.iis.site_traffic()
    }
    fn requests_served(&self) -> HashMap<String, u64> {
        self.iis.requests_served()
    }
    fn site_details(&self, site: &str) -> Option<IisSiteDetails> {
        if self.oxiis.has(site) { None } else { self.iis.site_details(site) }
    }
    fn replace_http_bindings(&self, site: &str, bindings: &[(String, u16)]) -> Result<(), IisError> {
        self.only_on_iis(site, "Host names")?;
        self.iis.replace_http_bindings(site, bindings)
    }
    fn set_pool_settings(&self, site: &str, settings: &IisPoolSettings) -> Result<(), IisError> {
        self.only_on_iis(site, "App pool")?;
        self.iis.set_pool_settings(site, settings)
    }
    fn rename_site(&self, site: &str, new_name: &str, physical_path: &Path) -> Result<(), IisError> {
        self.only_on_iis(site, "Rename")?;
        self.iis.rename_site(site, new_name, physical_path)
    }
    fn grant_permissions(&self, path: &Path, identities: &[String]) -> Result<(), IisError> {
        match oxiis_volume(path) {
            Some(volume) => self.oxiis.give_to_pool(&volume),
            None => self.iis.grant_permissions(path, identities),
        }
    }
    fn remove_app_pool_profile(&self, pool: &str) -> Result<(), IisError> {
        self.iis.remove_app_pool_profile(pool)
    }
}

#[cfg(test)]
mod tests;
