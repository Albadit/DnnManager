//! Starting DNN Manager: what `main` makes before there is a window - its rights, the one running instance, the
//! database, IIS (or the stand-in) and the log - and starting it again.

use std::path::Path;
use std::sync::Arc;

use dnnm_application::iis::IisManager;
use dnnm_infrastructure::app_db::AppDatabase;
use dnnm_infrastructure::iis::AppcmdIis;
use dnnm_infrastructure::iis_fixture::FixtureIis;
use dnnm_logs::daily_file::DailyLogFile;
use dnnm_logs::logger::FileLogger;

use crate::oxiis::SiteServers;

pub use dnnm_infrastructure::locale::number_separators;
pub use dnnm_infrastructure::paths::{FIXTURE, STAND_IN_DATA};
pub use dnnm_infrastructure::windows_security::{is_elevated, relaunch_elevated};
pub use dnnm_logs::run_log::{RunLog, RunStatus};
pub use dnnm_openwith::warm_up as find_editors;
pub use dnnm_system::single_instance::{create_running_marker, hand_off_to_running, listen};
#[cfg(windows)]
pub use dnnm_system::update_helper::{is_helper, run as run_helper};

/// From here on Windows doesn't let DNN Manager follow a junction that a program without administrator rights made: with
/// DNN Manager's rights, a delete or a write through one would reach wherever that program pointed it. False where
/// Windows doesn't have it - DNN Manager's own link checks still hold.
#[cfg(windows)]
pub fn refuse_untrusted_junctions() -> bool {
    dnnm_system::files::redirection::enforce()
}

/// `--after <pid>` (`AppRestart.AfterArgument`): started by a restart - wait for that DNN Manager to end first.
const AFTER_ARGUMENT: &str = "--after";

/// Started by a restart: waits (up to 30 seconds) for the previous DNN Manager to exit (`AppRestart.WaitForPrevious`).
pub fn wait_for_previous() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(at) = args.iter().position(|a| a == AFTER_ARGUMENT)
        && let Some(pid) = args.get(at + 1).and_then(|p| p.parse::<u32>().ok())
    {
        dnnm_system::update_helper::wait_for_exit(pid, std::time::Duration::from_secs(30));
    }
}

/// `args` without `--after <pid>`.
fn without_after(mut args: Vec<String>) -> Vec<String> {
    if let Some(at) = args.iter().position(|a| a == AFTER_ARGUMENT) {
        args.drain(at..(at + 2).min(args.len()));
    }
    args
}

/// The arguments DNN Manager was started with, without `--after <pid>`.
pub fn own_args() -> Vec<String> {
    without_after(std::env::args().skip(1).collect())
}

/// Starts DNN Manager again with the same arguments: the new one waits for this one to end before anything else -
/// else it would find it running and only bring its window forward.
pub fn start_again() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe)
        .arg(AFTER_ARGUMENT)
        .arg(std::process::id().to_string())
        .args(own_args())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// `dnnmanager.db`.
pub fn open_database() -> AppDatabase {
    AppDatabase::new(dnnm_infrastructure::paths::database_file())
}

/// IIS and the sites on oxiis, whose files only Windows reaches in Docker's storage - or, with `fixture`, the stand-in
/// with that file's sites.
pub fn open_iis(fixture: Option<&Path>) -> Result<Arc<dyn IisManager>, String> {
    Ok(match fixture {
        Some(file) => Arc::new(FixtureIis::load(file)?),
        None if cfg!(windows) => Arc::new(SiteServers::new(Arc::new(AppcmdIis))),
        None => Arc::new(AppcmdIis),
    })
}

/// DNN Manager's daily log gets DNN Manager's own lines - not those of the libraries under it (GPUI's renderer).
struct OwnLog(FileLogger);

impl log::Log for OwnLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        let target = metadata.target();
        (target.starts_with("dnnm") || target.starts_with("DnnManager")) && self.0.enabled(metadata)
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            self.0.log(record);
        }
    }

    fn flush(&self) {
        self.0.flush();
    }
}

/// DNN Manager's own log, `Documents\DnnManager\logs\dnnmanager-<yyyymmdd>.log` (`DailyLogFile`).
pub struct OwnLogFile(Arc<DailyLogFile>);

impl OwnLogFile {
    /// Opens it and sends the `log` crate's lines there.
    pub fn open() -> Self {
        let file = DailyLogFile::open(dnnm_logs::catalog::logs_directory());
        if log::set_boxed_logger(Box::new(OwnLog(FileLogger::new(file.clone())))).is_ok() {
            log::set_max_level(log::LevelFilter::Info);
        }
        Self(file)
    }

    /// Where an operation's lines go.
    pub fn run_log(&self) -> Arc<RunLog> {
        Arc::new(RunLog::new(self.0.clone()))
    }

    /// DNN Manager ends: the log is closed, and a password left on the clipboard for SSMS goes.
    pub fn close(&self) {
        self.0.close();
        dnnm_openwith::secret_clipboard::clear_if_still_ours();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restart_keeps_the_users_arguments_and_drops_its_own() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert_eq!(without_after(args(&["--after", "42", "--x"])), args(&["--x"]));
        assert_eq!(without_after(args(&["--x", "--after", "42"])), args(&["--x"]));
        assert_eq!(without_after(args(&["--after"])), args(&[]));
        assert_eq!(without_after(args(&["--x"])), args(&["--x"]));
    }

    #[test]
    fn a_fixture_that_isnt_there_is_said() {
        assert!(open_iis(Some(Path::new("no-such-sites.xml"))).err().unwrap().contains("no-such-sites.xml"));
    }
}
