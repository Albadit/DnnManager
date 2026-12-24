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
| Change host password | Needs a database that answers | - | Blocked: only the refusal was seen |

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

All fixed, but 34 is still to be confirmed on real IIS. "Test" names what fails when it comes back; "seen" means it was only tried again in the window.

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
| 34 | A worker process running as another account couldn't be ended (seen with NetworkService) | Probably the administrator's debug privilege, which was off | not yet: needs another run on real IIS |

## Real IIS and SQL Server

One run of `real_iis.rs` ([testing.md](testing.md)), before the fixes of 32 to 34. DNN 9.13.9's own installation failed
in it (its data script, then "Error creating Profile Definitions"), for a reason not known yet, so whatever needs a
working DNN says nothing. **It hasn't been run again since.**

| Tried | Result |
|---|---|
| New project: over an existing one, with a wrong SQL login | Pass: refused, nothing changed or left behind |
| Stop, Start, Restart; Details; Edit app pool; Clear cache | Pass |
| Back up; Import; Change connection writes web.config | Pass |
| Clone cancelled while it copies | Pass: all undone |
| Upgrade that fails | Pass: put back to 9.13.9 |
| Remove, one and several | Pass: no site, folder, database or login left |
| The PC's other sites, IIS configuration and hosts file | Pass: unchanged |
| Restore, Rename | Failed: findings 32 to 34 |
| New project to a working DNN; pages answering; portal aliases; Change host password; Export for deployment; an upgrade that succeeds | Blocked by the failed installation |

## Not tried

- **Set up docker-compose and `iisreset`** on a real PC: they would touch the container and the sites in use.
- **macOS and Linux**: nobody started the app there. CI builds and tests it.
- **The tray icon, hiding on close, quitting while something runs, installing an update**: off with the stand-in.
- **Display scaling other than 100 %**, a second screen, touch, screen readers (GPUI 0.2.2 has none).
