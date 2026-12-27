//! The updates, offered in the About window. A newer release is looked up
//! once, when the program starts, unless the user unticked it, and when the
//! user asks; it is never installed without a click.

use app_update::{Release, State, Updater};
use eframe::egui::{self, RichText};

use crate::theme::Palette;
use crate::App;

/// The updater, looking for a newer release at once if `check`; if not, it
/// stays off the net until the user asks.
pub fn start(ctx: &egui::Context, check: bool) -> Updater {
    // the files of the releases, as .github/workflows/ci.yml names them
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        arch => arch,
    };
    let file = match std::env::consts::OS {
        "windows" => format!("windows-{arch}.zip"),
        os => format!("{os}-{arch}.tar.gz"),
    };
    let app = app_update::App::new("Le-Syl21/exiftool-rs", exiftool_rs::VERSION)
        .asset(format!("exiftool-rs-gui-{file}"))
        .binary("exiftool-rs-gui");
    let ctx = ctx.clone();
    let updater = Updater::new(app, move || ctx.request_repaint());
    if check {
        updater.check();
    }
    updater
}

impl App {
    /// Once the new version is in place, starts it and closes this one; not
    /// while edits wait to be saved.
    pub fn restart_when_updated(&mut self, ctx: &egui::Context) {
        let Some(updater) = &self.updater else { return };
        if self.restarted || self.unsaved() || !matches!(updater.state(), State::Installed(_)) {
            return;
        }
        self.restarted = true;
        match updater.restart() {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            // in place all the same: the next start is the new version
            Err(e) => self.status = e.to_string(),
        }
    }

    fn unsaved(&self) -> bool {
        !self.pending_edits.is_empty() || self.editing.is_some()
    }

    /// The update's part of the About window.
    pub fn update_offer(&self, ui: &mut egui::Ui, pal: &Palette) {
        let Some(updater) = &self.updater else { return };
        let text = |key: &'static str, release: &Release| self.text(key).replace("{version}", &release.version);
        match updater.state() {
            // not looked up at the start: "Check now" is there for it
            State::Idle => {}
            State::Checking => {
                ui.label(self.text("update_checking"));
            }
            State::UpToDate => {
                ui.label(self.text("update_none"));
            }
            State::CheckFailed(error) => {
                ui.label(RichText::new(self.text("update_check_failed")).color(pal.muted)).on_hover_text(error);
            }
            State::Available(release) => {
                ui.label(RichText::new(text("update_out", &release)).strong());
                self.offer(ui, updater, &release);
            }
            State::Downloading(release, share) => {
                ui.label(text("update_downloading", &release));
                let bar = egui::ProgressBar::new(share.unwrap_or(0.0));
                ui.add(if share.is_some() { bar.show_percentage() } else { bar.animate(true) });
            }
            State::Installing(release) | State::Installed(release) => {
                ui.label(text("update_downloading", &release));
                if self.unsaved() {
                    ui.label(self.text("update_save_first"));
                } else {
                    ui.spinner();
                }
            }
            State::InstallFailed(release, error) => {
                ui.colored_label(ui.visuals().error_fg_color, format!("{} {error}", self.text("update_failed")));
                self.offer(ui, updater, &release);
            }
        }
    }

    /// Under the offer: look for a newer release now, and whether to do it at
    /// each start.
    pub fn update_choice(&mut self, ui: &mut egui::Ui) {
        if let Some(updater) = &self.updater {
            let may_check = matches!(updater.state(), State::Idle | State::UpToDate | State::CheckFailed(_));
            if may_check && ui.button(self.text("update_now")).clicked() {
                updater.check();
            }
        }
        let mut check = self.check_updates;
        if ui.checkbox(&mut check, self.text("update_at_start")).changed() {
            self.check_updates = check;
            self.save_settings();
        }
    }

    /// Install it here, or get it from its page when that cannot work (a
    /// folder of the administrator, no file for this system).
    fn offer(&self, ui: &mut egui::Ui, updater: &Updater, release: &Release) {
        if release.installable {
            let button = ui.add_enabled(!self.unsaved(), egui::Button::new(self.text("update_install")));
            if button.on_disabled_hover_text(self.text("update_save_first")).clicked() {
                updater.install();
            }
            ui.hyperlink_to(self.text("update_notes"), &release.page);
        } else {
            ui.hyperlink_to(self.text("update_page"), &release.page);
        }
    }
}
