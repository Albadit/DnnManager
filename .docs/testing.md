# Testing

How DNN Manager is tested. What was tried in the running app, and what wasn't, is in the [test matrix](test-matrix.md).

## Automated tests

```powershell
cargo test --workspace        # 1044 tests (12 ignored), a few seconds once built
cargo clippy --workspace --all-targets
```

None needs IIS, SQL Server, Docker or administrator rights. Tests that write use a temporary folder, never your
`dnnmanager.db`, the hosts file, the Credential Manager or a scheduled task. The ignored ones need a real service and
are run by hand.

| Crate | Tests | What they hold |
|---|---|---|
| `dnnm-application` | 245 | The use cases against stand-in traits: their steps in order, messages word for word, undo last-first on a failure or a cancel, Keep, the questions they ask; settings rows and defaults; row texts; Source Control against an in-memory project and server that loses its connection, refuses a path or changes behind the comparison; 20 000 files compared within a time limit |
| `dnnm-dialogs` | 123 | The dialogs' and pages' rules as pure functions: settings validation and categories, shortcuts (each OS's text, macOS's ⌘ defaults), the upgrade path file, the setup page's checks, Source Control's list and environment form, Markdown, the guide and tour stops, release notes between versions |
| `dnnm-dnn` | 109 (2 ignored) | DNN packages and releases, the installer's web.config edits, upgrade path and plan |
| `dnnm-system` | 81 (1 ignored) | Hosts file, ACLs, secrets (AES-256-GCM with stand-in keys, reading old DPAPI values), sign-in task arguments, updates and the update helper's plan, single instance |
| `dnnm-sql` | 77 (3 ignored) | Connection strings, LocalDB, SQL texts, docker-compose, the provisioner's checks; with `DNNM_SQL_ALIAS_TEST` set, portal aliases on a real SQL Server (below) |
| `dnnm-wiring` | 83 (1 ignored) | The real adapters in temporary folders: zip round trips, web.config rewrites, backups and their clean-up, setup drafts, clean-up of the app's data; sites on oxiis against a stand-in Docker; `architecture.rs`: each crate uses only the layers below it; with `DNNM_REAL_IIS` set, every project operation on real IIS and SQL Server (below) |
| `dnnm-infrastructure` | 95 | appcmd's XML and errors, web.config, which program may be started (`machine_path.rs`) and who may change it (`trust.rs`), SQL Server addresses, `dnnmanager.db` (its schema, changed rows only), Source Control's folder scan, writes and tables, Windows calls, the status bar's memory / processor / disk (read for real on the OS the tests run on) |
| `dnnm-logs` | 45 (1 ignored) | Log catalogs, the daily file, the run log, Find |
| `dnnm-terminal` | 36 | Shell discovery, the VT screen, each OS's copy and paste keys |
| `dnnm-ui` | 48 | Text field editing for each OS (words, undo, IME, selection) and its key tables, how each OS writes a shortcut, icons, tips, selects; focus, layers and scrolling in GPUI's test window |
| `dnnm-keepwarm` | 26 | Ping rules and intervals, statuses |
| `dnnm-openwith` | 27 (3 ignored) | Editors and SSMS found, the menu's entries, the clipboard secret |
| `dnnm-diagnostics` | 23 | The Details tabs and the health checks |
| `dnnm-domain` | 5 | Project name rules |
| `dnnm-tray` | 5 (1 ignored) | The icon's image and tooltip; the ignored one adds and removes a real icon |
| `dnnmanager` | 8 | Column keys and defaults, the table's rows keeping their place, the palette's ranking, the search box beside the title bar's buttons |
| `dnnm-remote` | 8 | SFTP: an untrusted server is never signed in to; FTP listings in both forms; the TLS settings; with `DNNM_SFTP_TEST` / `DNNM_FTP_TEST` / `DNNM_FTPS_READONLY` set, real servers end to end (below) |

Source Control against real servers - these tests pass without doing anything unless `DNNM_SFTP_TEST` or
`DNNM_FTP_TEST` names one. With Docker (in Git Bash, set `MSYS_NO_PATHCONV=1` first, or it rewrites `/home/tester`):

```powershell
docker run -d --name dnnm-sftp-test -p 127.0.0.1:2222:22 atmoz/sftp tester:secret:::upload
docker run -d --name dnnm-ftp-test -p 127.0.0.1:2121:21 -p 127.0.0.1:30000-30009:30000-30009 -e PUBLICHOST=127.0.0.1 -e FTP_USER_NAME=tester -e FTP_USER_PASS=secret -e FTP_USER_HOME=/home/tester stilliard/pure-ftpd
$env:DNNM_SFTP_TEST = "127.0.0.1:2222:tester:secret:/upload"; $env:DNNM_FTP_TEST = "127.0.0.1:2121:tester:secret:/"
cargo test -p dnnm-remote -- --test-threads=1
docker rm -f dnnm-sftp-test dnnm-ftp-test
```

A Docker FTPS server's self-signed certificate is (rightly) refused, so FTPS is checked against a real site, read
only: `live_read_only.rs` signs in, compares the whole folder with an empty project, reads a file's facts, previews
and downloads five small files, compares again, shows the cached comparison and reads both copies for the diff -
nothing on the server is changed. For an Azure App Service, with the FTPS details from its publish profile:

```powershell
$env:DNNM_FTPS_READONLY = 'waws-prod-xx-000.ftp.azurewebsites.windows.net:21:app\$app:<password>:/site/wwwroot'
cargo test -p dnnm-remote --test live_read_only -- --nocapture
```

`real_server.rs` streams, replaces and removes a file and checks a wrong host key is refused; `source_control_end_to_end.rs`
runs compare → upload → change on each side and both → diff → upload, download, keep the server's side → delete on
the server, through the real SFTP client, project folder and tables.

Portal aliases on a real SQL Server - `crates/sql/tests/portal_aliases.rs` brings a six-portal live site here (each
portal's local address, the live ones kept and the primary noted), clones it to another address and exports it for
the live server again (local aliases out, the live primary ones back). It works in a database of its own in a
throwaway container - never DNN Manager's:

```powershell
docker run -d --name dnnm-alias-test -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD='Test_12345!' -p 127.0.0.1:14339:1433 mcr.microsoft.com/mssql/server:2022-latest
$env:DNNM_SQL_ALIAS_TEST = 'dnnm-alias-test:14339:Test_12345!'
cargo test -p dnnm-sql --test portal_aliases -- --nocapture
docker rm -f dnnm-alias-test
```

## Real IIS and SQL Server

`crates/wiring/tests/real_iis.rs` does to throwaway projects what the app does to real ones: DNN installed, edited,
backed up, restored, cloned, exported, imported, renamed, cancelled half-way, upgraded and removed. It changes this
PC's IIS, but only sites and app pools named `zz-dnnm-…`, and at the end checks that the other sites are as they were.
It needs administrator rights, the internet and about 35 minutes, and stops after a DNN installation that fails,
printing DNN's own logs. In a PowerShell started as administrator, with a copy of `applicationHost.config` kept first:

```powershell
docker run -d --name zz-dnnm-sql -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD='Test_12345!' -p 127.0.0.1:14339:1433 mcr.microsoft.com/mssql/server:2022-latest
$env:DNNM_REAL_IIS = 'zz-dnnm-sql:14339:Test_12345!'
$env:DNNMANAGER_GPUI_FIXTURE = 'none'          # settings, passwords and backups of its own, not yours
$env:DNNMANAGER_GPUI_DATA = 'C:\zz-dnnm-e2e'    # its database, projects and backups
cargo test -p dnnm-wiring --test real_iis -- --nocapture
docker rm -f zz-dnnm-sql
```

Set up docker-compose isn't part of it: its Compose project is always `dnn-mssql`, so it could replace the container
your own sites use. What came of the last run is in [test-matrix.md](test-matrix.md).

## Real oxiis

`crates/wiring/tests/real_oxiis.rs` creates a site on oxiis with DNN installed, opens it, stops, starts and restarts it,
reads its logs, cancels a second set-up half-way and removes everything. It needs Docker Desktop, the `oxiis` image
([user guide](user-guide.md#sites-on-oxiis-experimental)) and the internet, but not administrator rights: IIS is a
stand-in. It touches only containers and volumes named `dnnmanager-oxiis-zz-dnnm-…`:

```powershell
docker run -d --name zz-dnnm-sql -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD='Test_12345!' -p 127.0.0.1:14339:1433 mcr.microsoft.com/mssql/server:2022-latest
$env:DNNM_REAL_OXIIS = 'zz-dnnm-sql:14339:Test_12345!'
$env:DNNMANAGER_GPUI_FIXTURE = 'none'
$env:DNNMANAGER_GPUI_DATA = 'C:\zz-dnnm-e2e'
cargo test -p dnnm-wiring --test real_oxiis -- --nocapture
docker rm -f zz-dnnm-sql
```

## The stand-in IIS

Reading IIS needs administrator rights, so the UI is checked against a stand-in IIS
([`iis_fixture.rs`](../crates/infrastructure/src/iis_fixture.rs)): `DNNMANAGER_GPUI_FIXTURE` names a file
of appcmd's site XML, the app shows those sites, and Start / Stop change only its in-memory copy - taking two seconds each, as a real IIS does, so the Output's Running state (the spinner, the clock) can be seen. Point the sites'
`physicalPath` at real DNN folders and the DNN version and database come from them - the folders are only read.

```xml
<appcmd>
  <SITE SITE.NAME="dnn10" SITE.ID="2" state="Started"><site name="dnn10" id="2">
    <bindings><binding protocol="http" bindingInformation="*:80:dnn10.dnndev.me" /></bindings>
    <application path="/" applicationPool="dnn10"><virtualDirectory path="/" physicalPath="C:\DNN\dnn10" /></application>
  </site></SITE>
</appcmd>
```

```powershell
$env:DNNMANAGER_GPUI_FIXTURE = "C:\path\to\sites.xml"
$env:DNNMANAGER_GPUI_DATA = "C:\path\to\an\empty\folder"
.\target\debug\DnnManager.exe
```

The stand-in refuses every operation that changes something (Remove, Clone, Upgrade, Troubleshoot's clean-up…) with
a toast, and doesn't add the tray icon, delete expired backups or write the onboarding state at the start. Passwords
and the sign-in task are kept in memory. Set `DNNMANAGER_GPUI_DATA` to an empty folder as well: without it the
stand-in uses the real `dnnmanager.db`, and a theme or setting changed there is changed for you.

## Packages and other systems

- The .msi was built on this PC with cargo-packager (see [releasing.md](releasing.md#a-build-on-this-pc)); the
  .dmg and .deb are built only by the release workflow.
- macOS and Linux: the workspace is type-checked for Linux and (without GPUI) macOS on Windows; CI builds and tests
  it there. The app hasn't been started on either system by hand.

## GPUI tests

`dnnm-ui` tests focus, layers and scrolling in GPUI's own test window (`#[gpui::test]`, `gpui`'s `test-support` as a
dev-dependency) - no screen needed. That window paints no frames by itself: a test calls what `on_next_frame` would.
How things look, and Windows' own parts (title bar, tray, file dialogs), can only be judged in the running app.

## Known vulnerabilities

Run `cargo audit` (`cargo install cargo-audit`) now and then; CI doesn't. On 24 December 2026 `Cargo.lock` was compared
with the same [RustSec database](https://rustsec.org) by a script: none left that an update fixes; four "unsound" notices (`git2` through GPUI, `rand` 0.7 through tiberius) and nineteen
"unmaintained" ones, nearly all in GPUI's dependencies, wait for those libraries.
