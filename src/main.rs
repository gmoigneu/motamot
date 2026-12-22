// SPDX-License-Identifier: AGPL-3.0-only
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod audio;
mod credentials;
mod export;
mod i18n;
mod job;

use std::{path::PathBuf, sync::mpsc::TryRecvError, time::Duration};

use api::Language;
use eframe::egui::{self, RichText};
use i18n::{Language as UiLanguage, Preference as LanguagePreference, tr};
use job::{Event, Job, filename};

fn main() -> eframe::Result<()> {
    let result = eframe::run_native(
        "Mot à Mot",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([1120.0, 700.0])
                .with_min_inner_size([700.0, 620.0]),
            ..Default::default()
        },
        Box::new(|cc| {
            configure_style(&cc.egui_ctx);
            Ok(Box::new(App::new()))
        }),
    );
    #[cfg(windows)]
    if let Err(error) = &result {
        let lang = i18n::load().language(i18n::system_language());
        let guidance = match error {
            eframe::Error::OpenGL(_)
            | eframe::Error::Glutin(_)
            | eframe::Error::NoGlutinConfigs(..) => {
                " Check that your graphics driver supports OpenGL 2.0 or later."
            }
            _ => "",
        };
        rfd::MessageDialog::new()
            .set_title(tr(lang, "Mot à Mot could not start"))
            .set_description(format!(
                "{}.{guidance}\n\n{}: {error}",
                tr(lang, "Mot à Mot could not start"),
                tr(lang, "Details"),
                guidance = tr(lang, guidance)
            ))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
    result
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Edition {
    #[default]
    Original,
    Cleaned,
    Summary,
}

#[derive(Default)]
struct App {
    files: Vec<PathBuf>,
    selected: Option<usize>,
    key: String,
    credential_status: Option<(&'static str, bool)>,
    language: Language,
    cleanup: bool,
    job: Option<Job>,
    status: String,
    chunk_progress: Option<(usize, usize)>,
    error: bool,
    can_retry: bool,
    stopping: bool,
    original: Option<String>,
    cleaned: Option<String>,
    summary: Option<String>,
    has_speech: bool,
    summarizing: bool,
    preview: Edition,
    confirm_new: bool,
    confirm_summary: bool,
    language_preference: LanguagePreference,
    system_language: UiLanguage,
    language_save_failed: bool,
    overwrite: Option<(PathBuf, Edition)>,
}

impl App {
    fn ui_language(&self) -> UiLanguage {
        self.language_preference.language(self.system_language)
    }

    fn new() -> Self {
        let mut app = Self {
            language_preference: i18n::load(),
            system_language: i18n::system_language(),
            ..Self::default()
        };
        match credentials::load() {
            Ok(Some(key)) => {
                app.key = key;
                app.credential_status =
                    Some(("Loaded key from Windows Credential Manager.", false));
            }
            Ok(None) => (),
            Err(_) => {
                app.credential_status = Some((
                    "Could not load the saved key. You can still enter one for this session.",
                    true,
                ));
            }
        }
        app
    }

    fn key_controls(&mut self, ui: &mut egui::Ui) {
        let lang = self.ui_language();
        let label = if credentials::AVAILABLE {
            "OpenAI API key"
        } else {
            "OpenAI API key (this session only)"
        };
        let key_label = ui.label(tr(lang, label)).id;
        let key_input = ui
            .add(
                egui::TextEdit::singleline(&mut self.key)
                    .password(true)
                    .background_color(egui::Color32::from_rgb(242, 245, 249))
                    .desired_width(300.0),
            )
            .labelled_by(key_label);
        if key_input.changed() {
            self.credential_status = None;
        }
        if !credentials::AVAILABLE {
            return;
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.key.trim().is_empty(), egui::Button::new(tr(lang, "Save key"))).on_hover_text(tr(lang, "Store or replace the key in Windows Credential Manager for this Windows account.")).clicked() {
                self.credential_status = Some(match credentials::save(self.key.trim()) {
                    Ok(()) => ("Key saved to Windows Credential Manager.", false),
                    Err(_) => ("Could not save the key. It is still available for this session.", true),
                });
            }
            if ui.button(tr(lang, "Forget saved key")).on_hover_text(tr(lang, "Remove the saved key from this PC and clear this field. This does not revoke the key at OpenAI.")).clicked() {
                self.credential_status = Some(match credentials::forget() {
                    Ok(()) => {
                        self.key.clear();
                        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), key_input.id) {
                            state.clear_undoer();
                            state.store(ui.ctx(), key_input.id);
                        }
                        ("Saved key removed.", false)
                    }
                    Err(_) => ("Could not remove the saved key from Windows Credential Manager.", true),
                });
            }
        });
        if let Some((message, error)) = self.credential_status {
            let mut text = RichText::new(tr(lang, message));
            if error {
                text = text.color(ui.visuals().error_fg_color);
            }
            ui.label(text);
        }
    }

    fn poll_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let mut ended = false;
        loop {
            match job.events.try_recv() {
                Ok(Event::Progress(text)) if !self.stopping => {
                    self.status = text;
                    self.can_retry = false;
                    self.error = false;
                }
                Ok(Event::ChunkProgress { processed, total }) if !self.stopping => {
                    self.chunk_progress = Some((processed, total));
                }
                Ok(Event::Retry(text)) if !self.stopping => {
                    self.status = text;
                    self.can_retry = true;
                    self.error = true;
                }
                Ok(Event::OriginalReady(markdown, has_speech)) => {
                    self.original = Some(markdown);
                    self.has_speech = has_speech;
                    self.preview = Edition::Original;
                }
                Ok(Event::SummaryReady(summary)) if !self.stopping => {
                    self.summary = Some(summary);
                    self.preview = Edition::Summary;
                    self.status =
                        "Summary ready. Review it against the transcript before sharing.".into();
                    self.error = false;
                    ended = true;
                    break;
                }
                Ok(Event::Done(cleaned)) if !self.stopping => {
                    self.cleaned = cleaned;
                    self.status = if self.cleaned.is_some() {
                        "Done. Review the cleaned version against the original before relying on edits."
                    } else {
                        "Transcription complete. Save the original to keep the result."
                    }.into();
                    self.error = false;
                    ended = true;
                    break;
                }
                Ok(Event::CleanupFailed(message)) if !self.stopping => {
                    self.status = format!(
                        "Cleanup stopped: {message} You can still save the original transcript."
                    );
                    self.error = true;
                    ended = true;
                    break;
                }
                Ok(
                    Event::Canceled
                    | Event::Done(_)
                    | Event::CleanupFailed(_)
                    | Event::SummaryReady(_),
                ) => {
                    self.status = if self.summarizing {
                        "Summary canceled. The transcript is still available."
                    } else if self.original.is_some() {
                        "Cleanup canceled. You can still save the original transcript."
                    } else {
                        "Job canceled. No partial transcript was exported."
                    }
                    .into();
                    self.error = false;
                    ended = true;
                    break;
                }
                Ok(Event::Failed(message)) => {
                    self.status = message;
                    self.error = true;
                    ended = true;
                    break;
                }
                Ok(_) => (),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.status = "The upload worker stopped unexpectedly.".into();
                    self.error = true;
                    ended = true;
                    break;
                }
            }
        }
        if ended {
            self.job = None;
            self.can_retry = false;
            self.stopping = false;
            self.summarizing = false;
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn save(&mut self, path: PathBuf, edition: Edition, overwrite: bool) {
        let markdown = match edition {
            Edition::Original => &self.original,
            Edition::Cleaned => &self.cleaned,
            Edition::Summary => &self.summary,
        };
        let Some(markdown) = markdown else {
            return;
        };
        match export::save(&path, markdown, overwrite) {
            Ok(()) => {
                self.error = false;
                self.status = format!("Saved to {}", path.display());
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && !overwrite => {
                self.overwrite = Some((path, edition));
            }
            Err(e) => {
                self.error = true;
                self.status = format!("Could not save Markdown: {e}");
            }
        }
    }

    fn choose_save(&mut self, edition: Edition) {
        let name = match edition {
            Edition::Original => "motamot-transcript.md",
            Edition::Cleaned => "motamot-transcript-cleaned.md",
            Edition::Summary => "motamot-summary.md",
        };
        if let Some(mut path) = rfd::FileDialog::new()
            .add_filter("Markdown", &["md"])
            .set_file_name(name)
            .save_file()
        {
            match path.extension().and_then(|ext| ext.to_str()) {
                Some(ext) if ext.eq_ignore_ascii_case("md") => (),
                None if path.extension().is_none() => {
                    path.set_extension("md");
                }
                _ => {
                    self.status = "Choose a .md filename.".into();
                    self.error = true;
                    return;
                }
            }
            self.save(path, edition, false);
        }
    }
}

const INK: egui::Color32 = egui::Color32::from_rgb(27, 37, 55);
const MUTED: egui::Color32 = egui::Color32::from_rgb(92, 105, 122);
const ACCENT: egui::Color32 = egui::Color32::from_rgb(49, 91, 177);
const BORDER: egui::Color32 = egui::Color32::from_rgb(220, 226, 234);

fn configure_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "noto-regular".into(),
        egui::FontData::from_static(include_bytes!("../assets/fonts/NotoSans-Regular.ttf")).into(),
    );
    fonts.font_data.insert(
        "noto-bold".into(),
        egui::FontData::from_static(include_bytes!("../assets/fonts/NotoSans-Bold.ttf")).into(),
    );
    let proportional = fonts
        .families
        .get_mut(&egui::FontFamily::Proportional)
        .unwrap();
    proportional.insert(0, "noto-regular".into());
    let mut bold_fonts = proportional.clone();
    bold_fonts[0] = "noto-bold".into();
    fonts.families.insert(bold_family(), bold_fonts);
    ctx.set_fonts(fonts);
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::light();
    style.visuals.override_text_color = Some(INK);
    style.visuals.panel_fill = egui::Color32::from_rgb(244, 246, 249);
    style.visuals.window_fill = egui::Color32::WHITE;
    style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(239, 243, 248);
    style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(226, 235, 248);
    style.visuals.selection.bg_fill = egui::Color32::from_rgb(209, 225, 248);
    style.visuals.selection.stroke = egui::Stroke::new(1.0_f32, ACCENT);
    style.spacing.item_spacing = egui::vec2(9.0, 9.0);
    style.spacing.button_padding = egui::vec2(13.0, 8.0);
    style.spacing.interact_size.y = 34.0;
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(14.5));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
    ctx.set_style(style);
}

fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(egui::Color32::WHITE)
        .stroke(egui::Stroke::new(1.0_f32, BORDER))
        .corner_radius(12)
        .inner_margin(18)
}

fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text)
        .size(13.0)
        .line_height(Some(19.0))
        .color(MUTED)
}

fn bold_family() -> egui::FontFamily {
    egui::FontFamily::Name("noto-bold".into())
}

fn bold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(bold_family())
}

fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(bold(text).size(13.5).color(egui::Color32::WHITE))
        .fill(ACCENT)
        .stroke(egui::Stroke::NONE)
        .corner_radius(7)
        .min_size(egui::vec2(150.0, 36.0))
}

fn preview_layout(line: &str, size: f32, heading: bool) -> egui::text::LayoutJob {
    use egui::{FontFamily, FontId, TextFormat, text::LayoutJob};

    let mut job = LayoutJob::default();
    let format = |family: FontFamily, italic: bool| TextFormat {
        font_id: FontId::new(size, family),
        line_height: Some(if heading { size + 8.0 } else { 23.0 }),
        color: INK,
        italics: italic,
        ..Default::default()
    };
    let regular = || {
        if heading {
            bold_family()
        } else {
            FontFamily::Proportional
        }
    };
    let mut remaining = line;
    if let Some(item) = remaining
        .strip_prefix("- ")
        .or_else(|| remaining.strip_prefix("* "))
    {
        job.append("•  ", 0.0, format(regular(), false));
        remaining = item;
    }
    while !remaining.is_empty() {
        let marker = ["**", "`", "*"]
            .into_iter()
            .filter_map(|marker| remaining.find(marker).map(|position| (position, marker)))
            .min_by_key(|(position, marker)| (*position, std::cmp::Reverse(marker.len())));
        let Some((start, marker)) = marker else {
            job.append(remaining, 0.0, format(regular(), false));
            break;
        };
        job.append(&remaining[..start], 0.0, format(regular(), false));
        let after_marker = &remaining[start + marker.len()..];
        if let Some(end) = after_marker.find(marker) {
            let family = match marker {
                "**" => bold_family(),
                "`" => FontFamily::Monospace,
                _ => regular(),
            };
            job.append(&after_marker[..end], 0.0, format(family, marker == "*"));
            remaining = &after_marker[end + marker.len()..];
        } else {
            job.append(marker, 0.0, format(regular(), false));
            remaining = after_marker;
        }
    }
    job
}

impl App {
    fn start_transcription(&mut self, ctx: &egui::Context) {
        match Job::spawn(
            self.files.clone(),
            self.key.trim().into(),
            self.language,
            self.cleanup,
        ) {
            Ok(job) => {
                self.original = None;
                self.cleaned = None;
                self.summary = None;
                self.has_speech = false;
                self.preview = Edition::Original;
                self.summarizing = false;
                self.job = Some(job);
                self.status = "Preparing meeting…".into();
                self.chunk_progress = None;
                self.error = false;
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Err(e) => {
                self.status = format!("Could not start the upload worker: {e}");
                self.error = true;
            }
        }
    }

    fn start_summary(&mut self, ctx: &egui::Context) {
        let Some(original) = &self.original else {
            return;
        };
        match Job::spawn_summary(original.clone(), self.key.trim().into()) {
            Ok(job) => {
                self.summarizing = true;
                self.job = Some(job);
                self.status = "Preparing summary…".into();
                self.error = false;
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Err(e) => {
                self.status = format!("Could not start the summary worker: {e}");
                self.error = true;
            }
        }
    }

    fn setup_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let lang = self.ui_language();
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(bold("01").size(12.0).color(ACCENT));
                ui.label(bold(tr(lang, "Meeting audio")).size(16.0));
            });
            ui.label(muted(tr(lang, "Add consecutive MP3 recordings in order.")));
            ui.add_space(3.0);
            if ui.button(tr(lang, "+  Add MP3s")).clicked()
                && let Some(paths) = rfd::FileDialog::new().add_filter(tr(lang, "MP3 audio"), &["mp3"]).pick_files()
            {
                for path in paths {
                    if !self.files.contains(&path) {
                        self.files.push(path);
                        self.selected = Some(self.files.len() - 1);
                    }
                }
            }
            ui.add_space(2.0);
            egui::Frame::new().fill(egui::Color32::from_rgb(247, 249, 252)).corner_radius(6).inner_margin(8).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical().id_salt("files").max_height(105.0).min_scrolled_height(42.0).show(ui, |ui| {
                    if self.files.is_empty() {
                        ui.label(muted(tr(lang, "Your recordings will appear here.")));
                    }
                    for (i, path) in self.files.iter().enumerate() {
                        if ui.selectable_label(self.selected == Some(i), format!("{:02}  {}", i + 1, filename(path)))
                            .on_hover_text(path.display().to_string()).clicked() {
                            self.selected = Some(i);
                        }
                    }
                });
            });
            if let Some(i) = self.selected {
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(i > 0, egui::Button::new(tr(lang, "Move up"))).clicked() {
                        self.files.swap(i, i - 1); self.selected = Some(i - 1);
                    }
                    if ui.add_enabled(i + 1 < self.files.len(), egui::Button::new(tr(lang, "Move down"))).clicked() {
                        self.files.swap(i, i + 1); self.selected = Some(i + 1);
                    }
                    if ui.button(tr(lang, "Remove")).clicked() {
                        self.files.remove(i);
                        self.selected = self.files.len().checked_sub(1).map(|last| i.min(last));
                    }
                });
            }
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.label(bold("02").size(12.0).color(ACCENT));
                ui.label(bold(tr(lang, "Transcription settings")).size(16.0));
            });
            ui.add_space(3.0);
            ui.label(bold(tr(lang, "Interface language")).size(13.5));
            let selected_language = match self.language_preference {
                LanguagePreference::System => "System default",
                LanguagePreference::English => "English",
                LanguagePreference::French => "French",
            };
            let previous_preference = self.language_preference;
            egui::ComboBox::from_id_salt("ui-language")
                .selected_text(tr(lang, selected_language))
                .width(220.0)
                .show_ui(ui, |ui| {
                    for (preference, label) in [
                        (LanguagePreference::System, "System default"),
                        (LanguagePreference::English, "English"),
                        (LanguagePreference::French, "French"),
                    ] {
                        ui.selectable_value(&mut self.language_preference, preference, tr(lang, label));
                    }
                });
            if self.language_preference != previous_preference {
                self.language_save_failed = i18n::save(self.language_preference).is_err();
            }
            if self.language_save_failed {
                ui.label(muted(tr(lang, "Could not save the language setting. It will apply for this session.")));
            }
            ui.add_space(5.0);
            self.key_controls(ui);
            ui.add_space(3.0);
            ui.label(bold(tr(lang, "Recording language")).size(13.5));
            egui::ComboBox::from_id_salt("language").selected_text(tr(lang, self.language.label())).width(220.0).show_ui(ui, |ui| {
                for language in [Language::Auto, Language::English, Language::French] {
                    ui.selectable_value(&mut self.language, language, tr(lang, language.label()));
                }
            });
            ui.add_space(4.0);
            ui.checkbox(&mut self.cleanup, tr(lang, "Clean up transcript with AI"));
            if self.cleanup {
                ui.label(muted(tr(lang, "Sends transcript text to OpenAI after transcription. The original is kept separately.")));
            }
            ui.add_space(8.0);
            let valid = !self.files.is_empty() && !self.key.trim().is_empty();
            if ui.add_enabled(valid, primary(tr(lang, "Start transcription"))).clicked() {
                if self.original.is_some() || self.summary.is_some() {
                    self.confirm_new = true;
                } else {
                    self.start_transcription(ctx);
                }
            }
            ui.label(muted(tr(lang, "Audio is sent to OpenAI. API charges may apply; only upload recordings you can share.")));
        });
    }

    fn activity(&mut self, ui: &mut egui::Ui) {
        let lang = self.ui_language();
        if self.status.is_empty() && self.job.is_none() {
            return;
        }
        ui.add_space(10.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if self.job.is_some() && !self.can_retry { ui.spinner(); }
                let color = if self.error { egui::Color32::from_rgb(174, 55, 55) } else { ACCENT };
                ui.label(bold(tr(lang, if self.error { "Needs attention" } else if self.job.is_some() { "In progress" } else { "Activity" })).color(color));
            });
            if !self.status.is_empty() { ui.label(i18n::status(lang, &self.status)); }
            if let Some((processed, total)) = self.chunk_progress { ui.label(i18n::chunk_progress(lang, processed, total)); }
            if self.can_retry { ui.label(muted(tr(lang, "Completed chunks are kept. A retry may repeat a request OpenAI already processed."))); }
            if let Some(job) = &self.job {
                ui.horizontal_wrapped(|ui| {
                    if self.can_retry && ui.button(tr(lang, "Retry current chunk")).clicked() {
                        let _ = job.retry.send(());
                        self.can_retry = false;
                        self.error = false;
                        self.status = "Retrying…".into();
                    }
                    let label = if self.summarizing { "Cancel summary" } else if self.original.is_some() { "Cancel cleanup" } else { "Cancel transcription" };
                    if ui.add_enabled(!self.stopping, egui::Button::new(tr(lang, label))).clicked() {
                        self.stopping = true;
                        self.can_retry = false;
                        self.error = false;
                        self.status = "Canceling… OpenAI may still process a submitted request.".into();
                        job.cancel.cancel();
                    }
                });
            }
        });
    }

    fn preview_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let lang = self.ui_language();
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(440.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(bold(tr(lang, "Your meeting")).size(19.0));
                ui.label(muted(tr(lang, if self.original.is_some() { "Ready to review" } else { "Transcript and summary" })));
            });
            ui.label(muted(tr(lang, "Review, copy, or save your meeting notes.")));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for (edition, label, available) in [
                    (Edition::Original, "Original", self.original.is_some()),
                    (Edition::Cleaned, "Cleaned", self.cleaned.is_some()),
                    (Edition::Summary, "Summary", self.summary.is_some()),
                ] {
                    if ui.add_enabled(available, egui::Button::selectable(self.preview == edition, tr(lang, label))).clicked() { self.preview = edition; }
                }
            });
            ui.separator();
            let content = match self.preview {
                Edition::Original => self.original.as_ref(),
                Edition::Cleaned => self.cleaned.as_ref(),
                Edition::Summary => self.summary.as_ref(),
            };
            if let Some(content) = content {
                let content = content.clone();
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr(lang, "Copy text")).clicked() { ctx.copy_text(content.clone()); self.status = "Copied to clipboard.".into(); self.error = false; }
                    if ui.button(tr(lang, "Save Markdown…")).clicked() { self.choose_save(self.preview); }
                });
                if self.preview == Edition::Cleaned { ui.label(muted(tr(lang, "AI-edited text. Compare it with the original before relying on it."))); }
                if self.preview == Edition::Summary { ui.label(muted(tr(lang, "AI-generated summary. Check decisions and action items against the original."))); }
                ui.add_space(9.0);
                egui::ScrollArea::vertical().id_salt("preview").auto_shrink([false, false]).max_height((ui.available_height() - 105.0).max(250.0)).show(ui, |ui| {
                    egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 8)).show(ui, |ui| {
                        ui.set_max_width(ui.available_width().min(760.0));
                        ui.spacing_mut().item_spacing.y = 3.0;
                        for (index, original_line) in content.lines().enumerate() {
                            let localized;
                            let line = if index == 0 && original_line == "# Meeting transcript" {
                                localized = format!("# {}", tr(lang, "Meeting transcript"));
                                localized.as_str()
                            } else if let Some(part) = original_line.strip_prefix("## Part ") {
                                localized = format!("## {} {part}", tr(lang, "Part"));
                                localized.as_str()
                            } else if original_line == "_No speech returned._" {
                                tr(lang, "No speech returned.")
                            } else { original_line };
                            let (text, size, heading) = if let Some(t) = line.strip_prefix("# ") { (t, 23.0, true) }
                                else if let Some(t) = line.strip_prefix("## ") { (t, 18.0, true) }
                                else if let Some(t) = line.strip_prefix("### ") { (t, 16.0, true) }
                                else { (line, 15.0, false) };
                            if text.trim().is_empty() { ui.add_space(9.0); continue; }
                            if heading { ui.add_space(6.0); }
                            ui.add(egui::Label::new(preview_layout(text, size, heading)).wrap().selectable(true));
                        }
                    });
                });
            } else {
                ui.add_space(45.0);
                ui.vertical_centered(|ui| {
                    ui.label(bold(tr(lang, "Your transcript will appear here")).size(18.0));
                    ui.label(muted(tr(lang, "Add recordings and start transcription to see the result.")));
                });
                ui.add_space(120.0);
            }
            if self.original.is_some() {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let can_summarize = self.job.is_none() && self.has_speech && !self.key.trim().is_empty();
                    if ui.add_enabled(can_summarize, primary(tr(lang, if self.summary.is_some() { "Regenerate summary" } else { "Generate summary" }))).clicked() {
                        if self.summary.is_some() { self.confirm_summary = true; } else { self.start_summary(ctx); }
                    }
                    ui.label(muted(tr(lang, "Uses the original transcript · sends text to OpenAI · extra API cost")));
                });
                if !self.has_speech { ui.label(muted(tr(lang, "A summary requires a transcript with speech."))); }
            }
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.poll_job(ctx);
        let lang = self.ui_language();
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(bold("M").size(18.0).color(ACCENT));
                ui.label(bold("Mot à Mot").size(23.0));
                ui.label(muted(tr(lang, "MEETING TRANSCRIPTION")));
            });
            ui.label(muted(tr(lang, "From recording to notes, in one place.")));
            ui.add_space(12.0);
            let idle = self.job.is_none()
                && self.overwrite.is_none()
                && !self.confirm_new
                && !self.confirm_summary;
            if ui.available_width() >= 850.0 {
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(330.0, ui.available_height()),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("setup")
                                .show(ui, |ui| {
                                    if self.job.is_some() || self.error {
                                        self.activity(ui);
                                        ui.add_space(10.0);
                                    }
                                    ui.add_enabled_ui(idle, |ui| self.setup_panel(ui, ctx));
                                    if self.job.is_none() && !self.error {
                                        self.activity(ui);
                                    }
                                });
                        },
                    );
                    ui.add_space(6.0);
                    ui.vertical(|ui| self.preview_panel(ui, ctx));
                });
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("compact")
                    .show(ui, |ui| {
                        if self.job.is_some() || self.error {
                            self.activity(ui);
                            ui.add_space(10.0);
                        }
                        ui.add_enabled_ui(idle, |ui| self.setup_panel(ui, ctx));
                        if self.job.is_none() && !self.error {
                            self.activity(ui);
                        }
                        ui.add_space(10.0);
                        self.preview_panel(ui, ctx);
                    });
            }
        });
        if self.confirm_new {
            egui::Window::new(tr(lang, "Start a new transcription?")).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label(tr(lang, "This replaces the current transcript and summary in the app. Save anything you want to keep first."));
                ui.horizontal(|ui| {
                    if ui.button(tr(lang, "Keep current results")).clicked() { self.confirm_new = false; }
                    if ui.button(tr(lang, "Start new transcription")).clicked() {
                        self.confirm_new = false;
                        self.start_transcription(ctx);
                    }
                });
            });
        }
        if self.confirm_summary {
            egui::Window::new(tr(lang, "Regenerate summary?")).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label(tr(lang, "A new summary will replace the current one. Save it first if you want to keep it."));
                ui.horizontal(|ui| {
                    if ui.button(tr(lang, "Keep current summary")).clicked() { self.confirm_summary = false; }
                    if ui.button(tr(lang, "Regenerate")).clicked() {
                        self.confirm_summary = false;
                        self.start_summary(ctx);
                    }
                });
            });
        }
        if let Some((path, edition)) = self.overwrite.clone() {
            egui::Window::new(tr(lang, "Replace existing file?"))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(path.display().to_string());
                    ui.horizontal(|ui| {
                        if ui.button(tr(lang, "Keep existing file")).clicked() {
                            self.overwrite = None;
                        }
                        if ui.button(tr(lang, "Replace")).clicked() {
                            self.overwrite = None;
                            self.save(path, edition, true);
                        }
                    });
                });
        }
    }
}

#[cfg(test)]
mod ui_tests {
    use super::{bold_family, preview_layout};

    #[test]
    fn preview_renders_bullets_and_matched_emphasis_without_changing_unmatched_text() {
        let bullet = preview_layout("- **Alice** will review.", 15.0, false);
        assert_eq!(bullet.text, "•  Alice will review.");
        assert!(
            bullet
                .sections
                .iter()
                .any(|section| section.format.font_id.family == bold_family())
        );
        assert_eq!(
            preview_layout("Unmatched ** marker", 15.0, false).text,
            "Unmatched ** marker"
        );
        assert_eq!(
            preview_layout("**Été** et **会議**", 15.0, false).text,
            "Été et 会議"
        );
        assert_eq!(
            preview_layout("Use `code` and *emphasis*.", 15.0, false).text,
            "Use code and emphasis."
        );
    }
}
