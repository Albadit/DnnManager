# Architecture

How DNN Manager is built: its crates, how the window stays current, how IIS and SQL Server are reached, the data it
keeps, and the decisions behind them. Setting up and the coding rules: [development.md](development.md).

## Five layers

DNN Manager follows the Common Ground layers, taken as responsibilities, not as machines: it is one desktop program,
so a layer is a set of crates and a contract is a Rust trait or a function - no services over a network, no message
bus, no API gateway. Each piece of data has one owner, the rules can be tested without a window or a system, and the
window can change without touching either.

| Layer | Crates | What belongs there | What doesn't |
|---|---|---|---|
| **Interaction** | `dnnmanager` (`crates/app`), `dnnm-dialogs`, `dnnm-ui`, `dnnm-terminal`, `dnnm-tray` | GPUI views, controls, keyboard, what is shown and asked | Files, SQL, processes, network; rules about projects |
| **Process** | `dnnm-application` | The use cases with their steps, questions and undo; the settings' model; the traits everything below keeps (`IisManager`, `StateStore`, `SecretStore`, `RemoteFs`, …) | GPUI, Windows, SQL Server, `dnnmanager.db` |
| **Integration** | `dnnm-wiring`, `dnnm-remote` | Each use case joined to its real adapters; one entry point per task for the window; SFTP and FTP | Rules, texts the user reads about a rule |
| **Services** | `dnnm-sql`, `dnnm-dnn`, `dnnm-system`, `dnnm-keepwarm`, `dnnm-logs`, `dnnm-openwith`, `dnnm-diagnostics` | One subsystem each, usable alone | Each other (one exception below), the window |
| **Data** | `dnnm-domain`, `dnnm-infrastructure` | The records and their rules; `dnnmanager.db`, web.config, SQL Server addresses, IIS's configuration, paths | Everything above |

```mermaid
flowchart TD
    subgraph Interaction
        A["dnnmanager<br/>window, Projects page, store"]
        G["dnnm-dialogs<br/>dialogs and pages"]
        U["dnnm-ui, dnnm-terminal, dnnm-tray"]
    end
    subgraph Integration
        W["dnnm-wiring<br/>Services: use cases with their real adapters"]
        R["dnnm-remote<br/>SFTP, FTP"]
    end
    subgraph Process
        B["dnnm-application<br/>use cases, operation and undo, traits, settings"]
    end
    subgraph Services
        S["sql, dnn, system, keepwarm,<br/>logs, openwith, diagnostics"]
    end
    subgraph Data
        I["dnnm-infrastructure<br/>dnnmanager.db, web.config, IIS"]
        D["dnnm-domain<br/>records and rules"]
    end
    A --> G --> U
    A --> W
    G --> W
    W --> R
    W --> B
    W --> S
    W --> I
    S --> B
    S --> I
    R --> B
    I --> B
    B --> D
```

An arrow is "may use". The services and the data adapters point **at** the process layer because they keep its
traits; it knows none of them. So the use cases are tested with stand-ins, and the window reaches the system only
through `wiring::<name>(&services, …)`.

The compiler keeps a crate from using what its `Cargo.toml` doesn't list;
[`crates/wiring/tests/architecture.rs`](../crates/wiring/tests/architecture.rs) keeps the `Cargo.toml`s to the table.
It fails when a crate gets a dependency that isn't in its list, when a crate of the window lists a library of the
lower layers (`rusqlite`, `tiberius`, `ureq`, `russh`, `suppaftp`, `windows`), and when its source opens a file, starts
a program or a socket. A new dependency between crates is a decision: change the list there and say why here.

| Exception | Why |
|---|---|
| `dnnm-openwith` uses `dnnm-sql` and `dnnm-system` | SSMS opens with a site's connection, and an editor is started only from a folder that only administrators can change |
| `dnnm-terminal` uses `dnnm-infrastructure` | An Administrator terminal starts a shell only from the computer's PATH (`machine_path.rs`) and only when the trust check (`trust.rs`) says nobody but administrators can change it; a copy of either in the terminal could fall behind |
| `dnnm-ui` uses `dnnm-application` | The theme and the density are settings; their types are the settings model's |

How a use case, its wiring and its dialog are laid out: [development.md](development.md#where-code-goes).

### How the layers talk

- **Window → system**: the window calls a `dnnm-wiring` function on the background executor (a read) or as an
  operation on a thread of its own (a change). Never on the UI thread: everything in `dnnm-wiring` may block.
- **System → window**: an operation's lines, facts and questions are streamed to `Store`; views observe `Store` or
  subscribe to a dialog's events. A view never holds another view's state.
- **Errors** are finished sentences (`Result<_, String>`) by the time they leave the wiring: what went wrong and,
  where there is one, what to do. The window shows them as they are.
- **Secrets** go through the `SecretStore` trait in `Services`; the stand-in IIS has one in memory.

### Where in the window

| Where | What |
|---|---|
| `crates/app/src/main.rs` | Elevation, restart hand-over (`--after`), single instance, number format, the store, the theme, the key bindings, the window |
| `crates/app/src/workspace.rs` | The window: title bar, activity bar, side bars, page card, bottom panel, status bar, toasts, dialog host, IIS confirmation |
| `crates/app/src/workspace/` | `commands.rs` (the 78 palette commands), `actions.rs` (a project's edits: dialog, then operation), `modals.rs` (Settings and Troubleshoot over the page), `help.rs` (Help menu, guide, tour, What's new, at the start), `shortcuts.rs` (keyboard shortcuts from the settings), `updates.rs` (Check for Updates), `background.rs` (tray icon, hiding, quitting) |
| `crates/app/src/store.rs` | The live state reads, operations, Output runs, questions, toasts, settings saves |
| `crates/app/src/runner.rs` | An operation on its own thread: lines, facts and questions streamed to the store, Cancel and Stop undoing |
| `crates/app/src/pages/` | `projects.rs` (the table and its menu), `project_view.rs` (Details), `columns.rs` |
| `crates/dialogs/src/` | One file per dialog and page (`setup_page.rs`, `settings_page.rs`, `troubleshoot_page.rs`, `guide.rs`, `tour.rs`, `source_control_page.rs`, …) |
| `crates/ui/src/` | `theme.rs` (the design tokens - [design-system.md](design-system.md)), controls, `menu.rs`, `dialog.rs`, `text_input.rs` (the text field and its keys) on `text_edit.rs` (its editing, without GPUI), `keys.rs` (each OS's keys and how it writes a shortcut) |

## How the window stays current

`Store` is one GPUI entity; every view observes it and re-renders when it changes.

```mermaid
sequenceDiagram
    participant Timer as Store task (async)
    participant Pool as Background executor
    participant IIS as appcmd.exe / sc.exe
    participant Disk as Site folders
    participant Views as Workspace, ProjectsPage
    loop every 5 s on the Projects page, 30 s elsewhere
        Timer->>Pool: read_snapshot
        Pool->>IIS: list site /config /xml, list apppool, list wp, sc query W3SVC
        Pool->>Disk: bin\DotNetNuke.dll version, web.config SiteSqlServer
        Pool-->>Timer: projects (DNN sites only) + IIS state
        Timer->>Views: notify
    end
```

- The status bar's figures are read every 2 s, folder sizes every 60 s and only while the Size column shows.
- Nothing that touches a process, the disk or IIS runs on the UI thread: it runs on GPUI's background executor.
- A read that fails keeps what is shown and sets `Connection::Reconnecting(reason)` - the "Reconnecting…" mark.
- An operation (`Store::run_operation`, `run_changing`, `run_then`) runs on a thread of its own (`runner.rs`). A
  second one while one runs is refused with a toast; its lines go to the Output panel; its questions
  become the window's dialog while the thread waits; a failure or a cancel runs its undo, last step first. A failure
  becomes an error toast with **Show output** (and a Windows notification while the window is hidden), and the
  projects are read again right after.

## IIS

DNN Manager reaches IIS through IIS's own command line, `%windir%\System32\inetsrv\appcmd.exe`, with its `/xml`
output parsed by `roxmltree` - IIS's managed API (Microsoft.Web.Administration) is .NET-only:

| Need | Command |
|---|---|
| Sites, bindings, root app pool, physical path | `appcmd list site /config /xml` |
| App pool states | `appcmd list apppool /xml` |
| Worker process IDs | `appcmd list wp /xml` |
| Start / stop a site (Start starts its pool too) | `appcmd start apppool`, `appcmd start site`, `appcmd stop site` |
| Restart | stop, `appcmd recycle apppool`, start |
| IIS itself | `sc query W3SVC` (state by its number, the same in every language); `iisreset /start`, `/stop`, `/restart` |

Programs are started only from System32, with argument lists (never a shell or a command line built from strings),
without a window and with a time limit (`process::run`): DNN Manager runs elevated, so nothing it starts may be
replaceable by a non-administrator. Reading IIS's configuration needs administrator rights;
appcmd's refusal (exit code 5) is turned into "IIS's configuration can only be read with administrator rights".

## oxiis (experimental)

A new project can go to oxiis instead of IIS: one Docker container per site, its files and request logs in one volume.
`dnnm-wiring/src/oxiis.rs` holds all of it, and calls the `docker` command line as the SQL container's code does.

```mermaid
flowchart LR
    U["use cases, store"] -- IisManager --> S["SiteServers"]
    S -- "sites on IIS" --> A["AppcmdIis: appcmd"]
    S -- "sites on oxiis" --> D["docker: one container and volume per site"]
```

- **`SiteServers` is an `IisManager`** that joins both servers' sites into one list, so the use cases and the window
  need no second code path for Start, Stop, Restart, Remove and the logs.
- **The folder says which server** (`application/src/web_server.rs`): an oxiis site's is
  `\\wsl.localhost\docker-desktop\…\volumes\dnnmanager-oxiis-<site>\_data\site`. The labels `dnnmanager.site`, `.host`
  and `.port` on the container are the only record of it - nothing in `dnnmanager.db`, no schema change.
- **What oxiis sites can't do yet** is refused in the wiring (`needs_iis`), and off in the window with the reason.
- **The list of containers is read in the background**, every 4 s while there are oxiis sites and every 60 s while there
  are none: the window never waits for Docker.
- **SQL Server on this PC** is `host.docker.internal,<port>` in the site's web.config; reading a web.config turns that
  into `127.0.0.1,<port>`, because Windows resolves the name to its network address.
- **What Windows writes in the volume belongs to root**, so before an install, a start and a restart a throwaway
  container without a network gives the files to the application pool's account (2000:2000).
- **The image is never pulled** (`--pull never`): it isn't published, and anyone could publish one of that name. Ports
  are published on 127.0.0.1 only.

## Platforms

DNN Manager's job - IIS - exists only on Windows. The workspace builds on Windows, macOS and Linux (CI checks all
three, and a release packages all three): code that calls Windows APIs is behind `cfg(windows)`, and its other side
says the feature needs Windows. On macOS and Linux the window opens, the Projects page says IIS isn't available on
that system, and what doesn't depend on Windows (settings, release lists, a SQL Server check with a SQL login) works.

## Source Control

Comparing a project with a server and sending files over SFTP, split as the layers are:

| Where | What |
|---|---|
| `dnnm-application/src/source_control/` | `model.rs` (environments and their protocol, a file's facts, the record of its last sync, the changes), `paths.rs` (ignore and protect rules, mappings), `classify.rs` (each file's change from both sides and its record), `diff.rs` (the side-by-side and inline line diff with `similar`, merge markers), `highlight.rs` (syntax colours: a small tokenizer per kind of file), `plan.rs` (the deployment preview), `sync.rs` (the use cases `scan`, `cached`, `reclassify_local`, `transfer`, `start_merge`, `read_both`, and the traits `LocalFiles`, `Remote`/`RemoteFs`, `SyncState`) |
| `dnnm-remote` | `sftp.rs`: `russh` / `russh-sftp` - host key checked by its SHA-256 fingerprint, password or key file. `ftp.rs`: `suppaftp` - FTPS (explicit TLS through the system's TLS: Schannel, Secure Transport, OpenSSL built in on Linux - not rustls, which lacks the TLS 1.2 CBC suites Azure App Service's FTPS offers; certificate and name checked against the system's roots) and plain FTP; MLSD, else LIST; a listing whose connection is dropped (Azure drops it after a few hundred commands) signs in again and is repeated, up to 3 times. SFTP lists 8 folders at once over its one session; files are sent one at a time, so a server never gets more than one transfer from DNN Manager. Files in 64 KB chunks, uploads under a temporary name renamed over the old file |
| `dnnm-infrastructure/src/source_control.rs` | The project's folder (`ProjectFiles`: scan without ignored folders or links, SHA-256, all-or-nothing writes), its watch (`notify`: ReadDirectoryChangesW, FSEvents, inotify) and the tables (`SourceControlStore`) |
| `dnnm-wiring/src/source_control.rs` | The real adapters; passwords from `dnnm_system::secrets`; backups in `backups\<project>\server` |
| `dnnm-dialogs` | `source_control_page.rs` (the page), `source_control_list.rs` (its sections, folder trees and DNN parts, without GPUI), `source_control_environment.rs` (the environment dialog), `source_control_preview.rs` (the deployment preview) |
| `crates/app/src/workspace/source_control.rs` | The page in the window; comparing and sending run as operations (`Store::run_remote`, which the stand-in IIS doesn't refuse) |

```mermaid
flowchart LR
    P[Page] -- Scan / Transfer --> O[Operation]
    O --> S[sync::scan / transfer]
    S --> L[ProjectFiles]
    S --> R[Sftp]
    S --> T[(sc_records, sc_history)]
    S -- before replacing --> B[backups/project/server]
```

A file's change comes from both sides and the record of its last sync (`sc_records`): without a record, a file only
on the server is **R** and never a deletion; with one, a file gone here whose server copy is unchanged is **D**. Both
sides changed is a conflict, never sent without a choice. `transfer` checks each file again right before it sends
it, asks before replacing or deleting server files (protected ones apart), backs the server's copy up, retries a lost
connection, and writes the record only once the file is whole. A server's key is trusted after a question, before a
password is sent, and stored in `sc_environments`; a different key is refused. FTPS needs no question (its
certificate is checked at every connection); plain FTP is used only after a warning the user accepted.

Every transfer is shown first as a preview (`plan::preview`: each file's step, bytes, protection, and what is left
alone); confirmed, `transfer` runs with `previewed` and asks nothing more - it still checks each file again right
before sending it. A comparison saves the server's listing (`sc_listing`, `sc_listed`), and each transfer keeps it
up file by file, so `cached` shows the last comparison when the page opens without connecting.

While the page is open the project's folder is watched; once it has been quiet for 0.8 s, `reclassify_local`
compares the project read anew with the server side of the last comparison - no connection. A conflict merged by
hand (`start_merge`) is the project's file with git's markers around each difference; `transfer` refuses to upload a
text file that still has them.

## Shared data

DNN Manager keeps its data in `Documents\DnnManager\dnnmanager.db` (`app_db.rs`), the same file and schema as
the earlier C# (WPF) versions, so an installation keeps its settings:

- Settings stay rows of `settings` with the same keys (`appearance.theme`, `appearance.projectColumns[0]`…).
  `Settings` keeps every row, also the ones this build doesn't know, and a save writes only the rows that changed.
- Settings with a higher `version` than 3 were written by a newer DNN Manager: they aren't used or changed.
- A new database gets the five schema steps' tables and `PRAGMA user_version = 5`.
- Each call opens its own short connection with a 5 s busy timeout.
- Source Control's tables (`sc_environments`, `sc_records`, `sc_history`, `sc_listing`, `sc_listed`) are this build's own, made when first used
  (`CREATE TABLE IF NOT EXISTS`); the schema version isn't raised, so the WPF app still opens the file.

## Decisions and deviations

| Decision | Why |
|---|---|
| Plain `gpui 0.2.2`, own controls | `gpui-component` pins a fork (`gpui-pre`) and brings syntect, LSP types and Markdown; the VS Code look needs a handful of controls of its own anyway. |
| MSVC toolchain pinned in `rust-toolchain.toml` | GPUI supports only MSVC on Windows; its build needs the Windows SDK's `fxc.exe`. |
| appcmd instead of the IIS COM API | No COM interop to maintain for reads; the output is documented XML. IIS writes are appcmd commands too. |
| An oxiis site's files are in a Docker volume, not in the projects folder | DNN's installation fails at 30 % on a folder of Windows' that is mounted in the container. |
| DNN version from the file version of `bin\DotNetNuke.dll` | Rust can't read a .NET assembly version without a metadata parser; DNN's builds set both versions alike. A hand-built DLL whose versions differ would show its file version. |
| An https binding "has a certificate" when IIS's config notes a `certificateHash` | The certificate bound in http.sys isn't in the config; this only orders which address Open site prefers. |
| Numbers in the user's Windows separators (`locale.rs`) | .NET formats in the current culture: `RAM 25,59 GB` on a Dutch Windows. |
| The fixture refuses what changes things | It points at real site folders: an operation run there would change them. Passwords and the sign-in task are kept in memory, and `DNNMANAGER_GPUI_DATA` gives it a data folder of its own. |
| Junctions made without administrator rights aren't followed (`start::refuse_untrusted_junctions`, first thing at the start) | DNN Manager runs elevated in folders others can write to; Windows' redirection trust closes the gap between checking a path and using it. A projects folder reached through such a junction can't be opened ("untrusted mount point"). |
| Check for Updates doesn't install | The release has a package per system (.msi, .dmg, .deb); the user installs the newer one. |
| One version for every crate and the packages | `Cargo.toml`'s `[workspace.package] version` (and `Packager.toml`'s); the release refuses a tag that doesn't match. |
| The table's rows are a `gpui::list` | Only the rows in sight are laid out, and expanded rows keep their own height. As plain divs, 300 sites took 0.4 s a key. |

### By subsystem

Each is also said in a comment where it is made.

| Crate | Decision | Why |
|---|---|---|
| `infrastructure` (IIS) | IIS's configuration is read as raw `applicationHost.config` sections through `appcmd list config`, defaults from `applicationPoolDefaults` then IIS's schema, coded in Rust | No managed IIS API in Rust |
| `infrastructure` (IIS) | Rename is several appcmd commands - a failure part way leaves a partial rename, which the use case's undo puts back | appcmd commits one change per command |
| `infrastructure` (IIS) | A binding kept by Edit host names is removed and added in the same `set site` - the order of bindings may change | appcmd's collection syntax |
| `infrastructure` (IIS) | App pool profiles are removed with `DeleteProfileW`, not PowerShell's `Win32_UserProfile` | No PowerShell needed |
| `sql` | No connection pooling; on Windows TLS through schannel and Windows authentication, elsewhere rustls and SQL logins only; a named instance without a port is reached over TCP through SQL Browser (`.\SQLEXPRESS` needs TCP enabled); shared memory (`lpc:`) is refused with a message | tiberius speaks TDS over TCP and named pipes; no OpenSSL to install on Linux |
| `sql` | LocalDB through its instance API's named pipe (`SqlUserInstance.dll`, `LocalDBStartInstance`), Windows authentication, without TLS; a LocalDB file is attached with `CREATE DATABASE … FOR ATTACH` | tiberius has no `AttachDbFilename`; LocalDB closes the pipe on TLS |
| `sql` | A cancel or a time-out drops the connection instead of sending an attention; BACKUP's "10 percent processed" lines aren't shown | tiberius doesn't expose either |
| `sql` | SqlPackage gets the password on its command line (masked in messages) | It has no other way - the one exception to "no passwords in command lines" |
| `dnn` | Download redirects followed by hand, at most 10, each https or loopback | Downloads run elevated: no plain-http hop |
| `dnn` | web.config edits with the `xot` crate: an empty element is written `<x/>`; web.config gets a link check before it is written | The link rule ([development.md](development.md#rules)) |
| `dnn` | Windows events for the upgrade checks from `wevtutil qe … /f:RenderedXml` | No event log API in the crates used |
| `logs` | Event logs are polled (entries newer than the newest seen), not pushed; Find uses Rust's `regex` (no backtracking: no look-around or back-references); the daily file refuses to write through a link | No push API for the event log in Rust; `regex` is linear-time |
| `keepwarm` | The app feeds complete reads of the sites, not the monitor's events; HTTPS to the site with the binding's host as SNI, no certificate check (as .NET with SNI from Host) | One source of truth: the store's reads |
| `infrastructure`, `system` | ACLs as SDDL through `GetNamedSecurityInfoW`; generic write counts as "can change" in the trust check (`trust.rs`) - a little stricter | SDDL is one string to compare and log |
| `system` | IIS feature names reach PowerShell as checked, quoted literals in the script text; docker and winget run with DNN Manager's environment | `process::run` takes no environment |
| `terminal` | Shells are ended with a kill-on-close job object; rename is a small inline editor without IME; one shell glyph for all | Job objects end the whole tree; GPUI has no text box with IME here |
| `app` | Keyboard shortcuts: every binding is made again on save; a changed command's default is taken away with `NoAction` in the context it was bound in, its new keys run `RunCommand { id }` | GPUI's keymap has no per-command rebinding |
| `app` | Quitting while an operation runs waits for its undo | Nothing is left half done |
| `app` | The tray hides the window with `ShowWindow(SW_HIDE)` on the GPUI window's HWND | GPUI has no hide |
| `ui` | Esc empties only search boxes; in every other field it closes what the field is in | A dialog closes on Esc as people expect |
| `dialogs` | The tour's dimmed area is four rectangles (square corners round the part); the tray uses Windows' own menu | GPUI has no clip paths |
| `dialogs` | Settings → Repositories is one field per URL | No multi-line text box |

