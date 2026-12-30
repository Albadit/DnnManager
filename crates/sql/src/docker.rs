//! Docker: the container's and volume's names checked where they are used, the shared SQL Server container's
//! docker-compose.yml made from the settings - shown with a placeholder instead of the sa password, run with the real
//! one handed to `docker compose` on standard input so it is never written to a file - and what Docker and the
//! container are doing.

use std::path::{Path, PathBuf};
use std::time::Duration;

use dnnm_application::operation::{CancelToken, Reporter};

use crate::model::{DockerOptions, DockerStatus};
use crate::programs::{self, Resolved, Run, is_elevated, known_folders};

/// What Docker itself allows for a container or a volume: a letter or digit, then letters, digits, `_ . -` - so a
/// name can't be read as an option (`--privileged`) or a path (a bind mount).
pub fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    !name.is_empty()
        && name.len() <= 128
        && chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Why `name` (the `what`'s, e.g. "container") can't be used - or None when it can.
pub fn name_refusal(name: &str, what: &str) -> Option<String> {
    (!is_valid_name(name)).then(|| {
        format!(
            "'{name}' can't be the {what}'s name - only letters, digits, '_', '.' and '-', starting with a letter or digit \
             (Settings → Docker container)."
        )
    })
}

// All projects share one SQL container, so there is one compose project name.
const COMPOSE_PROJECT_NAME: &str = "dnn-mssql";
// What the compose project was called before - its container is handed over to the new name.
const OLD_COMPOSE_PROJECT_NAME: &str = "dnn-shared";
const PASSWORD_PLACEHOLDER: &str = "<your-sa-password>";

/// The SQL Server image: one known release (2022 CU27) by its digest - not 2022-latest. Raised by hand.
pub const SQL_SERVER_IMAGE: &str = "mcr.microsoft.com/mssql/server:2022-CU27-ubuntu-22.04@sha256:4402d880dd4c34bfa7d8705e56a86cd6c88da80a1f6bbbe741f999e76264a090";

/// The docker-compose.yml for these settings, with a placeholder instead of the sa password - to show or copy.
pub fn render(docker: &DockerOptions) -> String {
    build(docker, false, os_supports_ipv6())
}

/// Where the container's port is published, as compose's `ports` items: on both loopback addresses when it is reached
/// as localhost (only this PC can reach it), on every interface for another host in the settings.
pub fn published_on(docker: &DockerOptions, ipv6: bool) -> Vec<String> {
    let port = format!("{}:1433", docker.default_port);
    let host = docker.container_ip.trim();
    let local = host.eq_ignore_ascii_case("localhost") || matches!(host, "127.0.0.1" | "." | "::1");
    if !local {
        return vec![port];
    }
    // Without IPv6 on Windows, compose would fail on [::1] - and localhost is 127.0.0.1 only then anyway.
    if ipv6 { vec![format!("127.0.0.1:{port}"), format!("[::1]:{port}")] } else { vec![format!("127.0.0.1:{port}")] }
}

/// Why SQL Server won't take `password` for sa on a new data volume (its password policy) - or None when it will. It
/// says so only in the container's log, and stops: Docker then restarts it for ever.
pub fn sa_password_problem(password: &str) -> Option<&'static str> {
    let kinds = [
        password.chars().any(char::is_uppercase),
        password.chars().any(char::is_lowercase),
        password.chars().any(|c| c.is_ascii_digit()),
        password.chars().any(|c| !c.is_alphanumeric()),
    ];
    if password.chars().count() < 8 {
        Some("it needs at least 8 characters")
    } else if kinds.into_iter().filter(|k| *k).count() < 3 {
        Some("it needs three of these four: uppercase letters, lowercase letters, digits and symbols")
    } else {
        None
    }
}

fn os_supports_ipv6() -> bool {
    std::net::UdpSocket::bind("[::1]:0").is_ok()
}

fn build(docker: &DockerOptions, with_password: bool, ipv6: bool) -> String {
    // Double-quoted YAML scalars; compose also interpolates "$", so a literal one is written "$$".
    let q = |value: &str| format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "$$"));
    let header = if with_password {
        "# Run by DNN Manager (Environment -> Set up docker-compose).".to_string()
    } else {
        format!("# Replace {PASSWORD_PLACEHOLDER} below with the SA password from Settings -> SQL Server, then run:")
    };
    let password = if with_password { q(&docker.sa_password) } else { format!("\"{PASSWORD_PLACEHOLDER}\"") };
    let ports = published_on(docker, ipv6).iter().map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join("\n      - ");
    format!(
        r#"# Shared SQL Server for all DNN Manager projects - one container for every project.
# Made from DNN Manager's settings (Settings -> SQL Server and Docker container).
{header}
#   docker compose -p {COMPOSE_PROJECT_NAME} -f docker-compose.yml up -d
services:
  sqlserver:
    image: {SQL_SERVER_IMAGE}
    container_name: {container}
    hostname: {container}
    environment:
      ACCEPT_EULA: "Y"
      MSSQL_SA_PASSWORD: {password}
      MSSQL_PID: {pid}
      MSSQL_COLLATION: {collation}
    ports:
      - {ports}
    volumes:
      - {volume_mount}
    restart: unless-stopped
    healthcheck:
      # $$ keeps compose from filling it in: the shell in the container reads its own MSSQL_SA_PASSWORD - and hands
      # it to sqlcmd in SQLCMDPASSWORD, not with -P, where the container's process list would show it.
      test: ["CMD-SHELL", "SQLCMDPASSWORD=\"$$MSSQL_SA_PASSWORD\" /opt/mssql-tools18/bin/sqlcmd -S localhost -U sa -C -No -Q \"SELECT 1\" || exit 1"]
      interval: 30s
      timeout: 10s
      retries: 5
      start_period: 60s

volumes:
  {volume}:
    name: {volume}
"#,
        container = q(&docker.container_name),
        pid = q(&docker.mssql_pid),
        collation = q(&docker.collation),
        volume_mount = q(&format!("{}:/var/opt/mssql", docker.volume_name)),
        volume = q(&docker.volume_name),
    )
    .replace('\n', "\r\n")
}

/// The compose plugin docker would run when it is one others could change, else None. The docker DNN Manager runs
/// reads DNN Manager's own configuration folder: it looks for plugins there, then in `%ProgramData%\Docker\cli-plugins`
/// - a folder any user may make - and then in Docker Desktop's (Program Files).
fn untrusted_compose_plugin() -> Option<String> {
    if !is_elevated() {
        return None;
    }
    let config = crate::dirs::docker_config().ok();
    let folders: Vec<PathBuf> = [
        config.map(|c| c.join("cli-plugins")),
        Some(known_folders::program_data().join("Docker").join("cli-plugins")),
        Some(PathBuf::from(known_folders::program_files()).join("Docker").join("cli-plugins")),
    ]
    .into_iter()
    .flatten()
    .collect();
    for folder in folders {
        let plugin = folder.join("docker-compose.exe");
        if !plugin.is_file() {
            continue;
        }
        return match programs::resolve(&plugin.display().to_string()) {
            Resolved::Path(_) => None,
            Resolved::Refused { copy, .. } => Some(copy),
            Resolved::Missing => Some(plugin.display().to_string()),
        };
    }
    None
}

/// Runs `docker compose up -d` with the docker-compose.yml for `docker`, sa password included - creates the
/// container, or updates it after the settings changed. No file is written (`IDockerComposeService.UpAsync`).
pub fn up(docker: &DockerOptions, reporter: &mut dyn Reporter, cancel: &CancelToken) -> Result<(), String> {
    if let Some(refused) =
        name_refusal(&docker.container_name, "container").or_else(|| name_refusal(&docker.volume_name, "volume"))
    {
        return Err(refused);
    }
    remove_old_project_container(&docker.container_name, reporter, cancel)?;
    // There already: its databases are kept - and so is the sa password it was first made with.
    let volume = Run::new("docker", &["volume", "inspect", "--format", "{{.Name}}", &docker.volume_name])
        .cancel(cancel)
        .timeout(Duration::from_secs(30))
        .run()?;
    if volume.success() {
        reporter.info(&format!(
            "The data volume '{}' exists already - its databases are kept, and its sa password is the one it was made with.",
            docker.volume_name
        ));
    } else if let Some(problem) = sa_password_problem(&docker.sa_password) {
        // Only for a new volume: one that exists has its password already, whatever it is.
        return Err(format!(
            "SQL Server won't take the sa password in Settings → Database server: {problem}. Change it there and Save, \
             then Set up docker-compose again."
        ));
    }

    reporter.info("Running docker compose up -d with the settings (the first run downloads the SQL Server image)…");
    if let Some(plugin) = untrusted_compose_plugin() {
        return Err(format!(
            "Didn't run docker compose: Docker would use {plugin}, which programs without administrator rights could change - \
             and DNN Manager runs it as Administrator. Remove it (Docker Desktop has its own, in Program Files) and try again."
        ));
    }
    let yaml = build(docker, true, os_supports_ipv6());
    // Each line as it comes - the first run pulls well over a GB.
    let shared = std::sync::Mutex::new(&mut *reporter);
    let progress = |line: &str| {
        if !line.trim().is_empty() {
            shared.lock().unwrap_or_else(|e| e.into_inner()).info(line.trim());
        }
    };
    let mut run = Run::new("docker", &["compose", "-p", COMPOSE_PROJECT_NAME, "-f", "-", "up", "-d"])
        .cancel(cancel)
        .stdin_text(&yaml);
    run.on_output = Some(&progress);
    let r = run.run()?;
    if r.success() {
        return Ok(());
    }
    if r.exit_code == -1 {
        let why = r.stderr.trim();
        return Err(if why.is_empty() || why.contains("isn't installed") {
            "Docker is not installed or not on PATH - install Docker Desktop, start it and try again.".into()
        } else {
            why.to_string()
        });
    }
    let error = r.stderr.trim();
    Err(format!("docker compose up failed: {}", if error.is_empty() { r.stdout.trim() } else { error }))
}

/// Restarts after which a container that keeps stopping is given up on.
const MAX_RESTARTS: u32 = 3;

/// Why SQL Server in `container` won't come up, however long it is waited for: it stops and Docker keeps restarting
/// it. None while it may still get ready - and when Docker can't say.
pub fn startup_failure(container: &str, cancel: &CancelToken) -> Option<String> {
    let ask = |args: &[&str]| {
        let r = Run::new("docker", args).cancel(cancel).timeout(Duration::from_secs(30)).run().ok()?;
        r.success().then_some(r)
    };
    let state = ask(&["inspect", "--type", "container", "-f", "{{.State.Status}}|{{.RestartCount}}", container])?;
    let (status, restarts) = state.stdout.trim().split_once('|')?;
    if status != "restarting" {
        return None;
    }
    let logs = ask(&["logs", "--tail", "100", container])?;
    failure_in(container, restarts.parse().ok()?, &format!("{}\n{}", logs.stderr, logs.stdout))
}

/// [`startup_failure`] of a restarting container, from its restarts and the end of its log.
fn failure_in(container: &str, restarts: u32, log: &str) -> Option<String> {
    const REFUSED: &str = "Unable to set system administrator password:";
    if let Some((_, why)) = log.lines().rev().find_map(|l| l.split_once(REFUSED)) {
        return Some(format!(
            "SQL Server won't take the sa password in Settings → Database server: {}. Change it there and Save, then \
             Set up docker-compose again.",
            why.trim().trim_end_matches('.')
        ));
    }
    if restarts < MAX_RESTARTS {
        return None;
    }
    let last = log.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("(its log is empty)");
    Some(format!(
        "SQL Server in the container '{container}' keeps stopping, so it was not waited for any longer. The last line of \
         its log: {last} - see the rest with: docker logs {container}"
    ))
}

/// A container made under the old compose project name would block the new project: removed, so compose makes it
/// again under the new name. The databases are kept: they live in the volume.
fn remove_old_project_container(
    container: &str,
    reporter: &mut dyn Reporter,
    cancel: &CancelToken,
) -> Result<(), String> {
    let inspect =
        Run::new("docker", &["inspect", "-f", "{{ index .Config.Labels \"com.docker.compose.project\" }}", container])
            .cancel(cancel)
            .run()?;
    if !inspect.success() || inspect.stdout.trim() != OLD_COMPOSE_PROJECT_NAME {
        return Ok(());
    }
    reporter.info(&format!(
        "Moving '{container}' from the compose project '{OLD_COMPOSE_PROJECT_NAME}' to '{COMPOSE_PROJECT_NAME}' - \
         the container is made again, the databases stay in the volume…"
    ));
    let removed = Run::new("docker", &["rm", "-f", container]).cancel(cancel).run()?;
    if !removed.success() {
        reporter.warn(&format!("Could not remove the old container: {}", removed.stderr.trim()));
        return Ok(());
    }
    // The old project's network is empty now (best effort - another container may still use it).
    Run::new("docker", &["network", "rm", &format!("{OLD_COMPOSE_PROJECT_NAME}_default")]).cancel(cancel).run()?;
    Ok(())
}

// Installed for all users (Program Files), or for this account only (%LOCALAPPDATA%\Programs).
fn docker_desktop_exe() -> PathBuf {
    let all = PathBuf::from(known_folders::program_files()).join("Docker").join("Docker").join("Docker Desktop.exe");
    let own = std::env::var_os("LOCALAPPDATA")
        .map(|l| Path::new(&l).join("Programs").join("DockerDesktop").join("Docker Desktop.exe"));
    [Some(all.clone()), own].into_iter().flatten().find(|p| p.is_file()).unwrap_or(all)
}

/// Docker Desktop, its engine, and the state of the container `container_name` (`GetDockerStatusAsync`).
pub fn status(container_name: &str, cancel: Option<&CancelToken>) -> Result<DockerStatus, String> {
    // One call answers both "CLI there?" and "engine up?": the client version prints even when the engine is down.
    // Docker Desktop half started can leave the CLI waiting for ever: a question gets half a minute.
    let mut version = Run::new("docker", &["version", "--format", "{{.Client.Version}}|{{.Server.Version}}"])
        .timeout(Duration::from_secs(30));
    version.cancel = cancel;
    let v = version.run()?;
    let (client, server) = parse_version(&v.stdout);
    let installed = !client.is_empty() || docker_desktop_exe().is_file();
    if !(v.success() && !server.is_empty()) {
        return Ok(DockerStatus {
            desktop_installed: installed,
            client_version: (!client.is_empty()).then_some(client),
            ..Default::default()
        });
    }
    if !is_valid_name(container_name) {
        return Err(name_refusal(container_name, "container").unwrap_or_default());
    }
    let filter = format!("name=^{container_name}$");
    let mut ps = Run::new("docker", &["ps", "-a", "--filter", &filter, "--format", "{{.State}}|{{.Status}}"])
        .timeout(Duration::from_secs(30));
    ps.cancel = cancel;
    let c = ps.run()?;
    let (state, status) = if c.success() { parse_container(&c.stdout) } else { (None, None) };
    Ok(DockerStatus {
        desktop_installed: true,
        client_version: Some(client),
        engine_running: true,
        engine_version: Some(server),
        container_state: state,
        container_status: status,
    })
}

fn parse_version(output: &str) -> (String, String) {
    let mut parts = output.trim().split('|');
    let client = parts.next().unwrap_or_default().trim().to_string();
    let server = parts.next().unwrap_or_default().trim().to_string();
    (client, server)
}

fn parse_container(output: &str) -> (Option<String>, Option<String>) {
    let Some(line) = output.lines().map(str::trim).find(|l| !l.is_empty()) else { return (None, None) };
    let mut parts = line.split('|');
    (parts.next().map(str::to_string), parts.next().map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_could_be_read_as_options_or_paths_are_refused() {
        for (name, valid) in [
            ("dnn-sqlserver", true),
            ("sql_2022.local", true),
            ("--privileged", false),
            ("-d", false),
            ("C:/data", false),
            ("../etc", false),
            ("a b", false),
            ("", false),
        ] {
            assert_eq!(is_valid_name(name), valid, "{name}");
        }
        assert!(name_refusal("-d", "volume").unwrap().starts_with("'-d' can't be the volume's name"));
    }

    #[test]
    fn the_container_runs_a_pinned_image_and_its_health_check_has_no_password_on_its_command_line() {
        let compose = render(&DockerOptions::default());
        assert!(compose.contains("image: mcr.microsoft.com/mssql/server:2022-CU"));
        assert!(compose.contains("@sha256:"));
        assert!(!compose.contains("2022-latest"));
        assert!(!compose.contains(" -P "));
        assert!(compose.contains(r#"MSSQL_SA_PASSWORD: "<your-sa-password>""#));
    }

    #[test]
    fn the_password_goes_only_into_what_docker_compose_is_handed_and_is_quoted() {
        let docker = DockerOptions { sa_password: "Pa$$\"w\\rd".into(), ..Default::default() };
        assert!(!render(&docker).contains("Pa$$"));
        assert!(build(&docker, true, false).contains(r#"MSSQL_SA_PASSWORD: "Pa$$$$\"w\\rd""#));
    }

    #[test]
    fn an_sa_password_sql_server_would_refuse_is_found() {
        for (password, taken) in [
            ("", false),
            ("Ab1!xyz", false),
            ("Ab1!xyzw", true),
            ("abcdefgh1", false),
            ("Abcdefgh1", true),
            ("abcdefg-1", true),
            ("ABCDEFGH", false),
        ] {
            assert_eq!(sa_password_problem(password).is_none(), taken, "{password}");
        }
    }

    #[test]
    fn a_container_that_keeps_stopping_says_why() {
        // As SQL Server 2022 CU27 logs it.
        let log = "2026-12-30 12:37:47.68 spid46s     ERROR: Unable to set system administrator password: Password \
                   validation failed. The password must be at least 8 characters..\n\
                   2026-12-30 12:37:47.68 spid46s     An error occurred during server setup.\n";
        assert_eq!(
            failure_in("sql", 1, log).unwrap(),
            "SQL Server won't take the sa password in Settings → Database server: Password validation failed. The \
             password must be at least 8 characters. Change it there and Save, then Set up docker-compose again."
        );
        assert_eq!(failure_in("sql", 2, "out of memory\n"), None, "it may still get ready");
        assert!(failure_in("sql", 3, "x\nout of memory\n\n").unwrap().contains("its log: out of memory - see"));
    }

    #[test]
    fn a_local_container_is_published_on_both_loopback_addresses() {
        let local = DockerOptions { container_ip: "localhost".into(), default_port: 1433, ..Default::default() };
        assert_eq!(published_on(&local, true), ["127.0.0.1:1433:1433", "[::1]:1433:1433"]);
        assert_eq!(published_on(&local, false), ["127.0.0.1:1433:1433"]);
        let network = DockerOptions { container_ip: "192.168.1.20".into(), default_port: 1433, ..Default::default() };
        assert_eq!(published_on(&network, true), ["1433:1433"]);

        // Each address its own item of the ports list, at the list's indentation.
        let compose = build(&local, false, true);
        let items: Vec<&str> = compose.lines().filter(|l| l.contains(":1433:1433\"")).collect();
        assert_eq!(items.len(), 2, "{compose}");
        assert!(items.iter().all(|i| i.starts_with("      - \"")));
    }

    #[test]
    fn dockers_answers_are_read() {
        assert_eq!(parse_version("28.3.2|28.3.2\n"), ("28.3.2".into(), "28.3.2".into()));
        assert_eq!(parse_version("28.3.2|\n"), ("28.3.2".into(), String::new()));
        assert_eq!(
            parse_container("running|Up 2 hours (healthy)\n"),
            (Some("running".into()), Some("Up 2 hours (healthy)".into()))
        );
        assert_eq!(parse_container("\n"), (None, None));
    }

    /// Read-only: `docker version` and `docker ps -a` - needs Docker Desktop.
    #[test]
    #[ignore = "needs Docker Desktop"]
    fn status_of_the_container() {
        let status = status("dnn-sqlserver", None).unwrap();
        assert!(status.desktop_installed, "{status:?}");
        println!("{status:?}");
    }
}
