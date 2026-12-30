//! Sites on oxiis with a stand-in for the docker program: what it is asked, and what is made of its answers.

use super::*;

/// Records each call; `answers` are looked up by the start of the arguments, anything else succeeds with nothing.
#[derive(Default)]
struct FakeDocker {
    calls: Mutex<Vec<String>>,
    answers: Mutex<Vec<(&'static str, i32, String)>>,
}

impl FakeDocker {
    fn answering(answers: &[(&'static str, i32, &str)]) -> Arc<Self> {
        let answers = answers.iter().map(|(call, code, text)| (*call, *code, text.to_string())).collect();
        Arc::new(Self { calls: Mutex::default(), answers: Mutex::new(answers) })
    }

    fn answer(&self, call: &'static str, code: i32, text: &str) {
        self.answers.lock().unwrap().insert(0, (call, code, text.into()));
    }

    /// The calls so far, without the reads of the list, and forgets them.
    fn take(&self) -> Vec<String> {
        let calls = std::mem::take(&mut *self.calls.lock().unwrap());
        calls.into_iter().filter(|c| !c.starts_with("ps ")).collect()
    }
}

impl Docker for FakeDocker {
    fn run(&self, args: &[&str], _: Duration, _: Option<&CancelToken>) -> Result<ProcessResult, String> {
        let call = args.join(" ");
        let answers = self.answers.lock().unwrap();
        let found = answers.iter().find(|(start, ..)| call.starts_with(start));
        let (exit_code, text) = found.map(|(_, code, text)| (*code, text.clone())).unwrap_or_default();
        self.calls.lock().unwrap().push(call);
        let (stdout, stderr) = if exit_code == 0 { (text, String::new()) } else { (String::new(), text) };
        Ok(ProcessResult { exit_code, stdout, stderr })
    }
}

/// An IIS with one site, "old"; records what it is asked to do.
#[derive(Default)]
struct FakeIis {
    missing: bool,
    calls: Mutex<Vec<String>>,
}

impl FakeIis {
    fn call(&self, call: String) -> Result<(), IisError> {
        self.calls.lock().unwrap().push(call);
        Ok(())
    }
}

impl IisManager for FakeIis {
    fn is_available(&self) -> bool {
        !self.missing
    }
    fn server_state(&self) -> IisServerState {
        if self.missing { IisServerState::NotInstalled } else { IisServerState::Running }
    }
    fn site_runtimes(&self) -> Result<BTreeMap<String, IisSiteRuntime>, IisError> {
        if self.missing {
            return Err(IisError("IIS isn't installed".into()));
        }
        let site = IisSiteRuntime {
            id: 7,
            state: states::STARTED.into(),
            app_pool: "old".into(),
            app_pool_state: None,
            worker_process_ids: vec![],
            bindings: vec![],
            physical_path: r"C:\DNN\old".into(),
        };
        Ok(BTreeMap::from([("old".to_string(), site)]))
    }
    fn start_site(&self, site: &str) -> Result<(), IisError> {
        self.call(format!("start {site}"))
    }
    fn stop_site(&self, site: &str) -> Result<(), IisError> {
        self.call(format!("stop {site}"))
    }
    fn restart_site(&self, site: &str) -> Result<(), IisError> {
        self.call(format!("restart {site}"))
    }
    fn recycle_app_pool(&self, site: &str) -> Result<(), IisError> {
        self.call(format!("recycle {site}"))
    }
    fn control_server(&self, _: IisServerAction) -> Result<(), IisError> {
        self.call("server".into())
    }
    fn create_site(&self, site: &str, _: &Path, _: &str, _: u16) -> Result<(), IisError> {
        self.call(format!("create {site}"))
    }
    fn remove_site(&self, site: &str) -> Result<(), IisError> {
        self.call(format!("remove {site}"))
    }
    fn log_directory(&self, _: &str) -> Option<PathBuf> {
        None
    }
    fn app_pool_identity(&self, site: &str) -> String {
        format!(r"IIS APPPOOL\{site}")
    }
    fn enable_user_profile(&self, site: &str) -> Result<(), IisError> {
        self.call(format!("profile {site}"))
    }
    fn site_traffic(&self) -> HashMap<String, SiteTraffic> {
        HashMap::new()
    }
    fn requests_served(&self) -> HashMap<String, u64> {
        HashMap::new()
    }
    fn grant_permissions(&self, path: &Path, _: &[String]) -> Result<(), IisError> {
        self.call(format!("grant {}", path.display()))
    }
    fn remove_app_pool_profile(&self, pool: &str) -> Result<(), IisError> {
        self.call(format!("no profile {pool}"))
    }
}

const SHOP: &str = "dnnmanager-oxiis-shop\trunning\tshop\tshop.dnndev.me\t8090\n";
const CHOWN: &str = "run --rm --pull never --network none --mount type=volume,src=dnnmanager-oxiis-shop,dst=/srv/c/inetpub,volume-nocopy --entrypoint chown oxiis:latest -hR 2000:2000 /srv/c/inetpub/site";

/// The servers with the site "shop" on oxiis known already.
fn servers(docker: &Arc<FakeDocker>, iis: FakeIis) -> (SiteServers, Arc<FakeIis>) {
    let iis = Arc::new(iis);
    let servers = SiteServers::with(iis.clone(), docker.clone());
    servers.oxiis.changed();
    docker.take();
    (servers, iis)
}

#[test]
fn the_list_has_only_containers_dnn_manager_named() {
    let sites = parse_sites(&format!(
        "{SHOP}dnnmanager-oxiis-b\texited\tb\tb.me\t8091\r\n\
         somebody-elses\trunning\tc\tc.me\t8092\n\
         dnnmanager-oxiis-d\trunning\td\td.me\tnot-a-port\n\
         dnnmanager-oxiis-../e\trunning\t../e\te.me\t8093\n\
         half a line\n"
    ));
    assert_eq!(sites.keys().collect::<Vec<_>>(), ["b", "shop"]);
    assert_eq!(sites["shop"].browse_url().as_deref(), Some("http://shop.dnndev.me:8090"));
    assert_eq!(sites["shop"].physical_path, oxiis_site_folder("shop"));
    assert!(sites["shop"].is_started() && !sites["b"].is_started());
}

#[test]
fn both_servers_sites_are_one_list_and_each_is_asked_about_its_own() {
    let docker = FakeDocker::answering(&[("ps ", 0, SHOP)]);
    let (servers, iis) = servers(&docker, FakeIis::default());
    assert_eq!(servers.site_runtimes().unwrap().keys().collect::<Vec<_>>(), ["old", "shop"]);

    servers.stop_site("old").unwrap();
    servers.start_site("old").unwrap();
    servers.grant_permissions(Path::new(r"C:\DNN\old"), &[]).unwrap();
    assert_eq!(*iis.calls.lock().unwrap(), ["stop old", "start old", r"grant C:\DNN\old"]);
    assert!(docker.take().is_empty());

    servers.stop_site("shop").unwrap();
    assert_eq!(docker.take(), ["stop dnnmanager-oxiis-shop"]);
    servers.start_site("shop").unwrap();
    let answers = "exec dnnmanager-oxiis-shop oxiis pool list";
    assert_eq!(docker.take(), [CHOWN, "start dnnmanager-oxiis-shop", answers]);
    servers.restart_site("shop").unwrap();
    assert_eq!(docker.take(), [CHOWN, "restart dnnmanager-oxiis-shop", answers]);
    servers.recycle_app_pool("shop").unwrap();
    assert_eq!(docker.take(), [CHOWN, "exec dnnmanager-oxiis-shop oxiis pool recycle shop"]);
    servers.remove_site("shop").unwrap();
    assert_eq!(docker.take(), ["rm --force dnnmanager-oxiis-shop"], "the files go with the site's folder");
    assert_eq!(iis.calls.lock().unwrap().len(), 3, "IIS isn't asked about it");

    let refused = servers.replace_http_bindings("shop", &[("x.me".into(), 80)]).unwrap_err();
    assert!(refused.0.contains("only for sites on IIS"), "{refused}");
    assert_eq!(servers.log_directory("shop"), Some(oxiis_log_folder("shop")));
}

#[test]
fn without_iis_there_are_still_the_oxiis_sites() {
    let docker = FakeDocker::answering(&[("ps ", 0, SHOP)]);
    let (with_shop, _) = servers(&docker, FakeIis { missing: true, ..FakeIis::default() });
    assert_eq!(with_shop.site_runtimes().unwrap().keys().collect::<Vec<_>>(), ["shop"]);
    let (without, _) = servers(&FakeDocker::answering(&[]), FakeIis { missing: true, ..FakeIis::default() });
    assert!(without.site_runtimes().is_err());
}

#[test]
fn a_new_site_is_a_container_on_this_pc_only_with_its_own_config() {
    let docker = FakeDocker::answering(&[]);
    let (servers, iis) = servers(&docker, FakeIis::default());
    servers.create_site("shop", &oxiis_site_folder("shop"), "shop.dnndev.me", 8090).unwrap();
    let calls = docker.take();
    assert_eq!(calls[0], "rm --force dnnmanager-oxiis-shop");
    assert_eq!(
        calls[1],
        "create --pull never --name dnnmanager-oxiis-shop --label dnnmanager.site=shop \
         --label dnnmanager.host=shop.dnndev.me --label dnnmanager.port=8090 --restart unless-stopped \
         --security-opt no-new-privileges --publish 127.0.0.1:8090:8090 \
         --mount type=volume,src=dnnmanager-oxiis-shop,dst=/srv/c/inetpub,volume-nocopy oxiis:latest"
    );
    assert!(
        calls[2].starts_with("cp ") && calls[2].ends_with("dnnmanager-oxiis-shop:/etc/oxiis/applicationHost.config")
    );
    assert!(iis.calls.lock().unwrap().is_empty());
    let bad_host = servers.create_site("shop", &oxiis_site_folder("shop"), "a\" b", 8090).unwrap_err();
    assert!(bad_host.0.contains("host name"));
    assert!(docker.take().is_empty());

    servers.create_site("old", Path::new(r"C:\DNN\old"), "old.me", 80).unwrap();
    assert_eq!(*iis.calls.lock().unwrap(), ["create old"]);
}

#[test]
fn a_container_that_couldnt_be_made_can_still_be_removed_by_name() {
    let docker = FakeDocker::answering(&[("cp ", 1, "no space left"), ("ps ", 0, SHOP)]);
    let (servers, _) = servers(&docker, FakeIis::default());
    let failed = servers.create_site("shop", &oxiis_site_folder("shop"), "shop.me", 8090).unwrap_err();
    assert_eq!(failed.0, "Docker: no space left");
    docker.take();
    // Docker stops answering: the site stays known, so the undo doesn't go to IIS.
    docker.answer("ps ", 1, "error during connect: x");
    servers.oxiis.changed();
    servers.remove_site("shop").unwrap();
    assert_eq!(docker.take(), ["rm --force dnnmanager-oxiis-shop"]);
}

#[test]
fn what_docker_lacks_is_said_in_words_to_act_on() {
    let cancel = CancelToken::new();
    let check = |answers: &[(&'static str, i32, &str)]| {
        super::check(FakeDocker::answering(answers).as_ref(), 0, &cancel).unwrap_err()
    };
    assert!(check(&[("version", -1, "docker isn't installed.")]).starts_with("Docker isn't installed"));
    let down = "failed to connect to the docker API at npipe:////./pipe/dockerDesktopLinuxEngine";
    assert!(check(&[("version", 1, down)]).starts_with("Docker isn't running"));
    assert!(check(&[("image inspect", 1, "No such image")]).contains("docker build -t oxiis -f docker/Dockerfile ."));

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(port_free(port).unwrap_err().contains("is in use"));
    drop(listener);
    assert!(port_free(port).is_ok());
}

#[test]
fn only_the_sites_own_volume_is_made_and_deleted() {
    let (docker, cancel) =
        (FakeDocker::answering(&[("volume ls", 0, "x\ndnnmanager-oxiis-Shop\n")]), CancelToken::new());
    assert!(storage_exists(docker.as_ref(), "shop", &cancel).unwrap(), "whatever its case");
    assert!(!storage_exists(docker.as_ref(), "sho", &cancel).unwrap());
    create_storage(docker.as_ref(), "shop", &cancel).unwrap();
    remove_storage(docker.as_ref(), &oxiis_site_folder("shop"), &cancel).unwrap();
    assert_eq!(
        docker.take()[2..],
        ["volume create --label dnnmanager.site=shop dnnmanager-oxiis-shop", "volume rm --force dnnmanager-oxiis-shop"]
    );
    assert!(create_storage(docker.as_ref(), "../x", &cancel).is_err());
    assert!(remove_storage(docker.as_ref(), Path::new(DOCKER_VOLUMES), &cancel).is_err());
    assert!(docker.take().is_empty());
}

#[test]
fn the_container_reaches_this_pcs_sql_server_by_dockers_name_for_it() {
    assert_eq!(server_from_container("localhost,1433"), "host.docker.internal,1433");
    assert_eq!(server_from_container("127.0.0.1"), "host.docker.internal,1433");
    assert_eq!(server_from_container(r".\SQLEXPRESS,51433"), "host.docker.internal,51433");
    assert_eq!(server_from_container("db.example.com,1433"), "db.example.com,1433");
}

#[test]
fn the_servers_config_has_the_site_and_never_stops_its_pool() {
    let config = server_config("shop", "shop.dnndev.me", 8090);
    assert!(config.contains(r#"bindingInformation="*:8090:shop.dnndev.me""#));
    assert!(config.contains(r#"physicalPath="C:\inetpub\site""#));
    assert!(config.contains(r#"idleTimeout="00:00:00""#));
}
