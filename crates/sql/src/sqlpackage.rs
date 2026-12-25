//! Microsoft's SqlPackage: a database to a `.bacpac` and back - the supported way to copy an Azure SQL Database, which
//! can't make a native .bak. Installed on first use as a .NET tool in DNN Manager's own tools folder
//! (`%ProgramData%\DnnManager\tools`), which only administrators can change.
//!
//! As in the C#, the connection string - password included - is on SqlPackage's command line: Import and Export take
//! no publish profile, and the other ways (/SourcePassword, /TargetPassword) are command-line arguments too. SqlPackage
//! runs elevated, as DNN Manager does, so programs without administrator rights can't read it; its output is never
//! put in a message with the password in it ([`hide`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

use dnnm_application::operation::{CancelToken, Reporter};

use crate::client::{Conn, block_on, values};
use crate::connection_strings::for_server;
use crate::model::SiteSqlConnection;
use crate::programs::{self, Resolved, Run};

/// The version installed: a known one, not whatever nuget.org has as latest the day it is first needed. Raised by hand.
pub const PINNED_VERSION: &str = "170.5.96";

const INSTALL_HINT: &str = "SqlPackage was not found. Install the .NET SDK for all users and try again - DNN Manager then installs SqlPackage itself.";

// The .NET build of SqlPackage can't resolve a collation's custom-locale LCID with ICU: Windows' NLS instead.
const USE_NLS: (&str, &str) = ("DOTNET_SYSTEM_GLOBALIZATION_USENLS", "true");

// SqlPackage is built for one .NET version and doesn't start with only a newer one installed: that one is then used.
const ROLL_FORWARD: (&str, &str) = ("DOTNET_ROLL_FORWARD", "Major");

/// Finds the SqlPackage executable: DNN Manager's own tools folder, then a copy on the computer's PATH that only
/// administrators can change. Never one of the user's own (a global .NET tool in ~/.dotnet/tools).
fn resolve_exe() -> Option<PathBuf> {
    if let Ok(tools) = crate::dirs::tools() {
        let tool = tools.join("sqlpackage.exe");
        if tool.is_file() {
            return Some(tool);
        }
    }
    match programs::resolve("sqlpackage.exe") {
        Resolved::Path(path) if path.is_absolute() => Some(path),
        _ => None,
    }
}

/// Makes sure SqlPackage is there, installing it (one-time) with `dotnet tool install` when it isn't.
pub fn ensure_available(reporter: &mut dyn Reporter, cancel: &CancelToken) -> Result<(), String> {
    if resolve_exe().is_some() {
        return Ok(());
    }
    reporter.info("SqlPackage not found - installing it (one-time)…");
    let tools = crate::dirs::tools()?;
    reporter.info(&format!(
        "Running: dotnet tool install Microsoft.SqlPackage --version {PINNED_VERSION} --tool-path {}",
        tools.display()
    ));
    // Only from nuget.org, by a NuGet.Config of DNN Manager's own: the user's is theirs to change.
    let nuget_config = crate::dirs::temp()?.join("sqlpackage.nuget.config");
    std::fs::write(
        &nuget_config,
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<configuration>\r\n  <packageSources>\r\n    <clear />\r\n    \
         <add key=\"nuget.org\" value=\"https://api.nuget.org/v3/index.json\" protocolVersion=\"3\" />\r\n  </packageSources>\r\n  \
         <packageSourceMapping>\r\n    <packageSource key=\"nuget.org\">\r\n      <package pattern=\"*\" />\r\n    </packageSource>\r\n  \
         </packageSourceMapping>\r\n</configuration>\r\n",
    )
    .map_err(|e| format!("Could not run 'dotnet' to install SqlPackage ({e}). Install the .NET SDK for all users (so 'dotnet' is on PATH), then retry."))?;
    let tool_path = tools.display().to_string();
    let config = nuget_config.display().to_string();
    let r = Run::new(
        "dotnet",
        &[
            "tool",
            "install",
            "Microsoft.SqlPackage",
            "--version",
            PINNED_VERSION,
            "--tool-path",
            &tool_path,
            "--configfile",
            &config,
        ],
    )
    .cancel(cancel)
    .run()?;
    // `install` exits non-zero when the tool is already present: what counts is whether it can be found now.
    if resolve_exe().is_some() {
        reporter.success("SqlPackage is ready.");
        return Ok(());
    }
    if r.exit_code == -1 && r.stdout.is_empty() {
        return Err(format!(
            "Could not run 'dotnet' to install SqlPackage ({}). Install the .NET SDK for all users (so 'dotnet' is on PATH), then retry.",
            r.stderr.trim()
        ));
    }
    Err(format!(
        "Automatic SqlPackage install did not succeed: {}. Install the .NET SDK for all users (dotnet in Program Files), then retry.",
        tail(&r.stderr, &r.stdout)
    ))
}

fn connection_string(server: &str, database: &str, user: &str, password: &str) -> String {
    for_server(server, Some(database), user, Some(password), 60).connection_string()
}

// SqlPackage accepts "host,port"; the optional "tcp:" prefix dropped.
fn normalize_server(server: &str) -> String {
    let s = server.trim();
    if s.len() >= 4 && s[..4].eq_ignore_ascii_case("tcp:") { s[4..].to_string() } else { s.to_string() }
}

fn sqlpackage_run<'a>(exe: &'a str, args: &[&str]) -> Run<'a> {
    Run::new(exe, args).env(USE_NLS.0, USE_NLS.1).env(ROLL_FORWARD.0, ROLL_FORWARD.1)
}

fn run_sqlpackage(exe: &Path, args: &[String], cancel: &CancelToken) -> Result<crate::programs::ProcessResult, String> {
    let exe = exe.display().to_string();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    sqlpackage_run(&exe, &args).cancel(cancel).run()
}

/// Exports `source` to `bacpac_path` on this PC.
pub fn export(
    source: &SiteSqlConnection,
    bacpac_path: &Path,
    reporter: &mut dyn Reporter,
    cancel: &CancelToken,
) -> Result<(), String> {
    let exe = resolve_exe().ok_or(INSTALL_HINT)?;
    let server = normalize_server(&source.server);
    let cs = connection_string(&server, &source.database, &source.user, &source.password);
    let args = vec![
        "/Action:Export".to_string(),
        format!("/SourceConnectionString:{cs}"),
        format!("/TargetFile:{}", bacpac_path.display()),
        "/OverwriteFiles:True".to_string(),
    ];
    reporter.info(&format!("Exporting [{}] from {server} (BACPAC)", source.database));
    reporter.info("This can take several minutes for a large database…");
    let mut r = match run_sqlpackage(&exe, &args, cancel) {
        Ok(r) => r,
        Err(cancelled) => {
            let _ = std::fs::remove_file(bacpac_path);
            return Err(cancelled);
        }
    };
    // SqlPackage's own model check rejects views and computed columns it can't resolve (2sxc's old EAV views) that SQL
    // Server itself accepts: exported once more without that check.
    if !r.success() && unresolved_reference(&format!("{}{}", r.stderr, r.stdout)) {
        reporter.info("SqlPackage couldn't check some views or computed columns - exporting again without that check…");
        let mut again = args.clone();
        again.push("/p:VerifyExtraction=False".to_string());
        r = match run_sqlpackage(&exe, &again, cancel) {
            Ok(r) => r,
            Err(cancelled) => {
                let _ = std::fs::remove_file(bacpac_path);
                return Err(cancelled);
            }
        };
        // Unchecked, the .bacpac may hold a view on a table that is gone, which no server will create: left out.
        if r.success() {
            let broken = broken_views(source, cancel)?;
            if !broken.is_empty() {
                if let Err(e) = leave_out_views(bacpac_path, &broken.iter().map(|(v, _)| v.clone()).collect::<Vec<_>>())
                {
                    let _ = std::fs::remove_file(bacpac_path);
                    return Err(format!("The views that don't work couldn't be left out of the BACPAC: {e}"));
                }
                for (view, error) in &broken {
                    reporter.warn(&format!(
                        "Left out view {view}: it doesn't work in the site's database either ({error}). Drop or fix it \
                         there when the site doesn't need it."
                    ));
                }
            }
        }
    }
    if !r.success() {
        let (err, out) = (hide(&r.stderr, &source.password), hide(&r.stdout, &source.password));
        // A partial or zero-byte .bacpac isn't left for a later import to pick.
        let _ = std::fs::remove_file(bacpac_path);
        return Err(format!(
            "BACPAC export failed: {}{}",
            tail(&err, &out),
            unseen_login_hint(&format!("{err}{out}"), &source.user)
        ));
    }
    let size = std::fs::metadata(bacpac_path).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        let _ = std::fs::remove_file(bacpac_path);
        return Err("BACPAC export reported success but produced no usable file.".into());
    }
    reporter.success(&format!("Exported BACPAC ({} MB).", n1(size as f64 / 1024.0 / 1024.0)));
    Ok(())
}

/// Imports a `.bacpac` into `target_server`, creating `database_name` (SqlPackage fails if it exists).
pub fn import(
    target_server: &str,
    sa_user: &str,
    sa_password: &str,
    database_name: &str,
    bacpac_path: &Path,
    reporter: &mut dyn Reporter,
    cancel: &CancelToken,
) -> Result<(), String> {
    let exe = resolve_exe().ok_or(INSTALL_HINT)?;
    let cs = connection_string(target_server, database_name, sa_user, sa_password);
    let args = vec![
        "/Action:Import".to_string(),
        format!("/TargetConnectionString:{cs}"),
        format!("/SourceFile:{}", bacpac_path.display()),
    ];
    reporter.info(&format!("Importing BACPAC into [{database_name}]"));
    reporter.info("This can take several minutes…");
    let mut r = run_sqlpackage(&exe, &args, cancel)?;

    // A partially contained database can only be created with 'contained database authentication' on: switched on,
    // the empty database the failed import left dropped, and the import run once more.
    if !r.success() && needs_contained_authentication(&format!("{}{}", r.stderr, r.stdout)) {
        reporter.info(&format!(
            "The database has users with a password of their own (a contained database) - switching on \
             'contained database authentication' on {target_server}, which SQL Server needs for it"
        ));
        if enable_contained_authentication(target_server, sa_user, sa_password, database_name, cancel).is_ok() {
            r = run_sqlpackage(&exe, &args, cancel)?;
        }
    }
    if !r.success() {
        let (err, out) = (hide(&r.stderr, sa_password), hide(&r.stdout, sa_password));
        let message = import_error(&err, &out);
        return Err(format!("BACPAC import failed: {message}{}", missing_object_hint(&message)));
    }
    reporter.success("BACPAC imported.");
    Ok(())
}

/// `value` as .NET's "N1" writes it in the user's number format: grouped thousands, one decimal.
fn n1(value: f64) -> String {
    let (decimal, group) = dnnm_infrastructure::locale::number_separators().unwrap_or(('.', ','));
    let text = format!("{value:.1}");
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, "0"));
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(group);
        }
        grouped.push(c);
    }
    format!("{grouped}{decimal}{fraction}")
}

/// SQL Server's Msg 12824: the database is (partially) contained and the server has contained database authentication off.
pub fn needs_contained_authentication(output: &str) -> bool {
    output.contains("Msg 12824")
        || output.to_lowercase().contains("'contained database authentication' must be set to 1")
}

/// Switches on 'contained database authentication' and drops the empty database the failed import left - only when it
/// has no table.
fn enable_contained_authentication(
    server: &str,
    user: &str,
    password: &str,
    database: &str,
    cancel: &CancelToken,
) -> Result<(), String> {
    let settings = for_server(server, Some("master"), user, Some(password), 30);
    let database = database.to_string();
    block_on(Some(cancel), async move {
        let mut conn = Conn::open(&settings).await?;
        conn.batch("EXEC sp_configure 'contained database authentication', 1; RECONFIGURE;").await?;
        // The name goes in as a parameter - QUOTENAME builds the statement on the server.
        conn.execute_within(
            "DECLARE @db sysname = @P1; \
             IF DB_ID(@db) IS NOT NULL BEGIN \
               DECLARE @tables int; DECLARE @count nvarchar(max) = N'SELECT @n = COUNT(*) FROM ' + QUOTENAME(@db) + N'.sys.tables'; \
               EXEC sp_executesql @count, N'@n int OUTPUT', @n = @tables OUTPUT; \
               IF @tables = 0 BEGIN DECLARE @sql nvarchar(max) = N'DROP DATABASE ' + QUOTENAME(@db); EXEC (@sql); END \
             END",
            &[database.as_str().into()],
            Duration::from_secs(120),
        )
        .await
        .map(|_| ())
    })
    .map_err(|e| e.message)
}

/// What went wrong in an import: SQL Server's own message (the "Msg …" line) when there is one - the last lines of
/// SqlPackage's output are the script it ran, not why it failed.
pub fn import_error(err: &str, out: &str) -> String {
    let text = if err.trim().is_empty() { out } else { err };
    match text.lines().map(str::trim).find(|l| l.contains("Msg ") && l.contains("Level ")) {
        Some(line) => line[line.find("Msg ").unwrap_or(0)..].to_string(),
        None => tail(err, out),
    }
}

/// What to do about SQL Server's Msg 208 in a view or procedure: it names a table the database no longer has (2sxc's
/// old ToSIC_EAV tables), so the object is broken in the source too and no server will create it.
fn missing_object_hint(message: &str) -> String {
    let after = |key: &str| message.split_once(key).map(|(_, rest)| rest.trim_start());
    let (Some(procedure), Some(name)) = (after("Procedure "), after("Invalid object name '")) else {
        return String::new();
    };
    if !message.starts_with("Msg 208") {
        return String::new();
    }
    let object = procedure.split([',', ' ']).next().unwrap_or_default();
    let table = name.split('\'').next().unwrap_or_default();
    format!(
        " {object} uses {table}, which isn't in the database any more - it fails on the site too. Drop {object} (or \
         fix it) in the site's database, then export again."
    )
}

/// `text` with `password` blanked out - for what goes into a message.
pub fn hide(text: &str, password: &str) -> String {
    if password.is_empty() { text.to_string() } else { text.replace(password, "********") }
}

/// The views of `source` SQL Server can't compile - they name a table or column that isn't there (Msg 208, 207, 4413)
/// - as `[schema].[view]` with the server's message. Read only: each is selected with TOP (0).
fn broken_views(source: &SiteSqlConnection, cancel: &CancelToken) -> Result<Vec<(String, String)>, String> {
    let settings = for_server(&source.server, Some(&source.database), &source.user, Some(&source.password), 30);
    block_on(Some(cancel), async move {
        let mut conn = Conn::open(&settings).await?;
        let rows = conn
            .rows("SELECT QUOTENAME(SCHEMA_NAME(schema_id)) + '.' + QUOTENAME(name) FROM sys.views WHERE is_ms_shipped = 0", &[])
            .await?;
        let mut broken = Vec::new();
        for view in rows.iter().filter_map(|r| values(r).into_iter().next()?.as_text().map(str::to_string)) {
            // The name is QUOTENAME's, so it can't break out of the statement.
            if let Err(e) = conn.rows(&format!("SELECT TOP (0) * FROM {view}"), &[]).await
                && matches!(e.number, Some(207 | 208 | 4413))
            {
                broken.push((view, e.first_line()));
            }
        }
        Ok(broken)
    })
    .map_err(|e| e.message)
}

/// Rewrites the .bacpac at `path` without the views `views` (`[schema].[view]`): their elements taken out of model.xml
/// and its SHA-256 in Origin.xml made to match, which SqlPackage checks on import. Other entries are copied unchanged.
fn leave_out_views(path: &Path, views: &[String]) -> Result<(), String> {
    use std::io::{Read, Write};
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut read = |name: &str| -> Result<String, String> {
        let mut text = String::new();
        archive
            .by_name(name)
            .map_err(|e| format!("{name}: {e}"))?
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Ok(text)
    };
    let model = without_views(&read("model.xml")?, views);
    let origin = with_model_checksum(&read("Origin.xml")?, &model)?;

    let temp = path.with_extension("bacpac.tmp");
    let result = (|| -> Result<(), String> {
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&temp).map_err(|e| e.to_string())?);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for i in 0..archive.len() {
            let entry = archive.by_index_raw(i).map_err(|e| e.to_string())?;
            let name = entry.name().map_err(|e| e.to_string())?.to_string();
            match name.as_str() {
                "model.xml" | "Origin.xml" => {
                    let text = if name == "model.xml" { &model } else { &origin };
                    drop(entry);
                    writer.start_file(name, options).map_err(|e| e.to_string())?;
                    writer.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
                }
                _ => writer.raw_copy_file(entry).map_err(|e| e.to_string())?,
            }
        }
        writer.finish().map_err(|e| e.to_string())?;
        Ok(())
    })();
    drop(archive);
    match result.and_then(|()| std::fs::rename(&temp, path).map_err(|e| e.to_string())) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&temp);
            Err(e)
        }
    }
}

/// `model` without the top-level `<Element Type="SqlView" Name="…">` of each view in `views`, nested elements and all.
fn without_views(model: &str, views: &[String]) -> String {
    let mut text = model.to_string();
    for view in views {
        let open = format!("<Element Type=\"SqlView\" Name=\"{view}\">");
        let Some(start) = text.find(&open) else { continue };
        let Some(end) = element_end(&text, start) else { continue };
        // The line it stood on goes too: from the indentation before it to the line break after it.
        let line_start = text[..start].rfind('\n').map_or(start, |i| i + 1);
        let line_end = text[end..].find('\n').map_or(end, |i| end + i + 1);
        let (from, to) = if text[line_start..start].trim().is_empty() { (line_start, line_end) } else { (start, end) };
        text.replace_range(from..to, "");
    }
    text
}

/// Where the element opened at `start` ends (after its `</Element>`), counting nested elements and skipping CDATA (a
/// view's SQL).
fn element_end(text: &str, start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = start;
    while i < text.len() {
        let rest = &text[i..];
        if rest.starts_with("<![CDATA[") {
            i += rest.find("]]>")? + 3;
        } else if rest.starts_with("</Element>") {
            depth -= 1;
            i += "</Element>".len();
            if depth == 0 {
                return Some(i);
            }
        } else if rest.starts_with("<Element") {
            let close = rest.find('>')?;
            if !rest[..close].ends_with('/') {
                depth += 1;
            }
            i += close + 1;
        } else {
            i += rest[1..].find('<').map_or(rest.len(), |n| n + 1);
        }
    }
    None
}

/// `origin` (Origin.xml) with model.xml's checksum set to `model`'s SHA-256, in upper-case hex as SqlPackage writes it.
fn with_model_checksum(origin: &str, model: &str) -> Result<String, String> {
    use sha2::Digest;
    let tag = "<Checksum Uri=\"/model.xml\">";
    let start = origin.find(tag).ok_or("Origin.xml has no checksum of model.xml")? + tag.len();
    let end = start + origin[start..].find('<').ok_or("Origin.xml's checksum isn't closed")?;
    let hash: String = sha2::Sha256::digest(model.as_bytes()).iter().map(|b| format!("{b:02X}")).collect();
    Ok(format!("{}{hash}{}", &origin[..start], &origin[end..]))
}

/// SQL71501 on an object's reference to another (not a user's to a login, which the export can't do without).
fn unresolved_reference(output: &str) -> bool {
    let lower = output.to_lowercase();
    output.contains("SQL71501")
        && lower.contains("unresolved reference to an object")
        && !lower.contains("reference to login")
}

/// What to do when SqlPackage met a user whose login the exporting one can't see (SQL71501).
fn unseen_login_hint(output: &str, user: &str) -> String {
    if output.contains("SQL71501") && output.to_lowercase().contains("reference to login") {
        format!(
            " The database has a user whose login {} can't see - export it signed in as a sysadmin (or a login with \
             VIEW ANY DEFINITION), or drop that user if the site doesn't use it.",
            if user.is_empty() { "your Windows account" } else { user }
        )
    } else {
        String::new()
    }
}

fn tail(err: &str, out: &str) -> String {
    let text = if err.trim().is_empty() { out } else { err };
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() { "(no output)".into() } else { lines[lines.len().saturating_sub(3)..].join(" | ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlpackage_starts_with_only_a_newer_dotnet_installed() {
        let run = sqlpackage_run("sqlpackage.exe", &["/Version"]);
        assert!(run.env.contains(&("DOTNET_ROLL_FORWARD".into(), "Major".into())));
        assert!(run.env.contains(&("DOTNET_SYSTEM_GLOBALIZATION_USENLS".into(), "true".into())));
    }

    // As SqlPackage 170 wrote it, importing a .bacpac of an Azure SQL database into the local SQL container.
    const CONTAINED_OUTPUT: &str = "*** Error importing database:Could not import package.\r\n\
        Error SQL72014: Core Microsoft SqlClient Data Provider: Msg 12824, Level 16, State 1, Line 5 The sp_configure value \
        'contained database authentication' must be set to 1 in order to alter a contained database.  You may need to use \
        RECONFIGURE to set the value_in_use.\r\n\
        Error SQL72045: Script execution error.  The executed script:\r\n\
        IF EXISTS (SELECT 1\r\n           FROM   [master].[dbo].[sysdatabases]\r\n           WHERE  [name] = N'$(DatabaseName)')\r\n\
            BEGIN\r\n        ALTER DATABASE [$(DatabaseName)]\r\n            SET CONTAINMENT = PARTIAL \r\n\
                    WITH ROLLBACK IMMEDIATE;\r\n    END\r\n";

    #[test]
    fn a_contained_database_is_recognised() {
        assert!(needs_contained_authentication(CONTAINED_OUTPUT));
        assert!(!needs_contained_authentication(
            "Error SQL72014: Core Microsoft SqlClient Data Provider: Msg 1801, Level 16, State 3, Line 1 Database 'shop' already exists."
        ));
    }

    #[test]
    fn the_message_is_sql_servers_error_not_the_scripts_last_lines() {
        let message = import_error(CONTAINED_OUTPUT, "");
        assert!(message.starts_with("Msg 12824, Level 16"), "{message}");
        assert!(message.contains("'contained database authentication' must be set to 1"));
        assert!(!message.contains("ROLLBACK"));
    }

    #[test]
    fn without_a_sql_server_error_the_last_lines_are_the_message() {
        assert_eq!(import_error("", "zero\nfirst\nsecond\nthird\n"), "first | second | third");
        assert_eq!(tail("", ""), "(no output)");
    }

    #[test]
    fn the_password_never_goes_into_a_message() {
        assert_eq!(hide("Login failed: pw=S3cret! for sa", "S3cret!"), "Login failed: pw=******** for sa");
        assert_eq!(hide("x", ""), "x");
    }

    #[test]
    fn an_unseen_login_says_what_to_do() {
        let output = "Error SQL71501: User: [web] has an unresolved reference to Login [web].";
        assert!(unseen_login_hint(output, "").contains("your Windows account can't see"));
        assert_eq!(unseen_login_hint("other", "sa"), "");
    }

    #[test]
    fn an_unresolved_view_reference_is_exported_again_but_a_missing_login_is_not() {
        let view = "Error SQL71501: Error validating element [dbo].[News]: View: [dbo].[News] contains an unresolved \
                    reference to an object. Either the object does not exist or the reference is ambiguous";
        assert!(unresolved_reference(view));
        assert!(!unresolved_reference("Error SQL71501: User: [web] has an unresolved reference to Login [web]."));
        assert!(!unresolved_reference("Error SQL72014: something else"));
    }

    #[test]
    fn a_broken_view_is_taken_out_of_the_model_with_what_it_holds() {
        let model = "<Model>\r\n\t\t<Element Type=\"SqlTable\" Name=\"[dbo].[A]\" />\r\n\
            \t\t<Element Type=\"SqlView\" Name=\"[dbo].[News]\">\r\n\
            \t\t\t<Property Name=\"QueryScript\"><Value><![CDATA[SELECT '</Element>' FROM x]]></Value></Property>\r\n\
            \t\t\t<Element Type=\"SqlComputedColumn\" Name=\"[dbo].[News].[Id]\">\r\n\
            \t\t\t\t<Element Type=\"SqlComputedColumn\" Name=\"[dbo].[News].[CTE1].[Id]\" />\r\n\
            \t\t\t</Element>\r\n\
            \t\t</Element>\r\n\
            \t\t<Element Type=\"SqlView\" Name=\"[dbo].[Kept]\">\r\n\t\t</Element>\r\n</Model>";
        assert_eq!(
            without_views(model, &["[dbo].[News]".into(), "[dbo].[Missing]".into()]),
            "<Model>\r\n\t\t<Element Type=\"SqlTable\" Name=\"[dbo].[A]\" />\r\n\
             \t\t<Element Type=\"SqlView\" Name=\"[dbo].[Kept]\">\r\n\t\t</Element>\r\n</Model>"
        );
    }

    #[test]
    fn the_models_checksum_is_its_sha256_in_upper_case() {
        let origin = "<Checksums>\r\n<Checksum Uri=\"/model.xml\">00</Checksum>\r\n</Checksums>";
        assert_eq!(
            with_model_checksum(origin, "abc").unwrap(),
            "<Checksums>\r\n<Checksum Uri=\"/model.xml\">\
             BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD</Checksum>\r\n</Checksums>"
        );
        assert!(with_model_checksum("<Origin />", "abc").is_err());
    }

    #[test]
    fn a_view_on_a_table_that_is_gone_says_to_drop_it() {
        let message = "Msg 208, Level 16, State 1, Procedure BondNedPhoTwoSxcNews, Line 11 Invalid object name 'dbo.ToSIC_EAV_Values'.";
        assert_eq!(
            missing_object_hint(message),
            " BondNedPhoTwoSxcNews uses dbo.ToSIC_EAV_Values, which isn't in the database any more - it fails on the site \
             too. Drop BondNedPhoTwoSxcNews (or fix it) in the site's database, then export again."
        );
        assert_eq!(missing_object_hint("Msg 1801, Level 16, State 3, Line 1 Database 'shop' already exists."), "");
    }

    #[test]
    fn sizes_are_written_with_one_decimal() {
        let (decimal, group) = dnnm_infrastructure::locale::number_separators().unwrap_or(('.', ','));
        assert_eq!(n1(1234.56), format!("1{group}234{decimal}6"));
        assert_eq!(n1(0.04), format!("0{decimal}0"));
    }

    #[test]
    fn the_server_is_given_without_tcp() {
        assert_eq!(normalize_server(" tcp:db.example.com,1433 "), "db.example.com,1433");
        let cs = connection_string("localhost,1433", "shop", "sa", "p;w");
        assert!(cs.starts_with("Data Source=127.0.0.1,1433;Encrypt=True;Trust Server Certificate=True;Connect Timeout=60;Initial Catalog=shop;"));
        assert!(cs.ends_with("Password=\"p;w\""));
    }
}
