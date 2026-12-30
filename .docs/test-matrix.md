# Test matrix

What of DNN Manager was tried in the running app, how, and what came of it. The automated tests are in
[testing.md](testing.md).

Run on 24 December 2026 on Windows 11 (x64, 100 % display scaling), the 2.0.5 source with the changes that came from
this run, against the stand-in IIS with a data folder of its own. The window was driven by mouse and keyboard messages
and judged on screenshots.

**Pass**: did what is expected. **Fixed**: failed first; the number is the finding below, and it passed when tried
again. **Blocked**: not tried, with the reason.

## Window

| Component | Scenario | Expected | Result |
|---|---|---|---|
| Start | 5 sites, 300 sites, no sites | The list, or "IIS has no DNN websites yet" | Pass |
| Start | A site file that can't be read | Ends with code 2 and says why | Pass |
| Title bar | Maximize, restore, minimize | As the button says | Pass |
| Title bar | 1900, 1180, 760 and 400 px wide | Nothing overlaps | Fixed (19) |
| Status bar | 400 px wide | Readings are cut, not drawn over each other | Fixed (21) |
| Side bars, panel | Ctrl+B, Ctrl+Alt+B, Ctrl+J, Ctrl+`; dragging their edges | Shown, hidden, resized | Pass |
| Layout | Side bar right, panel maximized, menu / activity / status bar hidden | Eight switches, each there and back | Pass |
| Theme | Dark, light, Compact | Readable, nothing misplaced | Pass |
| Pages | Ctrl+1, 2, 3, Ctrl+Tab | The page | Pass |
| Palette | Ctrl+P, Ctrl+Shift+P, click; an exact name; opened behind Find | The command typed comes first; one of the two is open | Fixed (12, 13, 17) |
| Tooltips | In the window, the side bar, a dialog; covered by a popup | Shown; gone when covered | Fixed (11) |
| Guide, tour, What's new, F1 | Open, Esc | Shown, closed | Pass |
| Check for updates | Asks GitHub | "Up to date - v2.0.5 is the newest release" | Pass |
| Restart | Theme, layout, scale and settings after closing and starting | Kept | Pass |

## Keyboard

| Scenario | Expected | Result |
|---|---|---|
| Tab through the window, 30 stops | Each control once, a ring round it, then round again | Fixed (22) |
| Tab below the fold in New project, Settings, dialogs | Scrolls to the control | Fixed (23) |
| Tab onto a column out of sight | The column comes into view | Fixed (23) |
| Down past the last row in sight, 300 sites | The table follows | Fixed (24) |
| Typing right after opening a field with the mouse | The field has the keyboard | Fixed (10, 18) |
| Recording a shortcut, one already used | Recorded; both rows say which one runs | Pass |

## Projects

| Component | Scenario | Expected | Result |
|---|---|---|---|
| Search | Match, no match, Esc | Found from the top, "no match", all again | Pass |
| Only show running, Columns, sorting, expanding | Each once | As named | Pass |
| Start, Stop | One site; five ticked; 12 quick clicks | Runs once, Output shows each stage | Pass |
| 300 sites | Scroll, arrows, search | Answers at once | Fixed (25) |
| Row menu | Open with, Export, Restore submenus | Entries for that site | Pass |
| Remove, Clear cache | With the stand-in | Refused, says why | Pass |
| Details | Five tabs, More, a database that doesn't answer | Facts; the error in words | Pass |
| Rename, Clone, Upgrade, Host names, App pool, Connection, Export | Open, wrong values, Esc | Checked before OK; whole error readable | Fixed (14, 15) |
| Change host password | Needs a database that answers | - | Blocked: only the refusal was seen; done on [real IIS](#real-iis-and-sql-server) |

## New project

| Scenario | Expected | Result |
|---|---|---|
| Release list | From GitHub | Pass |
| Name: empty, wrong, taken; long error | Said under the field, layout stays | Fixed (16) |
| Import, manual setup, automatic setup | The cards that belong to it; "Still needed: …" | Pass |
| Creating or importing | - | Blocked: the stand-in refuses it |

## Settings and Troubleshoot

| Component | Scenario | Expected | Result |
|---|---|---|---|
| Ten categories | Open each, 1180 and 760 px | All reachable, texts whole | Fixed (20) |
| Save | UI scale on a fresh install | Saved, applied, kept after a restart | Fixed (26) |
| Leaving with changes | Esc | Asks; Esc again stays | Pass |
| Servers | Add with nothing, add, add again, delete | Says what is missing; listed; asks before deleting | Pass |
| Upgrade path, Windows features | Open, Esc | Shown, closed | Pass |
| Import, Export, Browse | - | Blocked: Windows' own file dialogs can't be driven by messages |
| Test, Set up, Install Docker | - | Blocked: they reach the real SQL Server, Docker and Windows features |
| Troubleshoot | Every label at 1280 px | One line each | Fixed (31) |
| Clean up, resets | With the stand-in | Refused, says why | Pass |

## Source Control, Output, Logs, Terminal

| Component | Scenario | Expected | Result |
|---|---|---|---|
| Source Control | No server; a server that isn't there | Says what to do; "Could not connect to …" | Fixed (27) |
| SFTP and FTP | Compare, upload, download, conflict, delete against real servers in containers (automated) | Both sides as asked | Pass |
| FTPS | - | Blocked: needs a site with a trusted certificate |
| Output | Stages, right-click, Find | Shown, copied, "No results" | Pass |
| Logs | DNN Manager's and a site's | Lines, coloured by level | Pass |
| Terminal | A command, find, a second one | Runs | Pass |

## Findings

All fixed; 34 has not come back, but no run showed its fix at work. 35 to 37 are from the runs on real IIS, 38 and 39 from those on real oxiis. "Test" names what fails when it comes back; "seen" means it was only tried again in the window.

| # | Finding | Cause | Checked by |
|---|---|---|---|
| 1 | `cargo fmt --check` failed | Sources drifted | the check itself |
| 2 | Troubleshoot deleted files and rows from its view | Work in the window's layer | `architecture.rs`, `app_data` tests |
| 3 | A second, unused way to delete old backups | Dead code | removed |
| 4 | Resets froze the window | Run on the UI thread | seen |
| 5 | Logs froze the window while IIS was asked | The same | seen |
| 6 | About named the wrong tiberius version | Typed by hand | seen |
| 7 | Restart passed the old `--after` on | Arguments copied | `start` tests |
| 8 | The stand-in wrote real passwords and the sign-in task | No stand-in for them | seen in the code |
| 9 | The stand-in used the real `dnnmanager.db` | No folder of its own | `paths` tests |
| 10 | A field opened by a click lost the keyboard | A check of the frame before ran late | `focus` tests |
| 11 | A tooltip stayed over a popup | Its control was covered, not left | seen |
| 12 | Each palette left a subscription behind | Detached | seen in the code |
| 13 | The palette stayed open behind Find | Not closed | seen |
| 14 | Long errors in dialogs were cut | Text didn't wrap | seen |
| 15 | An empty box in Upgrade DNN | Drawn without lines | seen |
| 16 | New project's cards shrank under a long error | Column narrower than its text | seen |
| 17 | A command typed in full wasn't first | Ranked by letters only | `palette` tests |
| 18 | Two layers opening together: the lower one took the keyboard | Order of opening | `focus` tests |
| 19 | The search box lay over the title bar's buttons | A share of the width, no limit | `workspace` test |
| 20 | Settings' categories and labels were cut in a low or narrow window | No scrolling, no wrapping | seen |
| 21 | The status bar's texts overlapped | No limit | seen |
| 22 | The table showed no focus until a row was chosen | Only the row showed it | seen |
| 23 | Tab went to controls out of sight | Nothing scrolled | `focus` test |
| 24 | The arrow keys left the table's view | The same | seen |
| 25 | 300 sites: 0.4 s a key | Every row drawn in every frame | `projects` test for the list; measured |
| 26 | Nothing could be saved before a database password was typed | One wrong value blocked all | `setting_rules` test |
| 27 | "The connection was lost" for a server that never answered | One text for both | `sync_tests` |
| 28 | Six known vulnerabilities in four packages | Old versions | updated: `serde_json`, `url`, `curve25519-dalek`, `p521` |
| 29 | The SFTP end-to-end test failed when run | It read the history by an old key | run against a server |
| 30 | Linux and macOS no longer compiled, from this run's own changes | A type only Windows had | `cargo clippy` for both targets |
| 31 | Troubleshoot's check box labels wrapped a letter a line, from this run's own change | A label with no width of its own in nested columns | `dialog` test |
| 32 | Restore: a site that couldn't be stopped stayed offline, with the imported database left beside its own | An early return past the clean-up | `restore_backup` test |
| 33 | Rename: a database in the container couldn't be renamed, and the undo then failed too | Done as the site's own login, which SQL Server doesn't let rename one | `rename_project` tests |
| 34 | A worker process running as another account couldn't be ended (seen with NetworkService) | Probably the administrator's debug privilege, which was off | Restore and Rename passed on real IIS with the pool as NetworkService; whether a process had to be ended isn't known |
| 35 | Back up, Export for deployment and Upgrade DNN stopped at the database on a PC with only a newer .NET | SqlPackage is built for .NET 10 and wasn't allowed to start on .NET 11 | `sqlpackage` test, real IIS |
| 36 | Change host password was refused on a new DNN 9.13.9 site | Its web.config has no `hashAlgorithmType`; ASP.NET then uses SHA1 | `installer` tests, real IIS |
| 37 | `real_iis.rs` called a cancelled clone "not all undone" | It counted a warning from before the undo | real IIS |
| 38 | New project on oxiis was refused for too little free space, with 891 GB free | It asked the drive at the root of `\\wsl.localhost`, not Docker's disk mounted below it | `safe_zip` test, real oxiis |
| 39 | New project on oxiis: "The package has no Install\Install.aspx" | DNN's package says `install.aspx`, and Docker's disk tells the two apart | `installer` test, real oxiis |

## Real IIS and SQL Server

`real_iis.rs` ([testing.md](testing.md)) on 25 December 2026: **96 checks passed, none failed**, in 20 minutes. Windows
11, .NET 11, SQL Server 2022 in a container, the projects in a folder in `C:\inetpub`. IIS had DNN Manager's features
but the four it lists for .NET 3.5, Basic Authentication and Hostable Web Core. An earlier run that day failed 13 checks:
findings 35 to 37.

| Tried | Result |
|---|---|
| New project: DNN 9.13.9 installed; over an existing one; with a wrong SQL login | Pass: it answers; refused, nothing changed or left behind |
| Stop, Start, Restart; Details; Edit app pool; Edit host names; Clear cache | Pass |
| Change host password | Pass: stored the way DNN stored its own |
| Change connection, to a wrong password and back | Pass: warned about, then the site answers |
| Back up, Restore | Pass: files and database as in the backup |
| Clone; Export for deployment; Import; Rename | Pass: each site answers, with a database of its own |
| Clone cancelled while it copies, and at web.config | Pass: all undone |
| Upgrade DNN 9.13.9 to 10.4.1 | Pass: the site answers and keeps its data. DNN logs an IOException for `installBlocker.lock`, a known issue of its own |
| Remove, one and several | Pass: no site, folder, database or login left |
| The PC's other sites and hosts file | Pass: unchanged |

An upgrade that fails was put back to 9.13.9 in a run before 2.0.5's fixes 32 to 34; this one had none that failed.

## Real oxiis

`real_oxiis.rs` ([testing.md](testing.md#real-oxiis)) on 30 December 2026: **everything passed**, in 6 minutes. Windows
11, Docker Desktop, SQL Server 2022 in a container, IIS a stand-in. Two earlier runs failed: findings 38 and 39.

| Tried | Result |
|---|---|
| New project on oxiis: DNN 10.4.1 installed | Pass: 4 minutes; the first page after 24 seconds |
| Its DNN version, database and request log | Pass: read from Docker's storage |
| Stop, Start, Restart | Pass: nothing answers while stopped; it answers after 23 seconds |
| A second site on a stopped one's port | Pass: refused |
| New project cancelled once the database is there | Pass: all undone |
| Remove | Pass: no container, volume, database or login left |
| In the window: the choice in New project, the row and its menu | Pass: port 8090 is proposed, no LocalDB; what needs IIS is off |

## Not tried

- **oxiis from DNN Manager run as administrator**, with real IIS beside it: the runs above weren't elevated.
- **oxiis with manual setup, with a SQL Server outside Docker, and with DNN other than 10.4.1** through DNN Manager.

- **Set up docker-compose and `iisreset`** on a real PC: they would touch the container and the sites in use.
- **macOS and Linux**: nobody started the app there. CI builds and tests it.
- **The tray icon, hiding on close, quitting while something runs, installing an update**: off with the stand-in.
- **Display scaling other than 100 %**, a second screen, touch, screen readers (GPUI 0.2.2 has none).
