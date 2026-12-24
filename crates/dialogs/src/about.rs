//! Settings → About for the GPUI build (`Pages/AboutInfo.cs`, `Diagnostics/MachineInfo.cs`): which DNN Manager this
//! is, what it runs on and what it works with (`dnnm_wiring::machine` reads Windows, IIS and the .NET Framework).
//!
//! Deviations: the build has no commit or build date stamped in yet, so "Build" and "Built" aren't shown; ".NET" is
//! the UI toolkit and language this build is made with; the libraries are the Rust ones that do the work of
//! Microsoft.Web.Administration (appcmd.exe) and Microsoft.Data.SqlClient (tiberius).

use dnnm_wiring::machine::{MachineFacts, is_elevated};
use dnnm_wiring::prerequisites::DockerStatus;

/// The dot beside a value (`Health`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    None,
    Ok,
    Warning,
    Unknown,
    Bad,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutRow {
    pub key: &'static str,
    pub value: String,
    pub health: Health,
    /// Said under the value - why GitHub couldn't be reached.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AboutSection {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub rows: Vec<AboutRow>,
}

impl AboutSection {
    fn new(title: &'static str, subtitle: &'static str) -> Self {
        Self { title, subtitle, rows: Vec::new() }
    }

    fn add(&mut self, key: &'static str, value: impl Into<String>, health: Health, detail: Option<String>) {
        self.rows.push(AboutRow { key, value: value.into(), health, detail });
    }
}

/// The update status as the app's updater has it (`AppUpdater.StatusText`, its state's dot, the problem when GitHub
/// couldn't be reached) - passed in by the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateStatus {
    pub text: String,
    pub health: Health,
    pub problem: Option<String>,
}

impl Default for UpdateStatus {
    fn default() -> Self {
        Self { text: "not checked yet".into(), health: Health::None, problem: None }
    }
}

pub const REPOSITORY: &str = dnnm_wiring::updates::REPOSITORY;

/// Docker as the Docker container card sees it (`AboutInfo.DockerAsync`).
pub fn docker_text(status: &Result<DockerStatus, String>) -> String {
    match status {
        Ok(d) if !d.desktop_installed => "not installed".into(),
        Ok(d) => {
            let client = d.client_version.clone().unwrap_or_else(|| "installed".into());
            if d.engine_running {
                format!("{client} - engine {} running", d.engine_version.clone().unwrap_or_default())
            } else {
                format!("{client} - engine not running")
            }
        }
        Err(e) => e.clone(),
    }
}

fn architecture() -> String {
    // The OS's, not this process's: an x64 process on ARM64 Windows says so.
    let os = std::env::var("PROCESSOR_ARCHITEW6432")
        .or_else(|_| std::env::var("PROCESSOR_ARCHITECTURE"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let os = match os.as_str() {
        "amd64" => "x64",
        "arm64" => "ARM64",
        "x86" => "x86",
        "" => "unknown",
        other => return format!("{} process on {other} Windows", process_architecture()),
    };
    format!("{} process on {os} Windows", process_architecture())
}

fn process_architecture() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        other => other,
    }
}

/// The sections About shows. `machine` and `docker` are None while they are being read ("checking…").
pub fn sections(update: &UpdateStatus, machine: Option<&MachineFacts>, docker: Option<&str>) -> Vec<AboutSection> {
    let version = env!("CARGO_PKG_VERSION");
    let mut app = AboutSection::new("DNN Manager", "the program");
    app.add("Version", version, Health::None, None);
    if let Some(folder) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.display().to_string())) {
        app.add("Program folder", folder, Health::None, None);
    }
    let channel = if cfg!(debug_assertions) {
        "development (Debug build)"
    } else if version.contains('-') {
        "pre-release"
    } else {
        "stable"
    };
    app.add("Release channel", channel, Health::None, None);
    app.add("Update", update.text.clone(), update.health, update.problem.clone());
    app.add("License", "MIT", Health::None, None);
    app.add("Repository", REPOSITORY, Health::None, None);
    app.add("Documentation", format!("{REPOSITORY}/tree/main/.docs"), Health::None, None);

    let mut runtime = AboutSection::new("Runs on", "this PC");
    runtime.add("UI", "GPUI 0.2 (Rust)", Health::None, None);
    runtime.add("Architecture", architecture(), Health::None, None);
    runtime.add("Windows", machine.map_or_else(|| "checking…".to_string(), |m| m.windows.clone()), Health::None, None);
    let admin = is_elevated();
    runtime.add(
        "Administrator",
        if admin { "yes - it manages IIS" } else { "no" },
        if admin { Health::None } else { Health::Bad },
        None,
    );

    let mut components = AboutSection::new("Works with", "Windows and its own libraries");
    match machine {
        Some(m) => {
            components.add(
                "IIS",
                m.iis.clone().unwrap_or_else(|| "not installed".into()),
                if m.iis.is_none() { Health::Bad } else { Health::None },
                None,
            );
            components.add(
                ".NET Framework (sites)",
                m.net_framework.clone().unwrap_or_else(|| "not found".into()),
                if m.net_framework.is_none() { Health::Bad } else { Health::None },
                None,
            );
        }
        None => {
            components.add("IIS", "checking…", Health::None, None);
            components.add(".NET Framework (sites)", "checking…", Health::None, None);
        }
    }
    components.add("Docker", docker.unwrap_or("checking…"), Health::None, None);
    components.add("IIS configuration", r"appcmd.exe (%windir%\System32\inetsrv)", Health::None, None);
    components.add("SQL Server client", "tiberius 0.13", Health::None, None);
    vec![app, runtime, components]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_docker_as_the_card_sees_it() {
        assert_eq!(docker_text(&Ok(DockerStatus::default())), "not installed");
        let running = DockerStatus {
            desktop_installed: true,
            client_version: Some("29.8.1".into()),
            engine_running: true,
            engine_version: Some("29.8.1".into()),
            ..Default::default()
        };
        assert_eq!(docker_text(&Ok(running)), "29.8.1 - engine 29.8.1 running");
        let stopped = DockerStatus { desktop_installed: true, ..Default::default() };
        assert_eq!(docker_text(&Ok(stopped)), "installed - engine not running");
    }

    #[test]
    fn sections_show_checking_until_read() {
        let s = sections(&UpdateStatus::default(), None, None);
        assert_eq!(s.iter().map(|s| s.title).collect::<Vec<_>>(), vec!["DNN Manager", "Runs on", "Works with"]);
        assert!(s[2].rows.iter().any(|r| r.key == "Docker" && r.value == "checking…"));
        assert!(s[0].rows.iter().any(|r| r.key == "License" && r.value == "MIT"));
    }
}
