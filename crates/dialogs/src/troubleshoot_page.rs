//! Troubleshoot (`Pages/TroubleshootPage.xaml(.cs)`), opened over the page like Settings: restart DNN Manager, clean
//! up the data it keeps in `Documents\DnnManager`, reset its settings, or reset it to factory defaults. Nothing here
//! touches a project's IIS site, folder or database.
//!
//! The view only asks: every button that changes something emits an event the app turns into its confirmation
//! dialog; the app then runs the use case (`dnnm_application::use_cases::app_data`) off the UI thread, and tells the
//! view what came of it.

use dnnm_ui::Icon;
use dnnm_ui::px;
use std::path::Path;
use std::sync::Arc;

use gpui::{
    App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, FontWeight, SharedString, Window, div, prelude::*,
};

use dnnm_application::project::view::byte_size;
use dnnm_application::use_cases::app_data::{AppData, AppDataKind, CleanupResult, Notice, cleanup_outcome};
use dnnm_ui::dialog;
use dnnm_ui::theme::Theme;
use dnnm_ui::{self as ui, ButtonKind, Pad, Tip};

use crate::settings_page::hint;

pub const RESET_SETTINGS_QUESTION: &str = "Put every setting back to its default, as DNN Manager is installed?\n\nThe current settings aren't kept. The saved DNN host password and database server login go too, and DNN Manager stops starting at sign-in. The defaults apply at once - no restart.\n\nKept: your projects, the logs, the kept DNN packages and which sites are kept warm.";

pub const FACTORY_RESET_QUESTION: &str = "Reset DNN Manager to factory defaults?\n\nRemoved: the settings, the saved passwords (the DNN host password and the database server login's), starting at sign-in, which sites are kept warm, the logs, the kept DNN packages, older versions' settings files, and the remembered workspace (the window, the open page, unsaved form values).\n\nKept: your projects - their IIS sites, folders and databases - and their backups.\n\nDNN Manager restarts afterwards.";

/// Clean up data's question, for the kinds chosen (`Cleanup_Click`).
pub fn cleanup_question(root: &Path, chosen: &[AppDataKind]) -> String {
    let list: Vec<String> = chosen.iter().map(|k| format!("• {}", choice_name(*k))).collect();
    let backups = if chosen.iter().any(|k| matches!(k, AppDataKind::ProjectBackups | AppDataKind::Deployments)) {
        "\n\nBackups and deployment packages can't be brought back."
    } else {
        ""
    };
    format!("Delete this data from {}?\n\n{}{backups}", root.display(), list.join("\n"))
}

// ─── The page ─────────────────────────────────────────────────────────────

const CHOICES: [AppDataKind; 5] = [
    AppDataKind::Logs,
    AppDataKind::DnnPackages,
    AppDataKind::ProjectBackups,
    AppDataKind::Deployments,
    AppDataKind::OldSettingsFiles,
];

fn choice_name(kind: AppDataKind) -> &'static str {
    match kind {
        AppDataKind::Logs => "Logs",
        AppDataKind::DnnPackages => "Kept DNN packages",
        AppDataKind::ProjectBackups => "Project backups",
        AppDataKind::Deployments => "Deployment packages",
        AppDataKind::OldSettingsFiles => "Old settings files",
        AppDataKind::KeepWarmChoices => "Keep warm",
    }
}

fn choice_detail(kind: AppDataKind) -> &'static str {
    match kind {
        AppDataKind::Logs => "one file per day",
        AppDataKind::DnnPackages => "to install a version again offline",
        AppDataKind::ProjectBackups => "every project's .zip and .bacpac",
        AppDataKind::Deployments => "made by Export for deployment",
        _ => "left by versions before 1.8",
    }
}

/// An action's explanation: a tip beside its title, or - a warning about what it removes - shown under it.
#[derive(Debug, Clone, Copy)]
enum Explain {
    Tip(&'static str),
    Warning(&'static str),
}

/// What the page asks the app to do.
#[derive(Debug, Clone)]
pub enum TroubleshootEvent {
    Close,
    /// Restart DNN Manager (`AppRestart.Restart`: it asks as on quit).
    Restart,
    /// Ask `question` (danger: "Clean up data" / "Cancel"); on yes run [`AppDataCleaner::clean`] for each kind off the
    /// UI thread, then call [`TroubleshootPage::cleaned_up`].
    CleanUp {
        question: String,
        kinds: Vec<AppDataKind>,
    },
    /// Ask [`RESET_SETTINGS_QUESTION`] ("Reset settings" / "Cancel"); on yes: [`reset_settings`] (an error: "The
    /// settings could not be reset: …"), [`forget_secrets_and_start`], load and apply the defaults, then
    /// [`reset_settings_outcome`].
    ResetSettings,
    /// Ask [`FACTORY_RESET_QUESTION`] ("Reset to factory defaults" / "Cancel"); on yes: [`factory_reset`], the
    /// problems in an error ("DNN Manager is reset, except:", [`problems_text`]), then restart.
    FactoryReset,
}

pub struct TroubleshootPage {
    data: Arc<dyn AppData>,
    chosen: [bool; 5],
    sizes: Option<[u64; 5]>,
    measuring: u64,
    busy: Option<String>,
    cleaning: bool,
    resetting: bool,
    focus: FocusHandle,
}

impl EventEmitter<TroubleshootEvent> for TroubleshootPage {}

impl Focusable for TroubleshootPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TroubleshootPage {
    /// `data`: DNN Manager's own folder and database; `busy`: the operation running now, if any.
    pub fn new(data: Arc<dyn AppData>, busy: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        // Logs and packages are DNN Manager's own; project backups are the user's - never ticked for them.
        let mut page = Self {
            data,
            chosen: [true, true, false, false, false],
            sizes: None,
            measuring: 0,
            busy,
            cleaning: false,
            resetting: false,
            focus,
        };
        page.measure(cx);
        page
    }

    /// The operation running now: the buttons wait until it has finished.
    pub fn set_busy(&mut self, busy: Option<String>, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    /// A reset runs (off the UI thread), or has ended: nothing else can be pressed meanwhile.
    pub fn set_resetting(&mut self, resetting: bool, cx: &mut Context<Self>) {
        self.resetting = resetting;
        cx.notify();
    }

    /// The user said yes to Clean up data: the button says "Cleaning…" until [`Self::cleaned_up`].
    pub fn start_cleaning(&mut self, cx: &mut Context<Self>) {
        self.cleaning = true;
        cx.notify();
    }

    /// The app ran Clean up data: say what it freed and measure again.
    pub fn cleaned_up(&mut self, results: &[CleanupResult], cx: &mut Context<Self>) -> (Notice, String) {
        self.cleaning = false;
        self.measure(cx);
        cleanup_outcome(results)
    }

    /// Measures each kind off the UI thread (backups can be large) - again each time the page is shown.
    pub fn measure(&mut self, cx: &mut Context<Self>) {
        self.measuring += 1;
        let measuring = self.measuring;
        self.sizes = None;
        let data = self.data.clone();
        cx.spawn(async move |this, cx| {
            let sizes = cx.background_executor().spawn(async move { CHOICES.map(|k| data.measure(k)) }).await;
            let _ = this.update(cx, |page, cx| {
                if page.measuring == measuring {
                    page.sizes = Some(sizes);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn action_row(
        &self,
        id: &'static str,
        title: &'static str,
        text: Explain,
        button: (&'static str, &'static str, ButtonKind, bool),
        event: TroubleshootEvent,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let theme = Theme::get(cx).clone();
        let (label, tip, kind, enabled) = button;
        div()
            .flex()
            .items_center()
            .gap(px(16.0))
            .child(div().flex().flex_col().gap(px(2.0)).flex_1().min_w_0().map(|d| {
                let title = div().font_weight(FontWeight::SEMIBOLD).child(title);
                match text {
                    Explain::Tip(tip) => d.child(ui::with_tip(title, SharedString::from(format!("{id}-tip")), tip, cx)),
                    Explain::Warning(text) => d.child(title).child(hint(text, &theme)),
                }
            }))
            .child(
                ui::button(id, label, kind, enabled, cx)
                    .min_w(px(120.0))
                    .tip(tip)
                    .when(enabled, |b| b.on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(event.clone())))),
            )
    }
}

impl Render for TroubleshootPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx).clone();
        let c = theme.colors;
        let idle = self.busy.is_none() && !self.cleaning && !self.resetting;
        let row = |d: gpui::Div| d.pad(px(16.0), px(0.0)).border_b_1().border_color(c.grid_line);

        // The check boxes carry 4 px inside above and below: 2 more between them and their notes.
        let mut boxes = div().flex().flex_col().gap(px(2.0));
        for (i, kind) in CHOICES.into_iter().enumerate() {
            let text = match self.sizes {
                Some(sizes) => {
                    format!("{} - {} ({})", choice_name(kind), choice_detail(kind), byte_size(sizes[i] as f64))
                }
                None => format!("{} (measuring…)", choice_name(kind)),
            };
            let on = self.chosen[i];
            boxes = boxes.child(dialog::check(SharedString::from(format!("clean-{i}")), on, text, cx).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.chosen[i] = !on;
                    cx.notify();
                }),
            ));
            let note = match kind {
                AppDataKind::ProjectBackups => Some("They can't be brought back."),
                AppDataKind::Deployments => Some("They can hold a live connection string - delete them once deployed."),
                AppDataKind::OldSettingsFiles => Some("They can hold the sa password in plain text."),
                _ => None,
            };
            if let Some(note) = note {
                boxes = boxes.child(div().pad(px(0.0), px(22.0)).child(hint(note, &theme)));
            }
        }
        let kinds: Vec<AppDataKind> =
            CHOICES.into_iter().zip(self.chosen).filter(|(_, on)| *on).map(|(k, _)| k).collect();
        let can_clean = idle && !kinds.is_empty();
        let question = cleanup_question(self.data.root(), &kinds);

        div()
            .id("troubleshoot")
            .key_context("Modal")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .font_family(theme.font.clone())
            .text_size(theme.text.body)
            .text_color(c.text_primary)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pad(px(14.0), px(20.0))
                    .border_b_1()
                    .border_color(c.card_border)
                    // 8 more than the bar's 20 puts the title 28 from the edge, in line with the page.
                    .child(div().pad(px(0.0), px(8.0)).child(ui::with_tip(
                        div().text_size(theme.text.large).font_weight(FontWeight::SEMIBOLD).child("Troubleshoot"),
                        "troubleshoot-tip",
                        "Restart, clean up or reset DNN Manager. Your projects are never touched here.",
                        cx,
                    )))
                    .child(
                        ui::icon_button("troubleshoot-close", Icon::Close, c.link_fg, true, cx)
                            .tip("Close (Esc)")
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(TroubleshootEvent::Close))),
                    ),
            )
            .child(
                ui::focus::scroll_area("troubleshoot-content", div().flex_1().min_h_0().flex().justify_center().child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(px(860.0))
                        .gap(px(16.0))
                        .pad(px(22.0), px(28.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(row(self.action_row(
                                            "restart",
                                            "Restart DNN Manager",
                                            Explain::Tip("Closes and starts it again. Your projects, settings and data are kept."),
                                            ("Restart", "Close DNN Manager and open it again - nothing is lost", ButtonKind::Secondary, idle),
                                            TroubleshootEvent::Restart,
                                            cx,
                                        ))
                                        .border_t_1())
                                        .child(row(div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.0))
                                            .child(self.action_row(
                                                "clean-up",
                                                "Clean up data",
                                                Explain::Warning(r"The data selected below is removed from Documents\DnnManager."),
                                                (
                                                    if self.cleaning { "Cleaning…" } else { "Clean up data" },
                                                    "Delete what is ticked below, to free disk space",
                                                    ButtonKind::Secondary,
                                                    can_clean,
                                                ),
                                                TroubleshootEvent::CleanUp { question, kinds },
                                                cx,
                                            ))
                                            .child(boxes)))
                                        .child(row(self.action_row(
                                            "reset-settings",
                                            "Reset settings to defaults",
                                            Explain::Warning("Every setting back to its default, passwords and start at sign-in too. Projects, logs and keep warm stay."),
                                            (
                                                "Reset settings",
                                                "Put every setting back as it was at install - your websites aren't touched",
                                                ButtonKind::Secondary,
                                                idle,
                                            ),
                                            TroubleshootEvent::ResetSettings,
                                            cx,
                                        )))
                                        .child(row(self.action_row(
                                            "factory-reset",
                                            "Reset to factory defaults",
                                            Explain::Warning("Removes settings, passwords, logs, kept packages and keep warm, then restarts. Projects and backups stay."),
                                            (
                                                "Reset to factory defaults",
                                                "Put DNN Manager back as it was installed - your websites and backups are kept; asks first",
                                                ButtonKind::Danger,
                                                idle,
                                            ),
                                            TroubleshootEvent::FactoryReset,
                                            cx,
                                        ))),
                                )
                                .when_some(self.busy.clone(), |d, op| {
                                    d.child(hint(format!("'{op}' is running - these wait until it has finished."), &theme))
                                }),
                        ),
                )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clean_up_question_lists_what_goes_and_what_cant_be_brought_back() {
        assert_eq!(
            cleanup_question(Path::new(r"C:\D"), &[AppDataKind::Logs, AppDataKind::Deployments]),
            "Delete this data from C:\\D?\n\n• Logs\n• Deployment packages\n\nBackups and deployment packages can't be brought back."
        );
        assert!(!cleanup_question(Path::new(r"C:\D"), &[AppDataKind::Logs]).contains("brought back"));
    }
}
