//! exiftool-rs GUI — metadata viewer/editor with egui, on the port: the
//! root crate's GUI (src/gui.rs) over the API facade, so what it shows is
//! ExifTool's own, tag descriptions and values in the chosen language
//! included (ExifTool's `Lang` option).
//!
//! Build: cargo build --release --features gui --bin exiftool-rs-gui
//! Run:   ./target/release/exiftool-rs-gui [-lang LANG] [FILE_OR_DIR]
//!
//! Keyboard: Tab / Shift+Tab move between the controls and the values,
//! Enter (or Space) on an editable value edits it, Enter confirms and
//! Escape cancels; Ctrl+O opens a file, Ctrl+S saves; Alt+Left / Alt+Right
//! (or Left / Right, Home / End when nothing has the focus) go through the
//! files of the folder. The picture opens a larger preview (a click, or
//! Enter): Left / Right go through the files there too, Escape closes it.
//!
//! Edits not saved are never lost without asking (unsaved.rs), and saving
//! keeps the original of the file beside it, as `FILE_original`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// See the rusty_alloc-api entry in Cargo.toml.
#[cfg(feature = "rusty-alloc")]
#[global_allocator]
static GLOBAL: rusty_alloc_api::RustyAlloc = rusty_alloc_api::RustyAlloc;

#[cfg(feature = "gui")]
mod i18n;
#[cfg(feature = "gui")]
mod preview;
#[cfg(feature = "gui")]
mod settings;
#[cfg(feature = "gui")]
mod theme;
#[cfg(feature = "gui")]
mod unsaved;
#[cfg(feature = "gui")]
mod update;

#[cfg(feature = "gui")]
fn main() {
    use eframe::egui;

    let args: Vec<String> = std::env::args().collect();
    let mut initial_path: Option<String> = None;
    let mut forced_lang: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-lang" => {
                if i + 1 < args.len() {
                    i += 1;
                    forced_lang = Some(args[i].clone());
                }
            }
            arg if !arg.starts_with('-') => {
                initial_path = Some(arg.to_string());
            }
            _ => {}
        }
        i += 1;
    }

    // Load window icon from embedded PNG
    let icon_data = include_bytes!("../../../assets/icon.png");
    let icon = image::load_from_memory(icon_data)
        .map(|img| {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            egui::IconData {
                rgba: rgba.into_raw(),
                width: w,
                height: h,
            }
        })
        .ok();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("exiftool-rs")
        .with_inner_size([820.0, 760.0])
        .with_min_inner_size([480.0, 400.0])
        .with_drag_and_drop(true);

    if let Some(icon) = icon {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let _ = eframe::run_native(
        "exiftool-rs",
        options,
        Box::new(move |cc| {
            let mut app = App::new(initial_path, forced_lang);
            app.updater = Some(update::start(&cc.egui_ctx, app.check_updates));
            Ok(Box::new(app))
        }),
    );
}

#[cfg(not(feature = "gui"))]
fn main() {
    eprintln!(
        "GUI not available. Build with: cargo build --release --features gui --bin exiftool-rs-gui"
    );
    std::process::exit(1);
}

#[cfg(feature = "gui")]
use eframe::egui;

#[cfg(feature = "gui")]
use egui::{Align, Layout, RichText, Role, WidgetInfo};

#[cfg(feature = "gui")]
use exiftool_rs::{ExifTool, Options, Tag};

#[cfg(feature = "gui")]
use preview::Picture;

#[cfg(feature = "gui")]
use theme::Palette;

#[cfg(feature = "gui")]
use unsaved::Leave;

/// The mark before an editable value, and before a value edited and not
/// saved yet (the color is not the only cue: color-blind users see the
/// mark, screen readers say the state).
#[cfg(feature = "gui")]
const EDITABLE_MARK: &str = "✏";
#[cfg(feature = "gui")]
const MODIFIED_MARK: &str = "●";

/// The thumbnail strip: the size of a cell, and the space under the cells
/// for the scroll bar.
#[cfg(feature = "gui")]
const STRIP_CELL: egui::Vec2 = egui::vec2(92.0, 70.0);
#[cfg(feature = "gui")]
const STRIP_BAR: f32 = 10.0;

/// The narrowest window with a picture beside the tags.
#[cfg(feature = "gui")]
const PREVIEW_MIN_WINDOW: f32 = 640.0;

#[cfg(feature = "gui")]
struct App {
    et: ExifTool,
    /// All files in current folder
    files: Vec<std::path::PathBuf>,
    /// The extensions looked up so far: whether a folder's files that have
    /// it are gone through
    listed: std::collections::HashMap<String, bool>,
    /// Current file index
    current: usize,
    /// Extracted tags for current file
    tags: Vec<Tag>,
    /// Grouped tags (group_name, tags)
    groups: Vec<(String, Vec<Tag>)>,
    /// App icon texture for welcome screen
    icon_texture: Option<egui::TextureHandle>,
    /// Show About dialog
    show_about: bool,
    /// Looks for a newer release (none in the tests: they stay off the net)
    updater: Option<app_update::Updater>,
    /// Look for it at each start (a setting)
    check_updates: bool,
    /// The new version was started, once: this one closes
    restarted: bool,
    /// Pending edits: (tag_name, new_value)
    pending_edits: Vec<(String, String)>,
    /// Edit popup state
    editing: Option<EditState>,
    /// Asks about the edits not saved, before going where they would be lost
    leaving: Option<unsaved::Question>,
    /// What had the focus before that question, to give it back
    focus_back: Option<egui::Id>,
    /// Current language
    lang: String,
    /// Available languages
    languages: Vec<(&'static str, &'static str)>,
    /// Status message
    status: String,
    /// The pictures of the files
    previews: preview::Loader,
    /// Show the larger preview of the current file
    show_preview: bool,
    /// The file the thumbnail strip was last scrolled to
    strip_at: Option<usize>,
    /// Whether fonts and visuals have been configured
    fonts_configured: bool,
    /// Writable tags for current file type (None = any tag writable)
    writable_tags: Option<Option<std::collections::HashSet<&'static str>>>,
    /// Whether window needs auto-resize after loading tags
    needs_resize: bool,
    /// Flash feedback timer (for copy/save button visual confirmation)
    flash_until: Option<std::time::Instant>,
    /// System, light or dark (kept in the settings)
    theme: egui::ThemePreference,
    /// The theme preference last given to egui
    applied_theme: Option<egui::ThemePreference>,
    /// The window title last sent (it names the file, for screen readers too)
    window_title: String,
    /// The value cell to give the keyboard focus back to (after the edit
    /// dialog closes)
    refocus: Option<egui::Id>,
    /// The width of the end of the toolbar (language, theme, About) in the
    /// last frame, to put it at the end with its controls in reading order
    toolbar_end_width: f32,
}

#[cfg(feature = "gui")]
struct EditState {
    tag_name: String,
    description: String,
    original_value: String,
    new_value: String,
    /// The text field has been given the focus
    focused: bool,
    /// The value cell the edit was started from
    return_focus: Option<egui::Id>,
}

/// Whether `new`, typed over the date `original`, is not a date written year
/// first. ExifTool takes the numbers of a date in that order whatever they
/// are: "02.01.2020 03:04:05" would be saved as 2020:03:04 05:00:00. What
/// else it wants of a date (a time or none) it says itself.
#[cfg(feature = "gui")]
fn misread_date(original: &str, new: &str) -> bool {
    /// The numbers of a date and time, when it is written year first.
    fn numbers(s: &str) -> Option<Vec<u32>> {
        let bytes = s.as_bytes();
        let digits = |r: std::ops::Range<usize>| s.get(r).filter(|d| d.bytes().all(|b| b.is_ascii_digit()))?.parse::<u32>().ok();
        let mut out = vec![digits(0..4)?];
        // (the separators ExifTool's users write: 2020:01:02, 2020-01-02...)
        let mut at = 4;
        while out.len() < 6 && at < bytes.len() {
            let separators: &[u8] = match out.len() {
                1 | 2 => b":-/.",
                3 => b" T",
                _ => b":",
            };
            if !separators.contains(&bytes[at]) {
                break;
            }
            out.push(digits(at + 1..at + 3)?);
            at += 3;
        }
        // (then a fraction of a second or a time zone, no more digits)
        (out.len() >= 3 && !bytes.get(at).is_some_and(u8::is_ascii_digit)).then_some(out)
    }
    let new = new.trim();
    if numbers(original).is_none() || new.is_empty() || new.eq_ignore_ascii_case("now") {
        return false;
    }
    let Some(n) = numbers(new) else { return true };
    let at_most = |i: usize, max: u32| n.get(i).is_none_or(|&v| v <= max);
    !(at_most(1, 12) && at_most(2, 31) && at_most(3, 23) && at_most(4, 59) && at_most(5, 59))
}

#[cfg(feature = "gui")]
fn theme_from_name(name: &str) -> Option<egui::ThemePreference> {
    match name {
        "system" => Some(egui::ThemePreference::System),
        "light" => Some(egui::ThemePreference::Light),
        "dark" => Some(egui::ThemePreference::Dark),
        _ => None,
    }
}

#[cfg(feature = "gui")]
impl App {
    fn new(initial_path: Option<String>, forced_lang: Option<String>) -> Self {
        let saved = settings::Settings::load();
        let lang = forced_lang
            .or_else(|| {
                saved
                    .lang
                    .clone()
                    .filter(|l| i18n::AVAILABLE_LANGUAGES.iter().any(|(c, _)| c == l))
            })
            .unwrap_or_else(i18n::detect_system_language);
        let theme = saved
            .theme
            .as_deref()
            .and_then(theme_from_name)
            .unwrap_or(egui::ThemePreference::System);
        let mut app = Self {
            // tag descriptions and values in the language, by ExifTool
            et: ExifTool::with_options(Self::options(&lang)),
            files: Vec::new(),
            listed: std::collections::HashMap::new(),
            current: 0,
            tags: Vec::new(),
            groups: Vec::new(),
            icon_texture: None,
            show_about: false,
            updater: None,
            check_updates: saved.check_updates.unwrap_or(true),
            restarted: false,
            pending_edits: Vec::new(),
            editing: None,
            leaving: None,
            focus_back: None,
            lang,
            languages: i18n::AVAILABLE_LANGUAGES.to_vec(),
            status: String::new(),
            previews: preview::Loader::default(),
            show_preview: false,
            strip_at: None,
            fonts_configured: false,
            writable_tags: None,
            needs_resize: false,
            flash_until: None,
            theme,
            applied_theme: None,
            window_title: String::new(),
            refocus: None,
            toolbar_end_width: 0.0,
        };

        app.status = i18n::ui_text(&app.lang, "drop_start").to_string();

        if let Some(path) = initial_path {
            let p = std::path::Path::new(&path);
            if p.is_dir() {
                app.open_folder(p);
            } else if p.is_file() {
                app.open_file(p);
            }
        }

        app
    }

    fn open_file(&mut self, path: &std::path::Path) {
        self.show_files(vec![path.to_path_buf()], 0);
    }

    /// Opens a file picked, or dropped on the window, with the others of its
    /// folder to go through. It is the one shown, and edited, whatever its
    /// type: a file the folder is not gone through for is added to them.
    fn open_in_folder(&mut self, path: &std::path::Path) {
        let mut files = path.parent().map(|folder| self.files_of(folder)).unwrap_or_default();
        let at = files.iter().position(|f| f == path).unwrap_or_else(|| {
            let at = files.partition_point(|f| f.as_path() < path);
            files.insert(at, path.to_path_buf());
            at
        });
        self.show_files(files, at);
    }

    fn open_folder(&mut self, path: &std::path::Path) {
        let files = self.files_of(path);
        self.show_files(files, 0);
    }

    /// Shows a file among those to go through.
    fn show_files(&mut self, files: Vec<std::path::PathBuf>, current: usize) {
        self.files = files;
        self.strip_at = None;
        self.current = current;
        if !self.files.is_empty() {
            self.load_current();
        } else {
            self.status = i18n::ui_text(&self.lang, "no_files").to_string();
        }
    }

    /// The files of a folder to go through, in order.
    fn files_of(&mut self, folder: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|ext| self.is_listed(ext)))
            .collect();
        files.sort();
        files
    }

    /// Whether a folder's files with this extension are gone through: the
    /// pictures, videos and sounds ExifTool knows, PDF and EPS documents,
    /// and metadata files (XMP, MIE, EXV); not what it reads of the rest
    /// (archives, texts, programs...).
    fn is_listed(&mut self, ext: &str) -> bool {
        use exiftool_rs::file_type::{detect_from_extension, FileType};
        *self.listed.entry(ext.to_lowercase()).or_insert_with_key(|ext| {
            let listed = |t: FileType| {
                matches!(t.mime_type().split('/').next(), Some("image" | "video" | "audio"))
                    // (of the type `application`)
                    || matches!(t.code(), "PSD" | "EIP" | "MIFF" | "DICOM" | "MXF" | "RM" | "PDF" | "EPS" | "XMP" | "MIE" | "EXV")
            };
            let mut types = FileType::all().iter().copied().filter(|t| t.extensions().contains(&ext.as_str())).peekable();
            if types.peek().is_some() {
                types.any(listed)
            } else {
                // (ExifTool's own list has more, and takes an interpreter)
                detect_from_extension(ext).is_some_and(listed)
            }
        })
    }

    /// Opens a file picked in the file dialog.
    fn pick_file(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new().pick_file() {
            self.leave(Leave::Open(path), ctx);
        }
    }

    fn pick_folder(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new().pick_folder() {
            self.leave(Leave::Open(path), ctx);
        }
    }

    fn load_current(&mut self) {
        if self.current >= self.files.len() {
            return;
        }
        let path = self.files[self.current].clone();
        self.pending_edits.clear();
        self.editing = None;

        // Detect file type for writable tags
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        self.writable_tags = if let Some(ft) = exiftool_rs::file_type::detect_from_extension(ext) {
            Some(ExifTool::writable_tags(ft))
        } else {
            Some(Some(std::collections::HashSet::new()))
        };

        self.read_tags();
    }

    /// Read the current file's tags, in the current language.
    fn read_tags(&mut self) {
        let Some(path) = self.files.get(self.current).cloned() else {
            return;
        };
        match self.et.extract_info(path.to_str().unwrap_or("")) {
            Ok(tags) => {
                self.tags = tags;
                self.build_groups();
                self.needs_resize = true;
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let count = self.tags.len();
                self.status = format!("{} tags | {}", count, name);
            }
            Err(e) => {
                self.tags.clear();
                self.groups.clear();
                self.status = format!("{}: {}", i18n::ui_text(&self.lang, "error"), e);
            }
        }
    }

    /// One section per family-0 group, in order of first appearance. ExifTool
    /// lists tags in file order, so a group's tags need not be consecutive
    /// (EXIF, MakerNotes, EXIF again...).
    fn build_groups(&mut self) {
        let mut groups: Vec<(String, Vec<Tag>)> = Vec::new();
        for tag in &self.tags {
            let grp = &tag.group.family0;
            match groups.iter_mut().find(|(g, _)| g == grp) {
                Some((_, tags)) => tags.push(tag.clone()),
                None => groups.push((grp.clone(), vec![tag.clone()])),
            }
        }
        self.groups = groups;
    }

    fn navigate(&mut self, delta: isize, ctx: &egui::Context) {
        if let Some(index) = self.current.checked_add_signed(delta) {
            self.go_to(index, ctx);
        }
    }

    fn go_to(&mut self, index: usize, ctx: &egui::Context) {
        if index < self.files.len() && index != self.current {
            self.leave(Leave::File(index), ctx);
        }
    }

    /// The facade's options for a GUI language: ExifTool's `Lang`. A file
    /// saved has its original kept, as the application keeps it.
    fn options(lang: &str) -> Options {
        Options {
            lang: i18n::exiftool_lang(lang),
            keep_original: true,
            ..Options::default()
        }
    }

    fn set_language(&mut self, lang: &str) {
        self.lang = lang.to_string();
        // ExifTool translates as it reads: read the file again in the new
        // language (pending edits are kept, as before)
        self.et = ExifTool::with_options(Self::options(lang));
        self.read_tags();
    }

    /// The settings file, from what the toolbar shows now.
    fn save_settings(&self) {
        settings::Settings {
            theme: Some(self.theme.name().to_string()),
            lang: Some(self.lang.clone()),
            check_updates: Some(self.check_updates),
        }
        .save();
    }

    /// The tag's description: ExifTool's `GetDescription`, already in the
    /// current language (the ExifTool reading the file has its `Lang`).
    fn translate<'a>(&'a self, _tag_name: &str, description: &'a str) -> &'a str {
        description
    }

    /// The tag's printed value: ExifTool's PrintConv, already localized
    /// as ExifTool localizes it (in a standalone XMP file, only the XMP and
    /// Composite values, as ExifTool reads the rest without PrintConv).
    fn translate_value(&self, _group0: &str, _group1: &str, _tag_name: &str, value: &str) -> String {
        value.to_string()
    }

    fn is_tag_writable(&self, tag_name: &str) -> bool {
        match &self.writable_tags {
            None => false,      // no file loaded
            Some(None) => true, // open-ended format (PNG, FLAC, MKV...)
            Some(Some(set)) => set.contains(tag_name.to_lowercase().as_str()),
        }
    }

    /// Arabic is written right to left: the table and the bars are mirrored.
    fn is_rtl(&self) -> bool {
        self.lang == "ar"
    }

    fn text(&self, key: &'static str) -> &'static str {
        i18n::ui_text(&self.lang, key)
    }

    /// What a screen reader says for a value cell: the description and the
    /// value (the name), and whether it can be edited (the description).
    fn accessible_value(&self, description: &str, value: &str, writable: bool, edited: bool) -> (String, String) {
        let name = format!("{description}: {value}");
        let state = match (writable, edited) {
            (_, true) => format!("{}, {}", self.text("modified"), self.text("editable")),
            (true, false) => self.text("editable").to_string(),
            (false, false) => self.text("read_only_short").to_string(),
        };
        (name, state)
    }

    /// The Save button and Ctrl+S: write the pending edits to the file.
    /// Those ExifTool refuses stay pending. Returns whether there are none.
    fn save_edits(&mut self) -> bool {
        if self.pending_edits.is_empty() {
            return true;
        }
        let Some(path) = self.files.get(self.current) else {
            return false;
        };
        let path = path.clone();
        let path_str = path.to_string_lossy().to_string();
        // (in the current language: ExifTool takes the values back in the
        // language it shows them in)
        let mut et = ExifTool::with_options(Self::options(&self.lang));
        for (tag, value) in &self.pending_edits {
            et.set_new_value(tag, Some(value));
        }
        match et.write_info(&path_str, &path_str) {
            Ok(saved) => {
                let n = self.pending_edits.len();
                let warnings = et.write_warnings();
                let refused = if warnings.is_empty() || saved as usize >= n { Vec::new() } else { self.refused_edits(&path) };
                self.previews.invalidate(&path);
                self.load_current();
                self.pending_edits = refused;
                if warnings.is_empty() {
                    self.status = format!("{} {}", n, self.text("saved"));
                    self.flash_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(1500));
                    // (where the file as it was is)
                    let original = format!("{}_original", path.file_name().unwrap_or_default().to_string_lossy());
                    if path.with_file_name(&original).exists() {
                        self.status += &format!(" | {}: {}", self.text("original"), original);
                    }
                    true
                } else {
                    // (some may not be saved: ExifTool says which, and why)
                    self.status = format!("{} {} — {}", saved, self.text("saved"), warnings.join("; "));
                    self.pending_edits.is_empty()
                }
            }
            Err(e) => {
                // (ExifTool's reason, when it gave one)
                let warnings = et.write_warnings();
                let reason = if warnings.is_empty() { e.to_string() } else { warnings.join("; ") };
                self.status = format!("{}: {}", self.text("save_error"), reason);
                false
            }
        }
    }

    /// The pending edits ExifTool refuses, after a save that took only some
    /// of them: each is written again on its own. One the file has already
    /// changes nothing; one that cannot be written is an error.
    fn refused_edits(&self, path: &std::path::Path) -> Vec<(String, String)> {
        let refused = |(tag, value): &&(String, String)| {
            let mut et = ExifTool::with_options(Self::options(&self.lang));
            et.set_new_value(tag, Some(value));
            et.write_info(path, path).is_err()
        };
        self.pending_edits.iter().filter(refused).cloned().collect()
    }

    fn copy_all(&mut self, ctx: &egui::Context) {
        let text: String = self
            .tags
            .iter()
            .map(|t| format!("{}: {}", t.name, t.print_value))
            .collect::<Vec<_>>()
            .join("\n");
        ctx.copy_text(text);
        self.status = self.text("copied").to_string();
        self.flash_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(1500));
    }

    /// The fonts, from noto-fonts-dl: Noto Sans, the Noto fonts of the
    /// CJK, Arabic, Devanagari and Bengali scripts, Noto Sans Symbols 2,
    /// then Noto Color Emoji, and egui's own fonts last (all downloaded at
    /// build time). The symbols come before the emoji so that the marks
    /// drawn in a palette color (✏ ✔ ◀ ▶) stay monochrome, in that color;
    /// only the pictographs Symbols 2 does not have (🌐 ⚙ 🌞 🌙) are drawn
    /// as color emoji.
    fn font_definitions() -> egui::FontDefinitions {
        noto_fonts_dl::egui::FontSetup::new().emoji_first(false).build()
    }

    /// The keyboard shortcuts that are not a widget's own.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let dialog_open = self.editing.is_some() || self.show_about || self.leaving.is_some();
        // (in the preview the arrows are the files', whatever has the focus)
        let preview_open = self.show_preview;
        let nothing_focused = preview_open || ctx.memory(|m| m.focused()).is_none();
        let (mut open, mut save, mut step, mut jump) = (false, false, 0isize, None);
        ctx.input_mut(|i| {
            if dialog_open {
                return;
            }
            if !preview_open {
                open = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::O));
                save = i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::S));
            }
            if i.consume_key(Modifiers::ALT, Key::ArrowLeft) {
                step = -1;
            }
            if i.consume_key(Modifiers::ALT, Key::ArrowRight) {
                step = 1;
            }
            if nothing_focused && i.modifiers.is_none() {
                if i.key_pressed(Key::ArrowLeft) {
                    step = -1;
                }
                if i.key_pressed(Key::ArrowRight) {
                    step = 1;
                }
                if i.key_pressed(Key::Home) {
                    jump = Some(0);
                }
                if i.key_pressed(Key::End) {
                    jump = Some(usize::MAX);
                }
            }
        });
        // (in Arabic the arrows point the other way)
        if self.is_rtl() {
            step = -step;
        }
        if step != 0 {
            self.navigate(step, ctx);
        }
        match jump {
            Some(0) => self.go_to(0, ctx),
            Some(_) => self.go_to(self.files.len().saturating_sub(1), ctx),
            None => {}
        }
        if save {
            self.save_edits();
        }
        if open {
            self.pick_file(ctx);
        }
    }

    /// A row of a bar: as high as a button, laid out from the start side
    /// (the right in Arabic). `with_layout` would take the whole height.
    fn bar_row<R>(ui: &mut egui::Ui, rtl: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
        let layout = if rtl {
            Layout::right_to_left(Align::Center)
        } else {
            Layout::left_to_right(Align::Center)
        };
        let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, layout, add).inner
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let ctx = ui.ctx().clone();
        let rtl = self.is_rtl();
        let with_shortcut = |text: &str, key: Key| {
            format!("{} ({})", text, ctx.format_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, key)))
        };
        let mut wrap = false;
        ui.add_space(4.0);
        Self::bar_row(ui, rtl, |ui| {
            if ui
                .button(self.text("open"))
                .on_hover_text(with_shortcut(self.text("tooltip_open"), Key::O))
                .clicked()
            {
                self.pick_file(&ctx);
            }
            if ui
                .button(self.text("folder"))
                .on_hover_text(self.text("tooltip_folder"))
                .clicked()
            {
                self.pick_folder(&ctx);
            }
            ui.separator();
            if ui
                .add_enabled(!self.tags.is_empty(), egui::Button::new(self.text("copy")))
                .on_hover_text(self.text("tooltip_copy"))
                .clicked()
            {
                self.copy_all(&ctx);
            }
            let pending = self.pending_edits.len();
            let save_label = if pending > 0 {
                format!("{} ({})", self.text("save"), pending)
            } else {
                self.text("save").to_string()
            };
            if ui
                .add_enabled(pending > 0, egui::Button::new(save_label))
                .on_hover_text(with_shortcut(self.text("tooltip_save"), Key::S))
                .on_disabled_hover_text(self.text("tooltip_save"))
                .clicked()
            {
                self.save_edits();
            }

            // the end of the bar, on the same row if it fits, else on a row
            // of its own
            if ui.available_width() >= self.toolbar_end_width {
                self.toolbar_end(ui);
            } else {
                wrap = true;
            }
        });
        if wrap {
            Self::bar_row(ui, rtl, |ui| self.toolbar_end(ui));
        }
        ui.add_space(2.0);
    }

    /// The language and theme selectors and About, at the end of the
    /// toolbar, added in reading order (and so in Tab order) after a space
    /// as wide as what they leave.
    fn toolbar_end(&mut self, ui: &mut egui::Ui) {
        let spare = ui.available_width() - self.toolbar_end_width;
        if spare > 0.0 {
            ui.add_space(spare);
        }
        let group = ui.scope(|ui| {
        // Language selector (each language by its own name, and in
        // its own language for a screen reader)
        let current_name = self
            .languages
            .iter()
            .find(|(c, _)| *c == self.lang)
            .map(|(_, n)| *n)
            .unwrap_or("English");
        let mut new_lang: Option<&str> = None;
        let combo = egui::ComboBox::from_id_salt("language")
            .selected_text(format!("🌐 {current_name}"))
            .height(f32::INFINITY)
            .show_ui(ui, |ui| {
                for (code, name) in &self.languages {
                    let r = ui.selectable_label(self.lang == *code, *name);
                    ui.ctx().accesskit_node_builder(r.id, |node| {
                        node.set_language(i18n::bcp47(code));
                    });
                    if r.clicked() {
                        new_lang = Some(code);
                    }
                }
            })
            .response
            .on_hover_text(self.text("language"));
        // (the value without the globe, which a screen reader would read)
        ui.ctx().accesskit_node_builder(combo.id, |node| node.set_value(current_name));
        if let Some(l) = new_lang {
            if l != self.lang {
                self.set_language(l);
                self.save_settings();
            }
        }

        // Theme selector
        let mut theme = self.theme;
        let theme_name = |t: egui::ThemePreference| match t {
            egui::ThemePreference::System => self.text("theme_system"),
            egui::ThemePreference::Light => self.text("theme_light"),
            egui::ThemePreference::Dark => self.text("theme_dark"),
        };
        // (all three color emoji: "☀" and "💻" are in Noto Sans Symbols 2,
        // which comes first, so they would be drawn monochrome next to a
        // color moon)
        let theme_icon = |t: egui::ThemePreference| match t {
            egui::ThemePreference::System => "⚙",
            egui::ThemePreference::Light => "🌞",
            egui::ThemePreference::Dark => "🌙",
        };
        let combo = egui::ComboBox::from_id_salt("theme")
            .selected_text(format!("{} {}", theme_icon(theme), theme_name(theme)))
            .show_ui(ui, |ui| {
                for t in [
                    egui::ThemePreference::System,
                    egui::ThemePreference::Light,
                    egui::ThemePreference::Dark,
                ] {
                    let selected = theme == t;
                    let r = ui.selectable_value(&mut theme, t, format!("{} {}", theme_icon(t), theme_name(t)));
                    r.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, theme_name(t)));
                }
            })
            .response
            .on_hover_text(self.text("theme"));
        ui.ctx().accesskit_node_builder(combo.id, |node| node.set_value(theme_name(self.theme)));
        if theme != self.theme {
            self.theme = theme;
            self.save_settings();
        }

        let about = match self.updater.as_ref().and_then(|u| u.state().release().cloned()) {
            Some(release) => RichText::new(self.text("update_out").replace("{version}", &release.version)).strong(),
            None => RichText::new(self.text("about")),
        };
        if ui.button(about).clicked() {
            self.show_about = true;
        }
        });
        let width = group.response.rect.width() + ui.spacing().item_spacing.x;
        if (width - self.toolbar_end_width).abs() > 0.5 {
            self.toolbar_end_width = width;
            ui.ctx().request_repaint();
        }
    }

    fn navigation_bar(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let rtl = self.is_rtl();
        ui.add_space(4.0);
        Self::bar_row(ui, rtl, |ui| {
            let several = self.files.len() > 1;
            // the arrows point the way the files go: right to left in Arabic
            let (prev_icon, next_icon) = if rtl { ("▶", "◀") } else { ("◀", "▶") };
            let arrow = |ui: &mut egui::Ui, icon: &str, enabled: bool, name: &'static str| {
                let r = ui.add_enabled(enabled, egui::Button::new(icon).min_size(egui::vec2(28.0, 0.0)));
                // the icon is no name: say what the button does
                r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
                r.on_hover_text(name).on_disabled_hover_text(name).clicked()
            };
            if several && arrow(ui, prev_icon, self.current > 0, self.text("prev_file")) {
                self.navigate(-1, ui.ctx());
            }
            let filename = self
                .files
                .get(self.current)
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            ui.label(RichText::new(filename).strong());
            if several {
                ui.label(RichText::new(format!("{} / {}", self.current + 1, self.files.len())).color(pal.muted));
            }
            if several && arrow(ui, next_icon, self.current + 1 < self.files.len(), self.text("next_file")) {
                self.navigate(1, ui.ctx());
            }
        });
        // the legend of the marks (a word and a mark, not a color)
        Self::bar_row(ui, rtl, |ui| {
            let mut legend = egui::text::LayoutJob::default();
            let style = ui.style().clone();
            RichText::new(format!("{EDITABLE_MARK}  ")).color(pal.writable).append_to(
                &mut legend,
                &style,
                egui::FontSelection::Default,
                Align::Center,
            );
            RichText::new(self.text("editable_legend")).color(pal.muted).append_to(
                &mut legend,
                &style,
                egui::FontSelection::Default,
                Align::Center,
            );
            ui.label(legend);
        });
        ui.add_space(2.0);
    }

    fn status_bar(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let flashing = self.flash_until.is_some_and(|t| t > std::time::Instant::now());
        if flashing {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        Self::bar_row(ui, self.is_rtl(), |ui| {
            if flashing {
                ui.label(RichText::new(format!("✔ {}", self.status)).color(pal.success).strong());
            } else {
                ui.label(&self.status);
            }
            if !self.pending_edits.is_empty() {
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "{} {} {}",
                        MODIFIED_MARK,
                        self.pending_edits.len(),
                        self.text("pending")
                    ))
                    .color(pal.modified),
                );
            }
        });
    }

    fn welcome(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.25).max(16.0));
            self.logo(ui, 96.0);
            ui.add_space(12.0);
            ui.label(RichText::new(self.text("welcome_title")).size(24.0).strong());
            ui.add_space(8.0);
            for line in self.text("welcome").split("\\n") {
                ui.label(RichText::new(line).color(pal.muted).size(15.0));
            }
        });
    }

    /// The application's icon. It is drawn in black: on a dark theme it is
    /// shown on a light tile, or it would not be seen.
    fn logo(&self, ui: &mut egui::Ui, size: f32) {
        let Some(tex) = &self.icon_texture else {
            return;
        };
        let image = egui::Image::new((tex.id(), egui::vec2(size, size))).alt_text("exiftool-rs");
        let pad = size * 0.12;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size + 2.0 * pad, size + 2.0 * pad), egui::Sense::hover());
        if ui.visuals().dark_mode {
            ui.painter().rect_filled(rect, size * 0.18, egui::Color32::from_gray(230));
        }
        ui.put(rect.shrink(pad), image);
    }

    /// The largest rectangle of the texture's proportions in `area`, in its
    /// middle; a small picture is not enlarged more than twice.
    fn fit(texture: &egui::TextureHandle, area: egui::Rect) -> egui::Rect {
        let size = texture.resolution_vec2();
        let scale = (area.width() / size.x).min(area.height() / size.y).min(2.0);
        egui::Rect::from_center_size(area.center(), size * scale)
    }

    fn paint_texture(painter: &egui::Painter, texture: &egui::TextureHandle, rect: egui::Rect) {
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        painter.image(texture.id(), rect, uv, egui::Color32::WHITE);
    }

    /// What is shown in place of a picture: "loading", or "no preview".
    fn no_picture(&self, ui: &mut egui::Ui, picture: &Picture, area: egui::Rect, pal: &Palette) {
        let text = match picture {
            Picture::Loading => self.text("loading"),
            _ => self.text("no_preview"),
        };
        ui.put(area, egui::Label::new(RichText::new(text).color(pal.muted)).wrap());
    }

    /// The current file's picture, beside the tags: a button that opens the
    /// larger preview.
    fn preview_panel(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let Some(path) = self.files.get(self.current).cloned() else {
            return;
        };
        ui.take_available_space();
        let area = ui.max_rect().shrink2(egui::vec2(0.0, 6.0));
        let picture = self.previews.large(&path);
        let Picture::Ready(texture) = &picture else {
            let area = egui::Rect::from_min_size(area.min, egui::vec2(area.width(), area.height().min(160.0)));
            self.no_picture(ui, &picture, area, pal);
            return;
        };
        // (at the top of the panel, level with the first tags)
        let mut rect = Self::fit(texture, area);
        rect = rect.translate(egui::vec2(0.0, area.top() - rect.top()));
        let response = ui.interact(rect, Self::preview_id(), egui::Sense::click());
        let name = format!("{}: {}", self.text("preview"), path.file_name().unwrap_or_default().to_string_lossy());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
        Self::paint_texture(ui.painter(), texture, rect);
        if ui.memory(|m| m.has_focus(response.id)) {
            let stroke = egui::Stroke::new(2.0, ui.visuals().selection.stroke.color);
            ui.painter().rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Outside);
        }
        if self.refocus == Some(response.id) {
            response.request_focus();
            self.refocus = None;
        }
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(self.text("preview"));
        if response.clicked() {
            self.show_preview = true;
        }
    }

    /// The picture's button in the panel (to give the focus back to when
    /// the preview closes).
    fn preview_id() -> egui::Id {
        egui::Id::unique("preview_picture")
    }

    /// The thumbnails of the folder's files, a click goes to the file.
    /// Returns the files in view, whose thumbnails are needed. The cells
    /// are not in the Tab order (there may be thousands: the arrow keys and
    /// the navigation bar go through the files).
    fn filmstrip(&mut self, ui: &mut egui::Ui, pal: &Palette) -> Vec<std::path::PathBuf> {
        let n = self.files.len();
        let rtl = self.is_rtl();
        let mut visible = Vec::new();
        let mut clicked = None;
        // (the wheel scrolls it, though it only goes sideways)
        ui.style_mut().always_scroll_the_only_direction = true;
        egui::ScrollArea::horizontal().auto_shrink(false).max_height(STRIP_CELL.y + STRIP_BAR).show_viewport(ui, |ui, view| {
            let origin = ui.max_rect().min;
            ui.set_width(STRIP_CELL.x * n as f32);
            ui.set_height(STRIP_CELL.y + STRIP_BAR);
            // the file of a place in the strip, and back (from the right in
            // Arabic)
            let mirrored = |i: usize| if rtl { n - 1 - i } else { i };
            let cell = |i: usize| egui::Rect::from_min_size(origin + egui::vec2(mirrored(i) as f32 * STRIP_CELL.x, 0.0), STRIP_CELL);
            let first = (view.min.x / STRIP_CELL.x).floor().max(0.0) as usize;
            let last = ((view.max.x / STRIP_CELL.x).ceil().max(0.0) as usize).min(n);
            for i in (first..last).map(mirrored) {
                let path = &self.files[i];
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let current = i == self.current;
                let rect = cell(i).shrink(2.0);
                let response = ui.interact(rect, ui.scope_id().with(("thumbnail", i)), egui::Sense::CLICK);
                response.widget_info(|| WidgetInfo::selected(Role::Button, true, current, &name));
                let visuals = ui.visuals();
                let fill = if response.hovered() { visuals.widgets.hovered.weak_bg_fill } else { visuals.faint_bg_color };
                let selection = visuals.selection.stroke.color;
                ui.painter().rect_filled(rect, 3.0, fill);
                match self.previews.thumb(path) {
                    Picture::Ready(texture) => Self::paint_texture(ui.painter(), &texture, Self::fit(&texture, rect.shrink(3.0))),
                    // the file's type, for want of a picture
                    Picture::Missing => {
                        let ext = path.extension().unwrap_or_default().to_string_lossy().to_uppercase();
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, ext, egui::FontId::proportional(13.0), pal.muted);
                    }
                    Picture::Loading => {
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "…", egui::FontId::proportional(13.0), pal.muted);
                    }
                }
                if current {
                    ui.painter().rect_stroke(rect, 3.0, egui::Stroke::new(2.0, selection), egui::StrokeKind::Inside);
                }
                if response.on_hover_text(name.as_ref()).clicked() {
                    clicked = Some(i);
                }
                visible.push(path.clone());
            }
            if self.strip_at != Some(self.current) {
                self.strip_at = Some(self.current);
                ui.scroll_to_rect(cell(self.current), Some(Align::Center));
            }
        });
        if let Some(i) = clicked {
            self.go_to(i, ui.ctx());
        }
        visible
    }

    /// The current file's picture over the window.
    fn preview_dialog(&mut self, ctx: &egui::Context, pal: &Palette) {
        if !self.show_preview {
            return;
        }
        let Some(path) = self.files.get(self.current).cloned() else {
            self.show_preview = false;
            return;
        };
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("preview")).show(ctx, |ui| {
            // (as large for every file, so that the window does not jump
            // from one to the next)
            let size = (ctx.content_rect().size() - egui::vec2(60.0, 110.0)).max(egui::vec2(200.0, 150.0));
            ui.set_width(size.x);
            let (area, response) = ui.allocate_exact_size(size, egui::Sense::hover());
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            match self.previews.large(&path) {
                Picture::Ready(texture) => {
                    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, &name));
                    Self::paint_texture(ui.painter(), &texture, Self::fit(&texture, area));
                }
                other => self.no_picture(ui, &other, area, pal),
            }
            ui.add_space(6.0);
            Self::bar_row(ui, self.is_rtl(), |ui| {
                if ui.button(self.text("close")).clicked() {
                    close = true;
                }
                ui.add(egui::Label::new(RichText::new(name.as_ref()).strong()).truncate());
                if self.files.len() > 1 {
                    ui.label(RichText::new(format!("{} / {}", self.current + 1, self.files.len())).color(pal.muted));
                }
            });
        });
        if close || modal.should_close() {
            self.show_preview = false;
            self.refocus = Some(Self::preview_id());
        }
    }

    /// The tag table: one collapsible section per group, a row per tag.
    fn tag_table(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let groups = std::mem::take(&mut self.groups);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (group_name, group_tags) in &groups {
                let header = egui::CollapsingHeader::new(
                    RichText::new(format!("{}  ({})", group_name, group_tags.len()))
                        .strong()
                        .size(15.0),
                )
                .id_salt(("group", group_name))
                .default_open(true);
                header.show(ui, |ui| {
                    let label_w = (ui.available_width() * 0.4).clamp(110.0, 320.0);
                    for (i, tag) in group_tags.iter().enumerate() {
                        ui.push_id((group_name, i), |ui| self.tag_row(ui, tag, i % 2 == 1, label_w, pal));
                    }
                });
                ui.add_space(6.0);
            }
        });
        self.groups = groups;
    }

    fn tag_row(&mut self, ui: &mut egui::Ui, tag: &Tag, striped: bool, label_w: f32, pal: &Palette) {
        let rtl = self.is_rtl();
        let (row_layout, align) = if rtl {
            (Layout::right_to_left(Align::TOP), Align::Max)
        } else {
            (Layout::left_to_right(Align::TOP), Align::Min)
        };
        let desc = self.translate(&tag.name, &tag.description).to_string();
        let edited = self.pending_edits.iter().find(|(n, _)| n == &tag.name).map(|(_, v)| v.clone());
        let display_value = edited.clone().unwrap_or_else(|| {
            self.translate_value(&tag.group.family0, &tag.group.family1, &tag.name, &tag.print_value)
        });
        let writable = self.is_tag_writable(&tag.name);
        let mark_w = 18.0;

        // painted under the row once its height is known
        let stripe_slot = ui.painter().add(egui::Shape::Noop);
        let highlight_slot = ui.painter().add(egui::Shape::Noop);

        let row = ui.with_layout(row_layout, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.allocate_ui_with_layout(egui::vec2(label_w, 0.0), Layout::top_down(align), |ui| {
                ui.set_width(label_w);
                ui.add(egui::Label::new(RichText::new(&desc).color(pal.label)).wrap());
            });
            // the mark: painted, not a widget (the value's own node says
            // the same to a screen reader)
            let (mark_rect, _) = ui.allocate_exact_size(egui::vec2(mark_w, ui.spacing().interact_size.y * 0.8), egui::Sense::hover());
            let mark = match (&edited, writable) {
                (Some(_), _) => Some((MODIFIED_MARK, pal.modified, 9.0)),
                (None, true) => Some((EDITABLE_MARK, pal.writable, 13.0)),
                (None, false) => None,
            };
            if let Some((m, color, size)) = mark {
                ui.painter().text(
                    mark_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    m,
                    egui::FontId::proportional(size),
                    color,
                );
            }
            let value_w = ui.available_width().max(40.0);
            ui.allocate_ui_with_layout(egui::vec2(value_w, 0.0), Layout::top_down(align), |ui| {
                ui.set_width(value_w);
                let mut text = RichText::new(display_value.as_str());
                text = match (&edited, writable) {
                    (Some(_), _) => text.color(pal.modified).italics(),
                    (None, true) => text.color(pal.writable),
                    (None, false) => text.color(pal.value),
                };
                // (an editable value is not selectable: a double-click
                // edits it rather than selecting a word)
                ui.add(egui::Label::new(text).wrap().selectable(!writable).sense(egui::Sense::click()))
            })
            .inner
        });
        let response = row.inner;

        // accessible name and state, before the tooltip (which would be
        // taken as the description otherwise)
        let (name, state) = self.accessible_value(&desc, &display_value, writable, edited.is_some());
        let role = if writable { Role::Button } else { Role::Label };
        response.widget_info(|| WidgetInfo::labeled(role, true, &name));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_description(state.clone());
            if writable {
                node.clear_value();
            } else {
                node.set_read_only();
            }
        });

        let visuals = ui.visuals().clone();
        let full = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), row.response.rect.y_range()).expand2(egui::vec2(0.0, 1.0));
        if striped {
            ui.painter().set(stripe_slot, egui::Shape::rect_filled(full, 0.0, theme::stripe(&visuals)));
        }
        let cell = response.rect.expand2(egui::vec2(4.0, 1.0));
        if writable && response.hovered() {
            ui.painter().set(highlight_slot, egui::Shape::rect_filled(cell, 3.0, visuals.widgets.hovered.weak_bg_fill));
        }
        // (the focus as egui keeps it: `has_focus` is also false while the
        // window itself is not focused)
        if ui.memory(|m| m.has_focus(response.id)) {
            // the keyboard focus, as a ring (egui draws none on a label)
            ui.painter().rect_stroke(cell, 3.0, egui::Stroke::new(2.0, visuals.selection.stroke.color), egui::StrokeKind::Outside);
        }
        if response.gained_focus() {
            response.scroll_to_me(None);
        }
        if self.refocus == Some(response.id) {
            response.request_focus();
            self.refocus = None;
        }

        // a double-click, or Enter / Space / a screen reader's "click"
        let activated = response.double_clicked()
            || (response.clicked() && !response.clicked_by(egui::PointerButton::Primary));
        let response = if writable {
            response.on_hover_text(self.text("editable_legend"))
        } else {
            response.on_hover_text(self.text("read_only"))
        };
        if writable && activated {
            self.editing = Some(EditState {
                tag_name: tag.name.clone(),
                description: desc,
                original_value: tag.print_value.clone(),
                new_value: display_value,
                focused: false,
                return_focus: Some(response.id),
            });
        }
    }

    fn edit_dialog(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(edit) = self.editing.as_mut() else {
            return;
        };
        let lang = self.lang.clone();
        let t = |key: &'static str| i18n::ui_text(&lang, key);
        let (mut commit, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("edit_value")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 80.0).clamp(240.0, 460.0));
            ui.label(RichText::new(format!("{} — {}", t("edit"), edit.description)).heading());
            ui.label(RichText::new(&edit.tag_name).color(pal.muted).monospace());
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{}:", t("original"))).color(pal.label));
                ui.label(RichText::new(&edit.original_value).color(pal.value));
            });
            ui.add_space(6.0);
            let field_label = ui.label(RichText::new(t("new_value")).color(pal.label));
            // (a border of its own: egui's light theme draws none, and the
            // white field would not stand out of the dialog)
            let frame = egui::Frame::new()
                .fill(ui.visuals().text_edit_bg_color())
                .stroke(egui::Stroke::new(1.0, pal.border))
                .corner_radius(3.0)
                .inner_margin(egui::Margin::symmetric(6, 4));
            let mut output = egui::TextEdit::singleline(&mut edit.new_value)
                .desired_width(f32::INFINITY)
                .frame(frame)
                .show(ui);
            if !edit.focused {
                // the value selected, so that typing replaces it
                let all = egui::text::CCursorRange::select_all_str(&edit.new_value);
                output.state.cursor.set_char_range(Some(all));
                output.state.store(ui.ctx(), output.response.response.id);
                output.response.response.request_focus();
                edit.focused = true;
            }
            let field = output.response.response.labelled_by(field_label.id);
            let valid = !misread_date(&edit.original_value, &edit.new_value);
            if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                commit = valid;
                if !valid {
                    field.request_focus();
                }
            }
            if !valid {
                ui.add_space(4.0);
                ui.colored_label(ui.visuals().error_fg_color, t("date_format").replace("{format}", "YYYY:MM:DD HH:MM:SS"));
            }
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(valid, egui::Button::new(t("ok"))).clicked() {
                    commit = true;
                }
                if ui.button(t("cancel")).clicked() {
                    cancel = true;
                }
            });
        });
        if modal.should_close() {
            cancel = true;
        }
        if commit {
            self.confirm_edit();
        } else if cancel {
            self.refocus = edit.return_focus;
            self.editing = None;
        }
    }

    /// The value typed in the edit dialog is one to save, and the dialog
    /// closes; a date misread stays there. True when no dialog is left.
    fn confirm_edit(&mut self) -> bool {
        let Some(edit) = self.editing.take_if(|e| !misread_date(&e.original_value, &e.new_value)) else {
            return self.editing.is_none();
        };
        self.refocus = edit.return_focus;
        self.pending_edits.retain(|(n, _)| n != &edit.tag_name);
        if edit.new_value != edit.original_value {
            self.pending_edits.push((edit.tag_name, edit.new_value));
        }
        true
    }

    fn about_dialog(&mut self, ctx: &egui::Context, pal: &Palette) {
        if !self.show_about {
            return;
        }
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("about")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.vertical_centered(|ui| {
                self.logo(ui, 64.0);
                ui.add_space(8.0);
                ui.label(RichText::new("exiftool-rs").size(20.0).strong());
                ui.label(format!("v{}", exiftool_rs::VERSION));
                ui.add_space(8.0);
                ui.label("A pure Rust reimplementation of ExifTool");
                ui.add_space(8.0);
                ui.label(
                    "This program is free software: you can redistribute it and/or modify it \
                     under the terms of the GNU General Public License as published by the Free \
                     Software Foundation, either version 3 of the License, or (at your option) \
                     any later version.",
                );
                ui.add_space(4.0);
                ui.label("This program is distributed WITHOUT ANY WARRANTY.");
                ui.add_space(4.0);
                ui.hyperlink_to("Full license text (GPLv3)", "https://www.gnu.org/licenses/gpl-3.0.html");
                ui.add_space(8.0);
                ui.separator();
                ui.label("Based on ExifTool by Phil Harvey");
                ui.hyperlink_to("exiftool.org", "https://exiftool.org/");
                ui.add_space(4.0);
                ui.hyperlink_to("GitHub", "https://github.com/Le-Syl21/exiftool-rs");
                ui.add_space(4.0);
                ui.hyperlink_to("Discord — community & support", "https://discord.gg/G7RY8dBCFz");
                ui.add_space(8.0);
                ui.separator();
                self.update_offer(ui, pal);
                self.update_choice(ui);
                ui.separator();
                ui.label(
                    RichText::new("Sylvain (project creator) + Claude (implementation)")
                        .small()
                        .color(pal.muted),
                );
                ui.add_space(8.0);
                let ok = ui.button(self.text("ok"));
                if ok.clicked() {
                    close = true;
                }
            });
        });
        if close || modal.should_close() {
            self.show_about = false;
        }
    }

    /// The whole window, one frame (`eframe::App::ui` with no `Frame`, so
    /// that the tests can run it).
    fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();

        // Configure fonts for CJK, Arabic, Devanagari and Bengali, and the
        // visuals of both themes
        if !self.fonts_configured {
            self.fonts_configured = true;
            ctx.set_fonts(Self::font_definitions());
            theme::install(&ctx);
        }
        if self.applied_theme != Some(self.theme) {
            ctx.set_theme(self.theme);
            self.applied_theme = Some(self.theme);
        }

        // The window title names the file (screen readers say it too)
        let title = match self.files.get(self.current).and_then(|p| p.file_name()) {
            Some(name) => format!("{} — exiftool-rs", name.to_string_lossy()),
            None => "exiftool-rs".to_string(),
        };
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }

        // Handle dropped files
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|d| d.path().to_path_buf()));
        if let Some(path) = dropped {
            self.leave(Leave::Open(path), &ctx);
        }

        self.shortcuts(&ctx);
        self.previews.receive(&ctx);

        // Load icon texture once
        if self.icon_texture.is_none() {
            let icon_data = include_bytes!("../../../assets/icon.png");
            if let Ok(img) = image::load_from_memory(icon_data) {
                let rgba = img.to_rgba8();
                let (w, h) = rgba.dimensions();
                let color_image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba.into_raw());
                self.icon_texture = Some(ctx.load_texture("icon", color_image, egui::TextureOptions::LINEAR));
            }
        }

        let pal = Palette::of(ui.visuals());

        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        if !self.files.is_empty() {
            egui::Panel::top("navigation").show(ui, |ui| self.navigation_bar(ui, &pal));
        }
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.add_space(2.0);
            self.status_bar(ui, &pal);
            ui.add_space(2.0);
        });
        let mut visible = Vec::new();
        if self.files.len() > 1 {
            egui::Panel::bottom("filmstrip").resizable(false).show(ui, |ui| {
                ui.add_space(4.0);
                visible = self.filmstrip(ui, &pal);
            });
        }
        let width = ui.available_width();
        let beside = !self.files.is_empty() && width >= PREVIEW_MIN_WINDOW;
        if beside {
            let panel = if self.is_rtl() { egui::Panel::left("preview") } else { egui::Panel::right("preview") };
            panel
                .resizable(true)
                .default_size(240.0)
                .size_range(140.0..=width * 0.6)
                .show(ui, |ui| self.preview_panel(ui, &pal));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if self.files.is_empty() {
                self.welcome(ui, &pal);
            } else {
                self.tag_table(ui, &pal);
            }
        });

        // (the question takes the place of the dialog of an edit it is about)
        if self.leaving.is_none() {
            self.edit_dialog(&ctx, &pal);
        }
        self.about_dialog(&ctx, &pal);
        self.preview_dialog(&ctx, &pal);
        self.leave_dialog(&ctx);

        // the pictures this frame lacked: the current file's first
        let current = self.files.get(self.current).filter(|_| beside || self.show_preview).cloned();
        if let Some(path) = &current {
            visible.retain(|p| p != path);
            visible.insert(0, path.clone());
        }
        self.previews.trim(&self.files, self.current, &visible);
        self.previews.request(&ctx, current.as_deref(), &visible);
        self.restart_when_updated(&ctx);
    }
}

#[cfg(feature = "gui")]
impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.before_closing(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

// The model with no window: what the panels would show, as App holds it.
#[cfg(all(test, feature = "gui"))]
mod tests {
    use super::*;

    const CANON: &str = "tests/images/Canon.jpg";

    /// The description and the value the panel shows for a tag.
    fn shown(app: &App, name: &str) -> Option<(String, String)> {
        let (_, tags) = app.groups.iter().find(|(_, tags)| tags.iter().any(|t| t.name == name))?;
        let tag = tags.iter().find(|t| t.name == name)?;
        let desc = app.translate(&tag.name, &tag.description).to_string();
        let value = app.translate_value(&tag.group.family0, &tag.group.family1, &tag.name, &tag.print_value);
        Some((desc, value))
    }

    #[test]
    fn a_file_is_shown_in_groups_with_exiftools_english() {
        let app = App::new(Some(CANON.to_string()), Some("en".to_string()));
        assert_eq!(app.files.len(), 1);
        assert!(app.status.ends_with("tags | Canon.jpg"), "{}", app.status);
        let names: Vec<&str> = app.groups.iter().map(|(g, _)| g.as_str()).collect();
        assert!(names.contains(&"EXIF") && names.contains(&"MakerNotes") && names.contains(&"Composite"), "{names:?}");
        // one section per group, though ExifTool lists EXIF and MakerNotes tags interleaved
        let mut unique = names.clone();
        unique.dedup();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "{names:?}");
        assert_eq!(shown(&app, "Make"), Some(("Make".into(), "Canon".into())));
        assert_eq!(shown(&app, "Flash").map(|s| s.1), Some("No Flash".into()));
        // a JPEG's EXIF is writable, a composite or a file property is not
        assert!(app.is_tag_writable("Artist"));
        assert!(!app.is_tag_writable("Megapixels") && !app.is_tag_writable("FileSize"));
    }

    #[test]
    fn the_file_name_is_shown_without_its_folder() {
        // (joined with the system's separator: `\` on Windows)
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("images");
        let app = App::new(Some(dir.join("Canon.jpg").to_string_lossy().into_owned()), Some("en".to_string()));
        assert_eq!(shown(&app, "FileName").map(|s| s.1), Some("Canon.jpg".into()));
        let shown_dir = shown(&app, "Directory").map(|s| s.1).unwrap();
        assert_eq!(std::path::Path::new(&shown_dir), dir);
    }

    #[test]
    fn descriptions_and_values_are_exiftools_in_the_language() {
        // (as `exiftool -lang fr` prints them)
        let mut app = App::new(Some(CANON.to_string()), Some("fr".to_string()));
        assert_eq!(shown(&app, "Make"), Some(("Fabricant".into(), "Canon".into())));
        assert_eq!(shown(&app, "Flash").map(|s| s.1), Some("Flash non déclenché".into()));
        assert_eq!(shown(&app, "Orientation"), Some(("Orientation de l'image".into(), "Horizontale (normale)".into())));
        // zh is ExifTool's zh_cn
        app.set_language("zh");
        assert_eq!(shown(&app, "Make").map(|s| s.0), Some("厂商".into()));
        assert_eq!(i18n::ui_text(&app.lang, "open"), "打开");
    }

    #[test]
    fn the_added_languages_come_from_their_lang_modules() {
        let mut app = App::new(Some(CANON.to_string()), Some("pt".to_string()));
        assert_eq!(shown(&app, "Make").map(|s| s.0), Some("Fabricante da Câmera".into()));
        assert_eq!(i18n::ui_text(&app.lang, "open"), "Abrir");
        app.set_language("ar");
        assert_eq!(shown(&app, "Model").map(|s| s.0), Some("موديل الكاميرا".into()));
        for lang in ["hi", "bn"] {
            app.set_language(lang);
            let desc = shown(&app, "Make").map(|s| s.0).unwrap();
            assert!(desc != "Make" && !desc.is_ascii(), "{lang}: {desc}");
        }
    }

    const UPDATE_TEXT: &[&str] = &["update_checking", "update_none", "update_check_failed", "update_out", "update_install", "update_notes", "update_page", "update_downloading", "update_failed", "update_save_first", "update_now", "update_at_start"];

    #[test]
    fn every_language_of_the_selector_has_its_strings() {
        for (code, _) in i18n::AVAILABLE_LANGUAGES {
            for key in ["open", "folder", "copy", "save", "about", "drop_start", "editable_hint", "read_only", "ok", "cancel", "date_format", "preview", "no_preview", "loading", "close", "leave_unsaved", "dont_save"].iter().chain(UPDATE_TEXT) {
                let text = i18n::ui_text(code, key);
                assert!(!text.is_empty() && text != *key, "{code} {key}");
            }
        }
        assert_eq!(i18n::ui_text("de", "no_such_key"), "no_such_key");
        assert_eq!(i18n::exiftool_lang("en"), None);
        assert_eq!(i18n::exiftool_lang("zh_CN").as_deref(), Some("zh"));
    }

    #[test]
    fn an_edit_in_the_language_is_saved() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/scratch/gui_edit");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("Canon.jpg");
        std::fs::copy(CANON, &copy).unwrap();
        let path = copy.to_string_lossy().into_owned();
        let app = App::new(Some(path.clone()), Some("fr".to_string()));
        // what the Save button does, with an Orientation typed in French
        let mut et = ExifTool::with_options(App::options(&app.lang));
        et.set_new_value("Orientation", Some("Rotation antihoraire de 90°"));
        et.set_new_value("Artist", Some("Sylvain"));
        assert_eq!(et.write_info(&path, &path).unwrap(), 2);
        let app = App::new(Some(path), Some("en".to_string()));
        assert_eq!(shown(&app, "Orientation").map(|s| s.1), Some("Rotate 90 CW".into()));
        assert_eq!(shown(&app, "Artist").map(|s| s.1), Some("Sylvain".into()));
    }

    #[test]
    fn a_date_not_written_year_first_is_refused() {
        let date = "2003:12:04 06:46:52";
        for new in ["02.01.2020 03:04:05", "02.01.2020", "1/2/2020", "2020:13:02 03:04:05", "2020:01:02 25:04:05", "2020", "hier"] {
            assert!(misread_date(date, new), "{new}");
        }
        for new in ["2020:01:02 03:04:05", "2020-01-02T03:04:05", "2020:01:02 03:04:05.12+05:00", "2020:01:02 03:04:05Z", "2020:01:02", "now", "", "0000:00:00 00:00:00"] {
            assert!(!misread_date(date, new), "{new}");
        }
        // not a date: anything goes
        for original in ["Canon", "1/200", "2020", "16:9"] {
            assert!(!misread_date(original, "02.01.2020"), "{original}");
        }
    }

    #[test]
    fn the_dates_are_saved_and_a_refusal_gives_its_reason() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/scratch/gui_dates");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("Canon.jpg");
        std::fs::copy(CANON, &copy).unwrap();
        let mut app = App::new(Some(copy.to_string_lossy().into_owned()), Some("en".to_string()));
        app.pending_edits = vec![("FileModifyDate".into(), "2020:01:02 03:04:05+05:00".into()), ("DateTimeOriginal".into(), "2019:01:02 03:04:05".into())];
        app.save_edits();
        assert!(app.pending_edits.is_empty(), "{}", app.status);
        let modified = std::fs::metadata(&copy).unwrap().modified().unwrap();
        assert_eq!(modified.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 1577916245);
        assert_eq!(shown(&app, "DateTimeOriginal").map(|s| s.1), Some("2019:01:02 03:04:05".into()));
        // no time: ExifTool refuses it
        app.pending_edits = vec![("DateTimeOriginal".into(), "2020:01:02".into())];
        app.save_edits();
        assert_eq!(app.pending_edits.len(), 1);
        assert!(app.status.contains("Invalid date/time"), "{}", app.status);
    }

    // --- the window, headless: what a screen reader is given, and the
    // keyboard ---

    use egui::accesskit;

    /// A node of the accessibility tree, as a screen reader would read it.
    #[derive(Debug, Clone)]
    struct Node {
        id: accesskit::NodeId,
        role: accesskit::Role,
        label: String,
        value: String,
        description: String,
        labelled_by: Vec<accesskit::NodeId>,
        children: Vec<accesskit::NodeId>,
        read_only: bool,
    }

    impl Node {
        /// What names the node: its label, or (a label) its value, or the
        /// node it is labelled by.
        fn name(&self, tree: &[Node]) -> String {
            if !self.label.is_empty() {
                return self.label.clone();
            }
            if let Some(by) = self.labelled_by.first() {
                if let Some(n) = tree.iter().find(|n| n.id == *by) {
                    return if n.label.is_empty() { n.value.clone() } else { n.label.clone() };
                }
            }
            if self.role == accesskit::Role::Label {
                return self.value.clone();
            }
            String::new()
        }

        /// Whether a node of that role holds this one, at any depth.
        fn within(&self, role: accesskit::Role, tree: &[Node]) -> bool {
            tree.iter().find(|p| p.children.contains(&self.id)).is_some_and(|p| p.role == role || p.within(role, tree))
        }
    }

    /// Runs the window for a few frames (fonts and layout settle on the
    /// second) and returns egui's last accessibility tree.
    fn run(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<Node> {
        let input = |events: Vec<egui::Event>| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(820.0, 760.0))),
            events,
            ..Default::default()
        };
        // (no painter takes the texture updates here: they are dropped,
        // which epaint wants done by hand, `clear`, in debug builds)
        let mut out = ctx.run_ui(input(events), |ui| app.show(ui));
        for _ in 0..2 {
            out.textures_delta.clear();
            out = ctx.run_ui(input(Vec::new()), |ui| app.show(ui));
        }
        out.textures_delta.clear();
        let update = out.platform_output.accesskit_update.expect("an accessibility tree");
        update
            .nodes
            .into_iter()
            .map(|(id, n)| Node {
                id,
                role: n.role(),
                label: n.label().unwrap_or_default().to_string(),
                value: n.value().unwrap_or_default().to_string(),
                description: n.description().unwrap_or_default().to_string(),
                labelled_by: n.labelled_by().to_vec(),
                children: n.children().to_vec(),
                read_only: n.is_read_only(),
            })
            .collect()
    }

    fn headless() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
    }

    fn click(node: &Node) -> egui::Event {
        egui::Event::AccessKitActionRequest(accesskit::ActionRequest {
            action: accesskit::Action::Click,
            target_tree: accesskit::TreeId::ROOT,
            target_node: node.id,
            data: None,
        })
    }

    /// Two copies of Canon.jpg in a folder, to have files to go through.
    fn two_files(name: &str) -> std::path::PathBuf {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/scratch").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["a.jpg", "b.jpg"] {
            std::fs::copy(CANON, dir.join(f)).unwrap();
        }
        dir
    }

    #[test]
    fn every_control_has_an_accessible_name() {
        let dir = two_files("gui_a11y_names");
        let mut app = App::new(Some(dir.to_string_lossy().into_owned()), Some("fr".to_string()));
        let ctx = headless();
        let tree = run(&mut app, &ctx, Vec::new());
        let interactive = [
            accesskit::Role::Button,
            accesskit::Role::ComboBox,
            accesskit::Role::DisclosureTriangle,
            accesskit::Role::TextInput,
            accesskit::Role::CheckBox,
            accesskit::Role::Link,
        ];
        let unnamed: Vec<&Node> = tree
            .iter()
            .filter(|n| interactive.contains(&n.role) && n.name(&tree).trim().is_empty())
            .collect();
        assert!(unnamed.is_empty(), "{unnamed:#?}");
        // and no control is named by an icon only
        for n in tree.iter().filter(|n| interactive.contains(&n.role)) {
            let name = n.name(&tree);
            assert!(name.chars().any(char::is_alphanumeric), "{n:?}");
        }
        let names: Vec<(accesskit::Role, String)> = tree.iter().map(|n| (n.role, n.name(&tree))).collect();
        for (role, name) in [
            (accesskit::Role::Button, "Ouvrir"),
            (accesskit::Role::Button, "Dossier"),
            (accesskit::Role::Button, "Copier"),
            (accesskit::Role::Button, "Enregistrer"),
            (accesskit::Role::Button, "Fichier précédent"),
            (accesskit::Role::Button, "Fichier suivant"),
            (accesskit::Role::ComboBox, "Langue"),
            (accesskit::Role::ComboBox, "Thème"),
            (accesskit::Role::DisclosureTriangle, "EXIF"),
        ] {
            assert!(
                names.iter().any(|(r, n)| *r == role && n.starts_with(name)),
                "{role:?} {name}: {names:#?}"
            );
        }
    }

    #[test]
    fn a_value_is_read_with_its_description_and_its_state() {
        let mut app = App::new(Some(CANON.to_string()), Some("fr".to_string()));
        let ctx = headless();
        let tree = run(&mut app, &ctx, Vec::new());
        // an editable value: a button, "description: value", "modifiable"
        let make = tree.iter().find(|n| n.label == "Fabricant: Canon").expect("Make");
        assert_eq!(make.role, accesskit::Role::Button);
        assert_eq!(make.description, "modifiable");
        assert!(!make.read_only);
        // a read-only one: text, said to be read-only
        let (desc, value) = {
            let (_, tags) = app.groups.iter().find(|(g, _)| g == "Composite").unwrap();
            let t = tags.iter().find(|t| t.name == "Megapixels").unwrap();
            (t.description.clone(), t.print_value.clone())
        };
        let mp = tree
            .iter()
            .find(|n| n.value == format!("{desc}: {value}"))
            .unwrap_or_else(|| panic!("{desc}: {value}"));
        assert_eq!(mp.role, accesskit::Role::Label);
        assert!(mp.read_only);
        assert_eq!(mp.description, "lecture seule");
        // the group sections say whether they are open
        assert!(tree.iter().any(|n| n.role == accesskit::Role::DisclosureTriangle && n.label.starts_with("Composite")));
    }

    #[test]
    fn a_value_is_edited_with_the_keyboard_alone() {
        let dir = two_files("gui_a11y_keyboard");
        let file = dir.join("a.jpg");
        let mut app = App::new(Some(file.to_string_lossy().into_owned()), Some("en".to_string()));
        let ctx = headless();
        let tree = run(&mut app, &ctx, Vec::new());
        let make = tree.iter().find(|n| n.label == "Make: Canon").expect("Make").clone();
        // a screen reader's "activate" (as Enter or Space on the focused
        // value): the edit dialog opens, its field focused and labelled
        let tree = run(&mut app, &ctx, vec![click(&make)]);
        let edit = app.editing.as_ref().expect("the edit dialog");
        assert_eq!(edit.tag_name, "Make");
        let field = tree.iter().find(|n| n.role == accesskit::Role::TextInput).expect("a text field");
        assert_eq!(field.name(&tree), "New value");
        // Escape cancels
        run(&mut app, &ctx, vec![key(egui::Key::Escape)]);
        assert!(app.editing.is_none() && app.pending_edits.is_empty());
        // again, a new value typed, and Enter confirms
        run(&mut app, &ctx, vec![click(&make)]);
        // (the value is selected when the dialog opens: what is typed replaces it)
        let tree = run(&mut app, &ctx, vec![egui::Event::Text("Kanon".into()), key(egui::Key::Enter)]);
        assert!(app.editing.is_none());
        assert_eq!(app.pending_edits, vec![("Make".to_string(), "Kanon".to_string())]);
        // the value is now said to be modified, and the Save button counts it
        let make = tree.iter().find(|n| n.label == "Make: Kanon").expect("edited Make");
        assert_eq!(make.description, "modified, editable");
        assert!(tree.iter().any(|n| n.role == accesskit::Role::Button && n.label == "Save (1)"));
    }

    #[test]
    fn the_files_are_gone_through_with_the_keyboard() {
        let dir = two_files("gui_a11y_files");
        let mut app = App::new(Some(dir.to_string_lossy().into_owned()), Some("en".to_string()));
        let ctx = headless();
        run(&mut app, &ctx, Vec::new());
        assert_eq!(app.current, 0);
        let alt_right = egui::Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        };
        run(&mut app, &ctx, vec![alt_right]);
        assert_eq!(app.current, 1);
        run(&mut app, &ctx, vec![key(egui::Key::Home)]);
        assert_eq!(app.current, 0);
        run(&mut app, &ctx, vec![key(egui::Key::End)]);
        assert_eq!(app.current, 1);
        assert_eq!(app.window_title, "b.jpg — exiftool-rs");
    }

    #[test]
    fn the_check_at_the_start_can_be_turned_off() {
        let mut app = App::new(None, Some("en".to_string()));
        assert!(app.check_updates);
        let ctx = headless();
        // as started with the box unticked: nothing is looked up
        app.updater = Some(update::start(&ctx, false));
        app.show_about = true;
        let tree = run(&mut app, &ctx, Vec::new());
        assert_eq!(app.updater.as_ref().unwrap().state(), app_update::State::Idle);
        assert!(tree.iter().any(|n| n.role == accesskit::Role::Button && n.label == "Check now"));
        let tick = tree.iter().find(|n| n.role == accesskit::Role::CheckBox).expect("the check box").clone();
        assert_eq!(tick.name(&tree), "Check for updates at startup");
        run(&mut app, &ctx, vec![click(&tick)]);
        assert!(!app.check_updates);
        run(&mut app, &ctx, vec![click(&tick)]);
        assert!(app.check_updates);
        assert_eq!(app.updater.as_ref().unwrap().state(), app_update::State::Idle);
    }

    /// Runs the window until the pictures it shows are read.
    fn run_until_pictures(app: &mut App, ctx: &egui::Context) -> Vec<Node> {
        for _ in 0..600 {
            let tree = run(app, ctx, Vec::new());
            let ready = |p: Picture| !matches!(p, Picture::Loading);
            let path = &app.files[app.current];
            if ready(app.previews.large(path)) && app.files.iter().all(|f| app.files.len() == 1 || ready(app.previews.thumb(f))) {
                return tree;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("the pictures are not read");
    }

    #[test]
    fn a_thumbnail_goes_to_its_file() {
        let dir = two_files("gui_strip");
        let mut app = App::new(Some(dir.to_string_lossy().into_owned()), Some("en".to_string()));
        let ctx = headless();
        let tree = run_until_pictures(&mut app, &ctx);
        assert!(app.files.iter().all(|f| matches!(app.previews.thumb(f), Picture::Ready(_))));
        assert_eq!(app.current, 0);
        let cell = tree.iter().find(|n| n.role == accesskit::Role::Button && n.label == "b.jpg").expect("b.jpg's thumbnail");
        run(&mut app, &ctx, vec![click(cell)]);
        assert_eq!(app.current, 1);
        // from the right in Arabic: the same file still
        app.set_language("ar");
        let tree = run(&mut app, &ctx, Vec::new());
        let cell = tree.iter().find(|n| n.role == accesskit::Role::Button && n.label == "a.jpg").expect("a.jpg's thumbnail");
        run(&mut app, &ctx, vec![click(cell)]);
        assert_eq!(app.current, 0);
    }

    #[test]
    fn the_picture_opens_a_preview_that_goes_through_the_files() {
        let dir = two_files("gui_preview_dialog");
        let mut app = App::new(Some(dir.to_string_lossy().into_owned()), Some("en".to_string()));
        let ctx = headless();
        let tree = run_until_pictures(&mut app, &ctx);
        let picture = tree.iter().find(|n| n.label == "Preview: a.jpg").expect("the picture");
        assert_eq!(picture.role, accesskit::Role::Button);
        let tree = run(&mut app, &ctx, vec![click(picture)]);
        assert!(app.show_preview);
        assert!(tree.iter().any(|n| n.role == accesskit::Role::Button && n.label == "Close"));
        run(&mut app, &ctx, vec![key(egui::Key::ArrowRight)]);
        assert_eq!((app.current, app.show_preview), (1, true));
        run(&mut app, &ctx, vec![key(egui::Key::Escape)]);
        assert!(!app.show_preview);
    }

    #[test]
    fn a_file_with_no_picture_says_so() {
        let mut app = App::new(Some("tests/images/PLUS.xmp".to_string()), Some("en".to_string()));
        let ctx = headless();
        let tree = run_until_pictures(&mut app, &ctx);
        assert!(tree.iter().any(|n| n.value == "No preview"), "{tree:#?}");
    }

    #[test]
    fn a_saved_file_has_its_picture_read_again() {
        let dir = two_files("gui_preview_saved");
        let mut app = App::new(Some(dir.to_string_lossy().into_owned()), Some("en".to_string()));
        let ctx = headless();
        run_until_pictures(&mut app, &ctx);
        let size = |app: &App| match app.previews.large(&app.files[0]) {
            Picture::Ready(texture) => texture.resolution(),
            _ => panic!("no picture"),
        };
        let [w, h] = size(&app);
        app.pending_edits.push(("Orientation".into(), "Rotate 90 CW".into()));
        app.save_edits();
        assert!(app.pending_edits.is_empty(), "{}", app.status);
        assert!(matches!(app.previews.large(&app.files[0]), Picture::Loading));
        run_until_pictures(&mut app, &ctx);
        assert_eq!(size(&app), [h, w]);
    }

    #[test]
    fn the_fonts_have_every_glyph_the_window_shows() {
        let mut app = App::new(None, Some("en".to_string()));
        let ctx = headless();
        run(&mut app, &ctx, Vec::new());
        let font = egui::FontId::proportional(14.0);
        let mut missing = Vec::new();
        let mut texts: Vec<String> = [EDITABLE_MARK, MODIFIED_MARK, "…", "◀", "▶", "✔", "—", "🌐", "⚙", "🌞", "🌙"].iter().map(|s| s.to_string()).collect();
        for (code, name) in i18n::AVAILABLE_LANGUAGES {
            texts.push(name.to_string());
            for key in ["open", "folder", "copy", "save", "about", "editable_legend", "theme", "theme_system", "theme_light", "theme_dark", "language", "prev_file", "next_file", "new_value", "welcome", "pending", "date_format", "preview", "no_preview", "loading", "close", "leave_unsaved", "dont_save"].iter().chain(UPDATE_TEXT) {
                texts.push(i18n::ui_text(code, key).to_string());
            }
        }
        for t in texts {
            if !ctx.fonts_mut(|f| f.has_glyphs(&font, &t)) {
                missing.push(t);
            }
        }
        assert!(missing.is_empty(), "{missing:#?}");
    }

    /// A file as the system drops it on the window.
    #[derive(Debug)]
    struct Dropped(std::path::PathBuf);

    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }

    /// One frame as eframe runs it, on more than the events `run` has.
    /// Returns what the window is told to do.
    fn frame(app: &mut App, ctx: &egui::Context, input: egui::RawInput) -> Vec<egui::ViewportCommand> {
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(820.0, 760.0)));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..input }, |ui| {
            app.before_closing(ui.ctx());
            app.show(ui);
        });
        out.textures_delta.clear();
        out.viewport_output.remove(&egui::ViewportId::ROOT).map(|v| v.commands).unwrap_or_default()
    }

    fn drop_on(app: &mut App, ctx: &egui::Context, path: &std::path::Path) {
        let dropped: egui::DroppedFileHandle = std::sync::Arc::new(Dropped(path.to_path_buf()));
        frame(app, ctx, egui::RawInput { dropped_files: vec![dropped], ..Default::default() });
    }

    /// What eframe gives for the window's close button.
    fn close_request(minimized: bool) -> egui::RawInput {
        let mut input = egui::RawInput::default();
        let window = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        window.minimized = Some(minimized);
        window.events.push(egui::ViewportEvent::Close);
        input
    }

    /// The window's close button: whether it closes.
    fn closes(app: &mut App, ctx: &egui::Context) -> bool {
        !frame(app, ctx, close_request(false)).contains(&egui::ViewportCommand::CancelClose)
    }

    /// A button of the question about the edits.
    fn answer(tree: &[Node], label: &str) -> egui::Event {
        assert!(tree.iter().any(|n| n.value == "Save the changes to a.jpg?"), "no question");
        // (the dialog's own: with no edit confirmed yet the toolbar's button
        // is named "Save" as well, and egui gives the nodes in no order)
        let button = |n: &&Node| n.role == accesskit::Role::Button && n.label == label && n.within(accesskit::Role::Dialog, tree);
        click(tree.iter().find(button).expect("the button"))
    }

    fn names(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn artist() -> Vec<(String, String)> {
        vec![("Artist".to_string(), "x".to_string())]
    }

    #[test]
    fn the_file_chosen_is_the_one_shown_and_edited() {
        let dir = two_files("gui_chosen");
        std::fs::copy("tests/images/JXL2.jxl", dir.join("z.jxl")).unwrap();
        // (a document: a folder is not gone through for these)
        std::fs::copy("tests/images/OOXML.docx", dir.join("notes.docx")).unwrap();
        let mut app = App::new(None, Some("en".to_string()));
        let ctx = headless();
        let listed = |app: &App| -> Vec<String> { app.files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect() };
        // (dropped: a file picked in the dialog goes the same way)
        for (chosen, among) in [("notes.docx", vec!["a.jpg", "b.jpg", "notes.docx", "z.jxl"]), ("b.jpg", vec!["a.jpg", "b.jpg", "z.jxl"]), ("z.jxl", vec!["a.jpg", "b.jpg", "z.jxl"])] {
            drop_on(&mut app, &ctx, &dir.join(chosen));
            assert_eq!(app.files[app.current], dir.join(chosen));
            assert_eq!(shown(&app, "FileName").map(|s| s.1), Some(chosen.into()));
            assert_eq!(listed(&app), among);
        }
        // the edits are its own
        app.pending_edits = vec![("Artist".into(), "x".into())];
        app.save_edits();
        assert_eq!(shown(&app, "Artist").map(|s| s.1), Some("x".into()), "{}", app.status);
        for other in ["a.jpg", "b.jpg"] {
            assert!(std::fs::read(dir.join(other)).unwrap() == std::fs::read(CANON).unwrap(), "{other} was changed");
        }
    }

    #[test]
    fn a_folder_is_gone_through_for_its_pictures_videos_and_sounds() {
        let dir = two_files("gui_folder_types");
        let mut listed = vec!["a.jpg", "b.jpg", "c.jxl", "d.3FR", "e.nrw", "f.m4a", "g.insv", "h.thm", "i.psd", "j.mxf", "k.pdf", "l.xmp"];
        for name in listed.iter().skip(2).chain(&["x.docx", "x.zip", "x.exe", "x.txt", "x.unknown", "x"]) {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let mut app = App::new(None, Some("en".to_string()));
        app.open_folder(&dir);
        listed.sort();
        assert_eq!(app.files, listed.iter().map(|n| dir.join(n)).collect::<Vec<_>>());
        assert_eq!(app.current, 0);
    }

    #[test]
    fn going_to_another_file_asks_about_the_edits() {
        let dir = two_files("gui_leave");
        let original = std::fs::read(CANON).unwrap();
        let unchanged = |name: &str| std::fs::read(dir.join(name)).unwrap() == original;
        let mut app = App::new(Some(dir.to_string_lossy().into_owned()), Some("en".to_string()));
        let ctx = headless();
        run(&mut app, &ctx, Vec::new());
        // cancelled: the file and its edits are still there, and what had
        // the focus (the arrows are its own, but with Alt)
        app.pending_edits = artist();
        let tree = run(&mut app, &ctx, vec![key(egui::Key::Tab)]);
        let focus = |ctx: &egui::Context| ctx.memory(|m| m.focused());
        let focused = focus(&ctx);
        assert!(focused.is_some());
        let alt_right = egui::Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::ALT };
        assert!(!tree.iter().any(|n| n.label == "Don't save"));
        let tree = run(&mut app, &ctx, vec![alt_right]);
        assert_eq!(app.current, 0);
        run(&mut app, &ctx, vec![answer(&tree, "Cancel")]);
        assert!(app.leaving.is_none());
        assert_eq!(focus(&ctx), focused);
        ctx.memory_mut(|m| m.surrender_focus(focused.unwrap()));
        let tree = run(&mut app, &ctx, vec![key(egui::Key::End)]);
        answer(&tree, "Cancel");
        run(&mut app, &ctx, vec![key(egui::Key::Escape)]);
        assert!(app.leaving.is_none());
        assert_eq!((app.current, app.pending_edits.clone()), (0, artist()));
        // not saved
        let tree = run(&mut app, &ctx, vec![key(egui::Key::End)]);
        run(&mut app, &ctx, vec![answer(&tree, "Don't save")]);
        assert_eq!((app.current, app.pending_edits.len()), (1, 0));
        assert!(unchanged("a.jpg"));
        assert_eq!(names(&dir), ["a.jpg", "b.jpg"]);
        // without edits nothing is asked
        run(&mut app, &ctx, vec![key(egui::Key::Home)]);
        assert_eq!(app.current, 0);
        // saved, from a thumbnail: Enter, as the button has the focus
        app.pending_edits = artist();
        let tree = run(&mut app, &ctx, Vec::new());
        let cell = tree.iter().find(|n| n.role == accesskit::Role::Button && n.label == "b.jpg").expect("b.jpg's thumbnail");
        let tree = run(&mut app, &ctx, vec![click(cell)]);
        answer(&tree, "Save");
        run(&mut app, &ctx, vec![key(egui::Key::Enter)]);
        assert_eq!((app.current, app.pending_edits.len()), (1, 0));
        assert_eq!(names(&dir), ["a.jpg", "a.jpg_original", "b.jpg"]);
        assert!(!unchanged("a.jpg") && unchanged("a.jpg_original") && unchanged("b.jpg"));
        run(&mut app, &ctx, vec![key(egui::Key::Home)]);
        assert_eq!(shown(&app, "Artist").map(|s| s.1), Some("x".into()));
        // a save ExifTool refuses (a date without a time) goes nowhere
        let refused = vec![("DateTimeOriginal".to_string(), "2020:01:02".to_string())];
        app.pending_edits = refused.clone();
        let tree = run(&mut app, &ctx, vec![key(egui::Key::End)]);
        run(&mut app, &ctx, vec![answer(&tree, "Save")]);
        assert_eq!((app.current, app.pending_edits.clone()), (0, refused.clone()));
        assert!(app.status.contains("Invalid date/time"), "{}", app.status);
        // nor one it refuses in part: what is saved is no longer pending,
        // the rest is, and is asked about again
        app.pending_edits = vec![("Artist".to_string(), "y".to_string()), refused[0].clone()];
        let tree = run(&mut app, &ctx, vec![key(egui::Key::End)]);
        run(&mut app, &ctx, vec![answer(&tree, "Save")]);
        assert_eq!((app.current, app.pending_edits.clone()), (0, refused));
        assert!(app.status.contains("Invalid date/time"), "{}", app.status);
        assert_eq!(shown(&app, "Artist").map(|s| s.1), Some("y".into()));
        let tree = run(&mut app, &ctx, vec![key(egui::Key::End)]);
        run(&mut app, &ctx, vec![answer(&tree, "Cancel")]);
        assert_eq!(app.current, 0);
        // a file dropped on the window
        drop_on(&mut app, &ctx, &dir.join("b.jpg"));
        assert_eq!(app.current, 0);
        let tree = run(&mut app, &ctx, Vec::new());
        run(&mut app, &ctx, vec![answer(&tree, "Don't save")]);
        assert_eq!(app.current, 1);
    }

    #[test]
    fn closing_the_window_asks_about_the_edits() {
        let dir = two_files("gui_close");
        let mut app = App::new(Some(dir.to_string_lossy().into_owned()), Some("en".to_string()));
        let ctx = headless();
        let tree = run(&mut app, &ctx, Vec::new());
        assert!(closes(&mut app, &ctx));
        // the edit dialog, with nothing typed, then with a value not
        // confirmed yet
        let make = tree.iter().find(|n| n.label == "Make: Canon").expect("Make").clone();
        run(&mut app, &ctx, vec![click(&make)]);
        assert!(app.editing.is_some() && closes(&mut app, &ctx));
        run(&mut app, &ctx, vec![egui::Event::Text("Kanon".into())]);
        assert!(!closes(&mut app, &ctx));
        let tree = run(&mut app, &ctx, Vec::new());
        run(&mut app, &ctx, vec![answer(&tree, "Cancel")]);
        // (the field has the focus again)
        run(&mut app, &ctx, vec![egui::Event::Text("X".into())]);
        assert_eq!(app.editing.as_ref().map(|e| e.new_value.as_str()), Some("KanonX"));
        // saved with the other edits, then the window closes
        assert!(!closes(&mut app, &ctx));
        let tree = run(&mut app, &ctx, Vec::new());
        let commands = frame(&mut app, &ctx, egui::RawInput { events: vec![answer(&tree, "Save")], ..Default::default() });
        assert!(commands.contains(&egui::ViewportCommand::Close), "{commands:?}");
        assert!(closes(&mut app, &ctx));
        assert_eq!(shown(&app, "Make").map(|s| s.1), Some("KanonX".into()));
        // a minimized window comes back to ask
        app.pending_edits = artist();
        let commands = ctx.run_logic(&close_request(true), |ctx| app.before_closing(ctx)).viewport_commands.remove(&egui::ViewportId::ROOT).unwrap_or_default();
        assert!(commands.contains(&egui::ViewportCommand::CancelClose) && commands.contains(&egui::ViewportCommand::Minimized(false)), "{commands:?}");
        let tree = run(&mut app, &ctx, Vec::new());
        let commands = frame(&mut app, &ctx, egui::RawInput { events: vec![answer(&tree, "Don't save")], ..Default::default() });
        assert!(commands.contains(&egui::ViewportCommand::Close), "{commands:?}");
        assert!(closes(&mut app, &ctx));
    }
}
