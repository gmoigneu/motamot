// SPDX-License-Identifier: AGPL-3.0-only
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod audio;
mod credentials;
mod export;
mod job;

use std::{path::PathBuf, sync::mpsc::TryRecvError, time::Duration};

use api::Language;
use eframe::egui::{self, RichText};
use job::{Event, Job, filename};

fn main() -> eframe::Result<()> {
    eframe::run_native(
        "Mot à Mot",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([730.0, 650.0])
                .with_min_inner_size([530.0, 550.0]),
            ..Default::default()
        },
        Box::new(|_| Ok(Box::new(App::new()))),
    )
}

#[derive(Clone, Copy)]
enum Edition {
    Original,
    Cleaned,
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
    error: bool,
    can_retry: bool,
    stopping: bool,
    original: Option<String>,
    cleaned: Option<String>,
    overwrite: Option<(PathBuf, Edition)>,
}

impl App {
    fn new() -> Self {
        let mut app = Self::default();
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
        let label = if credentials::AVAILABLE {
            "OpenAI API key"
        } else {
            "OpenAI API key (this session only)"
        };
        let key_label = ui.label(label).id;
        let key_input = ui
            .add(
                egui::TextEdit::singleline(&mut self.key)
                    .password(true)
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
            if ui.add_enabled(!self.key.trim().is_empty(), egui::Button::new("Save key")).on_hover_text("Store or replace the key in Windows Credential Manager for this Windows account.").clicked() {
                self.credential_status = Some(match credentials::save(self.key.trim()) {
                    Ok(()) => ("Key saved to Windows Credential Manager.", false),
                    Err(_) => ("Could not save the key. It is still available for this session.", true),
                });
            }
            if ui.button("Forget saved key").on_hover_text("Remove the saved key from this PC and clear this field. This does not revoke the key at OpenAI.").clicked() {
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
            let mut text = RichText::new(message);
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
                Ok(Event::Retry(text)) if !self.stopping => {
                    self.status = text;
                    self.can_retry = true;
                    self.error = true;
                }
                Ok(Event::OriginalReady(markdown)) => self.original = Some(markdown),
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
                Ok(Event::Canceled | Event::Done(_) | Event::CleanupFailed(_)) => {
                    self.status = if self.original.is_some() {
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
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn save(&mut self, path: PathBuf, edition: Edition, overwrite: bool) {
        let markdown = match edition {
            Edition::Original => &self.original,
            Edition::Cleaned => &self.cleaned,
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
                    self.status = "Choose a .md filename for the transcript.".into();
                    self.error = true;
                    return;
                }
            }
            self.save(path, edition, false);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.poll_job(ctx);
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Mot à Mot");
            ui.label("Add MP3s from one meeting. Put consecutive recordings in the order they were recorded.");
            ui.separator();
            let idle = self.job.is_none() && self.overwrite.is_none();
            ui.add_enabled_ui(idle, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Add MP3s…").clicked()
                        && let Some(paths) = rfd::FileDialog::new().add_filter("MP3 audio", &["mp3"]).pick_files()
                    {
                        for path in paths {
                            if !self.files.contains(&path) {
                                self.files.push(path);
                                self.selected = Some(self.files.len() - 1);
                            }
                        }
                    }
                    if let Some(i) = self.selected {
                        if ui.add_enabled(i > 0, egui::Button::new("Move up")).clicked() {
                            self.files.swap(i, i - 1);
                            self.selected = Some(i - 1);
                        }
                        if ui.add_enabled(i + 1 < self.files.len(), egui::Button::new("Move down")).clicked() {
                            self.files.swap(i, i + 1);
                            self.selected = Some(i + 1);
                        }
                        if ui.button("Remove").clicked() {
                            self.files.remove(i);
                            self.selected = self.files.len().checked_sub(1).map(|last| i.min(last));
                        }
                    }
                });
                let queue_height = (ui.available_height() * 0.30).clamp(75.0, 170.0);
                egui::ScrollArea::vertical().max_height(queue_height).show(ui, |ui| {
                    if self.files.is_empty() {
                        ui.label("No files selected.");
                    }
                    for (i, path) in self.files.iter().enumerate() {
                        if ui.selectable_label(self.selected == Some(i), format!("{}. {}", i + 1, filename(path)))
                            .on_hover_text(path.display().to_string()).clicked()
                        {
                            self.selected = Some(i);
                        }
                    }
                });
                ui.separator();
                self.key_controls(ui);
                ui.horizontal(|ui| {
                    egui::ComboBox::from_label("Recording language")
                        .selected_text(self.language.label())
                        .show_ui(ui, |ui| {
                            for language in [Language::Auto, Language::English, Language::French] {
                                ui.selectable_value(&mut self.language, language, language.label());
                            }
                        });
                });
                ui.checkbox(&mut self.cleanup, "Optional AI cleanup after transcription");
                ui.label("Starting sends audio to OpenAI and may incur charges. Only upload meetings you have permission to share.");
                if self.cleanup {
                    ui.label("Cleanup also sends transcript text to OpenAI, may add cost, and can introduce mistakes. The original is kept separately.");
                }
                if self.original.is_some() && self.job.is_none() {
                    ui.label("Save the completed transcript before starting another job if you want to keep it.");
                }
                ui.horizontal(|ui| {
                    let valid = !self.files.is_empty() && !self.key.trim().is_empty();
                    if ui.add_enabled(valid, egui::Button::new("Start transcription")).clicked() {
                        match Job::spawn(self.files.clone(), self.key.trim().into(), self.language, self.cleanup) {
                            Ok(job) => {
                                self.original = None;
                                self.cleaned = None;
                                self.job = Some(job);
                                self.status = "Preparing meeting…".into();
                                self.error = false;
                                ctx.request_repaint_after(Duration::from_millis(100));
                            }
                            Err(e) => {
                                self.status = format!("Could not start the upload worker: {e}");
                                self.error = true;
                            }
                        }
                    }
                    if ui.add_enabled(self.job.is_none() && self.original.is_some(), egui::Button::new("Save original…")).clicked() {
                        self.choose_save(Edition::Original);
                    }
                    if self.cleaned.is_some() && ui.button("Save cleaned…").clicked() {
                        self.choose_save(Edition::Cleaned);
                    }
                });
            });
            if let Some(job) = &self.job {
                ui.horizontal(|ui| {
                    if self.can_retry && ui.button("Retry current chunk").clicked() {
                        let _ = job.retry.send(());
                        self.can_retry = false;
                        self.error = false;
                        self.status = "Retrying…".into();
                    }
                    let cancel_label = if self.original.is_some() { "Cancel cleanup" } else { "Cancel job" };
                    if ui.add_enabled(!self.stopping, egui::Button::new(cancel_label)).clicked() {
                        self.stopping = true;
                        self.can_retry = false;
                        self.error = false;
                        self.status = "Canceling… OpenAI may still process an already submitted request.".into();
                        job.cancel.cancel();
                    }
                    if !self.can_retry {
                        ui.spinner();
                    }
                });
            }
            if !self.status.is_empty() {
                ui.separator();
                let mut status = RichText::new(&self.status);
                if self.error { status = status.color(ui.visuals().error_fg_color); }
                ui.label(status);
                if self.can_retry {
                    ui.label("Completed chunks are kept. Retrying may repeat a request that OpenAI already processed.");
                }
            }
        });
        if let Some((path, edition)) = self.overwrite.clone() {
            egui::Window::new("Replace existing transcript?")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(path.display().to_string());
                    ui.horizontal(|ui| {
                        if ui.button("Keep existing file").clicked() {
                            self.overwrite = None;
                        }
                        if ui.button("Replace").clicked() {
                            self.overwrite = None;
                            self.save(path, edition, true);
                        }
                    });
                });
        }
    }
}
