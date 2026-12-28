//! Edits not saved yet: before the user goes to another file or closes the
//! window, which would lose them, they say what becomes of them.

use std::path::PathBuf;

use eframe::egui::{self, Align, Layout, RichText, ViewportCommand};

use crate::App;

/// Where the user goes from the current file.
pub enum Leave {
    /// To another file of the folder.
    File(usize),
    /// To a file or a folder, picked or dropped on the window.
    Open(PathBuf),
    /// Out of the application.
    Close,
}

/// The question, while the window shows it.
pub struct Question {
    /// Where the user goes once it is answered
    to: Leave,
    /// The first button has been given the focus
    focused: bool,
    /// What had the focus before
    return_focus: Option<egui::Id>,
}

#[derive(Clone, Copy)]
enum Answer {
    Save,
    Discard,
    Cancel,
}

impl App {
    /// Goes there, or asks first if there are edits to lose.
    pub fn leave(&mut self, to: Leave, ctx: &egui::Context) {
        if self.edits_to_lose() {
            match &mut self.leaving {
                Some(question) => question.to = to,
                None => self.leaving = Some(Question { to, focused: false, return_focus: None }),
            }
            return;
        }
        match to {
            Leave::File(index) => {
                self.current = index;
                self.load_current();
            }
            Leave::Open(path) if path.is_dir() => self.open_folder(&path),
            Leave::Open(path) => self.open_in_folder(&path),
            Leave::Close => ctx.send_viewport_cmd(ViewportCommand::Close),
        }
    }

    /// Edits the file does not have: confirmed ones, or a value typed in the
    /// edit dialog.
    fn edits_to_lose(&self) -> bool {
        !self.pending_edits.is_empty() || self.editing.as_ref().is_some_and(|e| e.new_value != e.original_value)
    }

    /// Puts off the closing of the window while there are edits to lose
    /// (`eframe::App::logic`, called for a minimized window too: it comes
    /// back, to show the question).
    pub fn before_closing(&mut self, ctx: &egui::Context) {
        let (closing, hidden) = ctx.input(|i| (i.viewport().close_requested(), i.viewport().visible() == Some(false)));
        if closing && self.edits_to_lose() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if hidden {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
            self.leave(Leave::Close, ctx);
        }
    }

    /// The question, and what the answer does.
    pub fn leave_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut question) = self.leaving.take() else {
            // (a frame after it closed: nothing under a dialog can take the
            // focus)
            if let Some(id) = self.focus_back.take() {
                ctx.memory_mut(|m| m.request_focus(id));
            }
            return;
        };
        let file = self.files.get(self.current).and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy();
        let text = self.text("leave_unsaved").replace("{file}", &file);
        let focus = ctx.memory(|m| m.focused());
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("leave")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 80.0).clamp(240.0, 460.0));
            ui.label(RichText::new(text).heading());
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (key, choice) in [("save", Answer::Save), ("dont_save", Answer::Discard), ("cancel", Answer::Cancel)] {
                    let button = ui.button(self.text(key));
                    if button.clicked() {
                        answer = Some(choice);
                    }
                    if !question.focused {
                        question.focused = true;
                        question.return_focus = focus;
                        button.request_focus();
                    }
                }
            });
        });
        if modal.should_close() {
            answer = Some(Answer::Cancel);
        }
        let go = match answer {
            None => {
                self.leaving = Some(question);
                return;
            }
            // (a value being typed is one of the edits)
            Some(Answer::Save) => self.confirm_edit() && self.save_edits(),
            Some(Answer::Discard) => {
                self.pending_edits.clear();
                self.editing = None;
                true
            }
            Some(Answer::Cancel) => false,
        };
        if go {
            self.leave(question.to, ctx);
        } else {
            self.focus_back = question.return_focus;
        }
    }
}
