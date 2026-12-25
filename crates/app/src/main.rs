//! DNN Manager in GPUI - the composition root: administrator rights, the settings, the theme, the key bindings and the
//! window.

// A window app: no console window behind it in a release build.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod logs_view;
mod pages;
mod palette;
mod runner;
mod store;
mod workspace;
mod workspace_state;

use gpui::{App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, size};

use dnnm_ui::theme::Theme;
use dnnm_wiring::start;

use crate::workspace::Workspace;
use crate::workspace_state::WindowState;

/// Set (to anything) to run without administrator rights - for working on the UI; IIS then can't be read.
const NO_ELEVATE: &str = "DNNMANAGER_GPUI_NO_ELEVATE";

/// Every default key binding - made again, with the user's changes, when Settings saves its shortcuts.
pub(crate) fn bind_default_keys(cx: &mut App) {
    // First: the later bindings of the same context win, so a page's own keys go over Tab's and the menus'.
    dnnm_ui::focus::bind_keys(cx);
    dnnm_ui::menu::bind_keys(cx);
    dnnm_terminal::bind_keys(cx);
    dnnm_ui::text_input::bind_keys(cx);
    dnnm_ui::dialog::bind_keys(cx);
    workspace::bind_keys(cx);
    palette::bind_keys(cx);
    pages::projects::bind_keys(cx);
    dnnm_dialogs::guide::bind_keys(cx);
    dnnm_dialogs::tour::bind_keys(cx);
    dnnm_dialogs::whats_new::bind_keys(cx);
}

/// The window's place from the last start - if it is still on a screen (a monitor may be gone) - or centred.
fn initial_bounds(state: &WindowState, cx: &App) -> WindowBounds {
    let centred = Bounds::centered(None, size(gpui::px(1180.0), gpui::px(800.0)), cx);
    let (Some(left), Some(top), Some(width), Some(height)) = (state.left, state.top, state.width, state.height) else {
        return WindowBounds::Windowed(centred);
    };
    // The window's place and size are the screen's, not the UI scale's (`gpui::px`, not the app's scaled `px`).
    let bounds = Bounds::new(
        point(gpui::px(left), gpui::px(top)),
        size(gpui::px(width.max(400.0)), gpui::px(height.max(270.0))),
    );
    let on_screen = cx.displays().iter().any(|d| d.bounds().intersects(&bounds));
    match (on_screen, state.maximized) {
        (false, _) => WindowBounds::Windowed(centred),
        (true, true) => WindowBounds::Maximized(bounds),
        (true, false) => WindowBounds::Windowed(bounds),
    }
}

fn main() {
    // First, so the update's helper below has it too.
    #[cfg(windows)]
    let junctions_refused = start::refuse_untrusted_junctions();
    // The update's helper: a copy of this exe started with `--apply-update <plan>` - it installs the update once
    // DNN Manager has closed and starts it again, and never opens a window of its own.
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if start::is_helper(&args) {
            std::process::exit(start::run_helper(&args));
        }
    }
    // IIS's configuration needs administrator rights: started without, start again with the UAC prompt
    // (`AdminElevation`). If the user says no, run anyway - the Projects page says why it can't read IIS.
    let fixture = std::env::var_os(start::FIXTURE).map(std::path::PathBuf::from);
    start::wait_for_previous();
    // One DNN Manager at a time (`SingleInstance`): a second start brings the running one forward and ends. Only in a
    // release build (what the packages ship): a debug build - testing - opens as many as asked, and so does the
    // fixture, a UI check.
    let single_instance = fixture.is_none() && !cfg!(debug_assertions);
    if single_instance && start::hand_off_to_running() {
        return;
    }
    if !start::is_elevated()
        && std::env::var_os(NO_ELEVATE).is_none()
        && fixture.is_none()
        && start::relaunch_elevated(&start::own_args())
    {
        return;
    }

    // Numbers as the WPF app shows them: in the user's own separators (.NET formats in the current culture).
    if let Some((decimal, group)) = start::number_separators() {
        dnnm_application::project::view::set_number_format(decimal, group);
    }

    let log_file = start::OwnLogFile::open();
    #[cfg(windows)]
    if !junctions_refused {
        log::warn!(
            "This Windows doesn't have the protection that keeps DNN Manager from following junctions other programs made \
             (redirection trust). DNN Manager checks for them itself where it deletes and writes. Install Windows' latest \
             updates to get it."
        );
    }

    Application::new().with_assets(assets::Assets).run(move |cx: &mut App| {
        let iis = match start::open_iis(fixture.as_deref()) {
            Ok(iis) => iis,
            Err(e) => {
                eprintln!("The fixture can't be read: {e}");
                std::process::exit(2);
            }
        };
        let store = store::new_store(cx, start::open_database(), iis, log_file.run_log());
        if fixture.is_none() {
            store.update(cx, |s, _| s.use_real_system());
        }
        store.update(cx, |s, cx| s.report_unfinished(cx));
        // The editors and SSMS looked for early, as the Projects page does, so "Open with…" fills at once.
        start::find_editors();
        cx.on_app_quit(move |_| {
            log_file.close();
            async {}
        })
        .detach();
        let settings = store.read(cx).settings.clone();
        workspace::apply_ui_scale(&settings);
        cx.set_global(
            Theme::new(settings.theme(), cx.window_appearance(), settings.font_size(), settings.density())
                .with_animations(settings.animations() && dnnm_wiring::desktop::system_animations()),
        );
        // The defaults, then the user's own shortcuts (Settings → Keyboard shortcuts).
        workspace::apply_shortcuts(&settings, cx);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        // Where it was left; else 1180 × 800, centred; at least 400 × 270.
        let options = WindowOptions {
            window_bounds: Some(initial_bounds(&WindowState::load(store.read(cx).db()), cx)),
            titlebar: Some(TitlebarOptions {
                title: Some("DNN Manager".into()),
                appears_transparent: true,
                // macOS draws its own close / minimize / zoom at the left: centred in the 36 px title bar (they are
                // 14 px high), 12 px in from the side. The title bar leaves room for them (`workspace::MAC_CAPTION`).
                traffic_light_position: cfg!(target_os = "macos").then(|| point(gpui::px(12.0), gpui::px(11.0))),
            }),
            window_min_size: Some(size(gpui::px(400.0), gpui::px(270.0))),
            app_id: Some("DnnManager.NET".into()),
            ..Default::default()
        };
        // While it runs: marked as running, and listening for a second start (bring forward) and Setup (quit).
        let marker = if single_instance { start::create_running_marker() } else { None };
        let window = cx.open_window(options, |window, cx| cx.new(|cx| Workspace::new(store.clone(), window, cx)));
        if let Ok(handle) = &window {
            let (tx, mut rx) = futures::channel::mpsc::unbounded::<bool>();
            let (activate, quit) = (tx.clone(), tx);
            let listener = if single_instance {
                start::listen(
                    move || {
                        let _ = activate.unbounded_send(true);
                    },
                    move || {
                        let _ = quit.unbounded_send(false);
                    },
                )
            } else {
                None
            };
            let handle = *handle;
            cx.spawn(async move |cx| {
                let _keep = (listener, marker);
                use futures::StreamExt;
                while let Some(activate) = rx.next().await {
                    if activate {
                        let _ = handle.update(cx, |ws, window, cx| ws.show_from_background(window, cx));
                    } else {
                        let _ = cx.update(|cx| cx.quit());
                    }
                }
            })
            .detach();
        }
        if let Err(e) = window {
            eprintln!("DNN Manager can't open its window: {e}");
            cx.quit();
        }
        cx.activate(true);
    });
}
