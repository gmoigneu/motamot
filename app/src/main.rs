#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[path = "../../src/api.rs"]
mod api;
#[path = "../../src/audio.rs"]
mod audio;
#[path = "../../src/credentials.rs"]
mod credentials;
#[path = "../../src/export.rs"]
mod export;
#[path = "../../src/i18n.rs"]
mod i18n;
#[path = "../../src/job.rs"]
mod job;
mod markdown;

use std::{path::PathBuf, time::Duration};

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, App, AppContext, Bounds, Context, ExternalPaths, IntoElement,
    ParentElement, PathPromptOptions, Render, Styled, Window, WindowBounds, WindowOptions, div,
    linear_color_stop, linear_gradient, px, rgb, rgba, size,
};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Screen {
    #[default]
    Welcome,
    Connect,
    Upload,
    Results,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ResultView {
    #[default]
    Original,
    Cleaned,
    Summary,
}

struct Preview {
    screen: Screen,
    key_input: Option<gpui::Entity<gpui_base::input::InputState>>,
    key_input_subscription: Option<gpui::Subscription>,
    key: String,
    checking: bool,
    verified: bool,
    generation: u64,
    language_preference: i18n::Preference,
    files: Vec<PathBuf>,
    job: Option<job::Job>,
    original: Option<String>,
    has_speech: bool,
    summary: Option<String>,
    cleaned: Option<String>,
    result_view: ResultView,
    audio_language: api::Language,
    cleanup: bool,
    status: String,
    chunk_progress: Option<(usize, usize)>,
    retry: bool,
    confirm_reset: bool,
    start_after_reset: bool,
    close_prompt_open: bool,
    message: Option<String>,
}

impl Preview {
    fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            screen: Screen::Welcome,
            key_input: None,
            key_input_subscription: None,
            key: credentials::load().ok().flatten().unwrap_or_default(),
            checking: false,
            verified: false,
            generation: 0,
            language_preference: i18n::load(),
            files: vec![],
            job: None,
            original: None,
            has_speech: false,
            summary: None,
            cleaned: None,
            result_view: ResultView::Original,
            audio_language: api::Language::Auto,
            cleanup: false,
            status: String::new(),
            chunk_progress: None,
            retry: false,
            confirm_reset: false,
            start_after_reset: false,
            close_prompt_open: false,
            message: None,
        }
    }

    fn start_job(&mut self, summary: bool, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        let result = if summary {
            if !self.has_speech {
                self.status = "A summary requires a transcript with speech.".into();
                cx.notify();
                return;
            }
            if self.summary.is_some() {
                self.status = "Save your summary before starting another one.".into();
                cx.notify();
                return;
            }
            match self.original.clone() {
                Some(text) => job::Job::spawn_summary(text, self.key.clone()),
                None => return,
            }
        } else {
            if self.original.is_some() {
                self.confirm_reset = true;
                self.start_after_reset = true;
                cx.notify();
                return;
            }
            if self.files.is_empty() {
                self.message = Some("Add an MP3 recording first.".into());
                cx.notify();
                return;
            }
            job::Job::spawn(
                self.files.clone(),
                self.key.clone(),
                self.audio_language,
                self.cleanup,
            )
        };
        match result {
            Ok(job) => {
                self.job = Some(job);
                if !summary {
                    self.chunk_progress = None;
                }
                self.status = if summary {
                    "Writing meeting summary…"
                } else {
                    "Preparing recordings…"
                }
                .into();
                self.retry = false;
                self.message = None;
            }
            Err(_) => {
                self.message = Some("Could not start the worker.".into());
                cx.notify();
                return;
            }
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        this.poll_job(cx);
                        this.job.is_some()
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn reset_result(&mut self, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        let start = self.start_after_reset;
        self.original = None;
        self.cleaned = None;
        self.summary = None;
        self.has_speech = false;
        self.result_view = ResultView::Original;
        self.status.clear();
        self.chunk_progress = None;
        self.message = None;
        self.retry = false;
        self.confirm_reset = false;
        self.start_after_reset = false;
        self.screen = Screen::Upload;
        if start {
            self.start_job(false, cx);
        } else {
            cx.notify();
        }
    }

    fn poll_job(&mut self, cx: &mut Context<Self>) {
        let mut events = Vec::new();
        if let Some(job) = &self.job {
            loop {
                match job.events.try_recv() {
                    Ok(event) => events.push(event),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        let terminal = events.iter().any(|event| {
                            matches!(
                                event,
                                job::Event::Done(_)
                                    | job::Event::SummaryReady(_)
                                    | job::Event::CleanupFailed(_)
                                    | job::Event::Failed(_)
                                    | job::Event::Canceled
                            )
                        });
                        if !terminal {
                            events.push(job::Event::Failed(
                                "The worker stopped unexpectedly.".into(),
                            ));
                        }
                        break;
                    }
                }
            }
        }
        let mut done = false;
        for event in events {
            match event {
                job::Event::Progress(text) => {
                    self.status = text;
                    self.retry = false;
                }
                job::Event::ChunkProgress { processed, total } => {
                    self.chunk_progress = Some((processed, total));
                }
                job::Event::Retry(text) => {
                    self.status = text;
                    self.retry = true;
                }
                job::Event::OriginalReady(text, has_speech) => {
                    self.has_speech = has_speech;
                    self.original = Some(text);
                }
                job::Event::SummaryReady(text) => {
                    self.summary = Some(text);
                    self.result_view = ResultView::Summary;
                    self.status = "Review the summary against the transcript.".into();
                    done = true;
                }
                job::Event::Done(cleaned) => {
                    self.cleaned = cleaned;
                    self.screen = Screen::Results;
                    self.status = if self.has_speech {
                        "Transcription complete."
                    } else {
                        "No speech was returned. Check the recording and try again."
                    }
                    .into();
                    done = true;
                }
                job::Event::CleanupFailed(text) => {
                    self.status = text.into();
                    self.screen = Screen::Results;
                    done = true;
                }
                job::Event::Failed(text) => {
                    if self.original.is_some() {
                        self.screen = Screen::Results;
                    }
                    self.status = text;
                    done = true;
                }
                job::Event::Canceled => {
                    if self.original.is_some() {
                        self.screen = Screen::Results;
                    }
                    self.status = "Canceled.".into();
                    done = true;
                }
            }
        }
        if done {
            self.job = None;
            self.retry = false;
        }
        cx.notify();
    }

    fn save_result(&mut self, cx: &mut Context<Self>) {
        let text = match self.result_view {
            ResultView::Original => self.original.clone(),
            ResultView::Cleaned => self.cleaned.clone(),
            ResultView::Summary => self.summary.clone(),
        };
        let Some(text) = text else { return };
        let receiver = cx.prompt_for_new_path(std::path::Path::new("."), Some("meeting.md"));
        cx.spawn(async move |this, cx| match receiver.await {
            Ok(Ok(Some(path))) => {
                let result = export::save(&path, &text, false);
                let _ = this.update(cx, |this, cx| {
                    this.status = match result {
                        Ok(()) => "Saved.".into(),
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                            "That file already exists; choose a new name.".into()
                        }
                        Err(_) => "Could not save the file.".into(),
                    };
                    cx.notify();
                });
            }
            Ok(Ok(None)) => (),
            _ => {
                let _ = this.update(cx, |this, cx| {
                    this.status = "Could not open the save dialog.".into();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn check_key(&mut self, cx: &mut Context<Self>) {
        if self.checking || self.key.trim().is_empty() {
            return;
        }
        self.checking = true;
        self.message = None;
        let key = self.key.trim().to_owned();
        let generation = self.generation;
        let task = cx
            .background_spawn(async move { verify_key(&key, "https://api.openai.com/v1/models") });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                if this.generation == generation {
                    match result { Ok(()) => { this.verified = true; this.message = Some("Key verified. Model access and billing are checked when you transcribe.".into()); }, Err(error) => { this.verified = false; this.message = Some(error.into()); } }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn add_files(&mut self, paths: impl IntoIterator<Item = PathBuf>, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        let mut rejected = 0;
        for path in paths {
            if !is_mp3(&path) || !path.is_file() {
                rejected += 1;
            } else if !self.files.contains(&path) {
                self.files.push(path);
            }
        }
        self.message = (rejected > 0).then(|| "Only existing MP3 files can be added.".into());
        cx.notify();
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Choose MP3 recordings".into()),
        });
        cx.spawn(async move |this, cx| match receiver.await {
            Ok(Ok(Some(paths))) => {
                let _ = this.update(cx, |this, cx| this.add_files(paths, cx));
            }
            Ok(Ok(None)) => {}
            Ok(Err(_)) | Err(_) => {
                let _ = this.update(cx, |this, cx| {
                    this.message = Some("The file picker could not be opened.".into());
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

fn verify_key(key: &str, endpoint: &str) -> Result<(), &'static str> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Could not initialize the connection.")?;
    let response = client
        .get(endpoint)
        .bearer_auth(key)
        .send()
        .map_err(|_| "Could not reach OpenAI. Check your connection and try again.")?;
    match response.status().as_u16() {
        200..=299 => Ok(()),
        401 => Err("OpenAI did not accept this key."),
        403 => Err("This key does not have permission to list models."),
        429 => Err("OpenAI is rate limiting this request. Try again later."),
        _ => Err("OpenAI could not verify the key. Try again later."),
    }
}

fn markdown_view(text: &str) -> impl IntoElement {
    let blocks = markdown::parse(text)
        .into_iter()
        .map(|block| {
            let mut line = div().w_full();
            if let Some(level) = block.heading {
                line = match level {
                    pulldown_cmark::HeadingLevel::H1 => line
                        .text_size(px(23.))
                        .line_height(px(31.))
                        .text_color(rgb(0xf8eef7)),
                    _ => line
                        .text_size(px(19.))
                        .line_height(px(28.))
                        .text_color(rgb(0xe7c6ef)),
                };
            }
            if block.list_item {
                line = line.pl(px(12.));
            }
            line.child(gpui::StyledText::new(block.text).with_highlights(block.highlights))
        })
        .collect::<Vec<_>>();
    div().flex().flex_col().gap_2().children(blocks)
}

fn is_mp3(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.key_input.is_none() {
            let initial_key = self.key.clone();
            let lang = self.language_preference.language(i18n::system_language());
            let label = i18n::tr(lang, "API key").to_owned();
            let input = cx.new(|cx| {
                let mut input = gpui_base::input::InputState::new(window, cx)
                    .masked(true)
                    .default_value(initial_key);
                input.set_accessibility(
                    gpui_base::input::InputAccessibility::new(Some(gpui::Role::PasswordInput))
                        .with_label(Some(label.into()))
                        .with_value_exposed(false),
                );
                input
            });
            let subscription = cx.subscribe(
                &input,
                |this, input, event: &gpui_base::input::InputEvent, cx| {
                    if matches!(event, gpui_base::input::InputEvent::Change) {
                        this.key = input.read(cx).value().to_string();
                        this.generation += 1;
                        this.verified = false;
                        this.message = None;
                        cx.notify();
                    }
                },
            );
            self.key_input = Some(input);
            self.key_input_subscription = Some(subscription);
        }
        let key_input = self.key_input.as_ref().unwrap().clone();
        let screen = self.screen;
        let lang = self.language_preference.language(i18n::system_language());
        let status = self.message.clone();
        let welcome = div()
            .size_full()
            .flex()
            .flex_col()
            .px(px(48.))
            .py(px(40.))
            .child(div().text_sm().text_color(rgb(0xc7a4df)).child("MOT À MOT"))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_size(px(44.))
                                    .line_height(px(50.))
                                    .child(i18n::tr(lang, "Welcome to")),
                            )
                            .child(
                                div()
                                    .text_size(px(44.))
                                    .line_height(px(50.))
                                    .child("Mot à Mot"),
                            )
                            .child(div().h(px(8.)))
                            .child(
                                div()
                                    .text_xl()
                                    .text_color(rgb(0xd6c2d3))
                                    .child(i18n::tr(lang, "Turn meeting recordings")),
                            )
                            .child(
                                div()
                                    .text_xl()
                                    .text_color(rgb(0xd6c2d3))
                                    .child(i18n::tr(lang, "into notes.")),
                            ),
                    )
                    .child(
                        div()
                            .size(px(170.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(0xe1b8f4))
                            .bg(linear_gradient(
                                130.,
                                linear_color_stop(rgb(0x593885), 0.),
                                linear_color_stop(rgb(0xa67cba), 1.),
                            ))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(5.))
                            .children([7., 14., 24., 38., 20., 50., 28., 16., 8.].into_iter().map(
                                |height| {
                                    div()
                                        .w(px(4.))
                                        .h(px(height))
                                        .rounded_full()
                                        .bg(rgb(0xf3d7f5))
                                },
                            ))
                            .with_animation(
                                "orb-glow",
                                Animation::new(Duration::from_secs(5)).repeat(),
                                |element, phase| {
                                    let glow = 0.24 + 0.12 * (phase * std::f32::consts::TAU).sin();
                                    element.shadow(vec![
                                        gpui::BoxShadow::new(
                                            px(0.),
                                            px(0.),
                                            gpui::hsla(0.77, 0.76, 0.65, glow),
                                        )
                                        .blur_radius(px(42.)),
                                    ])
                                },
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_color(rgb(0xc99bec)).child("●  ●  ●"))
                    .child(
                        div()
                            .id("welcome-next")
                            .cursor_pointer()
                            .px(px(30.))
                            .py(px(13.))
                            .rounded_full()
                            .bg(linear_gradient(
                                90.,
                                linear_color_stop(rgb(0xdab4f1), 0.),
                                linear_color_stop(rgb(0xa773ee), 1.),
                            ))
                            .text_color(rgb(0x180d27))
                            .child(i18n::tr(lang, "Next  →"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.screen = Screen::Connect;
                                this.message = None;
                                cx.notify();
                            })),
                    ),
            );
        let connect = div()
            .size_full()
            .flex()
            .flex_col()
            .px(px(48.))
            .py(px(40.))
            .gap_3()
            .child(
                div()
                    .text_size(px(32.))
                    .child(i18n::tr(lang, "Connect OpenAI")),
            )
            .child(div().text_color(rgb(0xd0bdcf)).child(i18n::tr(
                lang,
                "Use your OpenAI API key to enable transcription and summaries.",
            )))
            .child(div().h(px(20.)))
            .child(div().child(i18n::tr(lang, "API key")))
            .child(
                div()
                    .id("key-input")
                    .cursor_text()
                    .w_full()
                    .h(px(48.))
                    .px_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(0x9d78b5))
                    .bg(rgb(0x1c1328))
                    .flex()
                    .items_center()
                    .text_color(rgb(0xf7e8f1))
                    .child(gpui_base::input::Input::new(&key_input)),
            )
            .child(div().text_sm().text_color(rgb(0xac95b5)).child(i18n::tr(
                lang,
                "Your key stays in this session unless you save it on Windows.",
            )))
            .when(self.verified && credentials::AVAILABLE, |el| {
                el.child(
                    div()
                        .id("save-key")
                        .cursor_pointer()
                        .text_sm()
                        .text_color(rgb(0xc9a7e3))
                        .child(i18n::tr(lang, "Save key to Windows Credential Manager"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.message = Some(match credentials::save(this.key.trim()) {
                                Ok(()) => "Key saved to Windows Credential Manager.".into(),
                                Err(_) => {
                                    "Could not save the key. It remains available for this session."
                                        .into()
                                }
                            });
                            cx.notify();
                        })),
                )
            })
            .when(credentials::AVAILABLE, |el| el.child(div().id("forget-key").cursor_pointer().text_sm().text_color(rgb(0xc9a7e3)).child(i18n::tr(lang, "Forget saved key")).on_click(cx.listener(|this, _, window, cx| { this.message = Some(match credentials::forget() { Ok(()) => { this.key.clear(); if let Some(input) = &this.key_input { input.update(cx, |input, cx| input.set_value("", window, cx)); } this.verified = false; this.generation += 1; "Saved key removed.".into() }, Err(_) => "Could not remove the saved key from Windows Credential Manager.".into() }); cx.notify(); }))))
            .when_some(status, |el, message| {
                el.child(
                    div()
                        .text_sm()
                        .text_color(if self.verified {
                            rgb(0xa6ebc6)
                        } else {
                            rgb(0xf1b4bd)
                        })
                        .child(i18n::tr(lang, &message).to_string()),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .id("connect-back")
                            .cursor_pointer()
                            .px(px(24.))
                            .py(px(10.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(0xa281ba))
                            .child(i18n::tr(lang, "←  Back"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.screen = Screen::Welcome;
                                this.message = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("check-key")
                            .cursor_pointer()
                            .px(px(26.))
                            .py(px(11.))
                            .rounded_full()
                            .bg(linear_gradient(
                                90.,
                                linear_color_stop(rgb(0xdab4f1), 0.),
                                linear_color_stop(rgb(0xa773ee), 1.),
                            ))
                            .text_color(rgb(0x180d27))
                            .child(if self.checking {
                                i18n::tr(lang, "Checking…")
                            } else if self.verified {
                                i18n::tr(lang, "Continue  →")
                            } else {
                                i18n::tr(lang, "Check key")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.verified {
                                    this.screen = Screen::Upload;
                                    this.message = None;
                                    cx.notify();
                                } else {
                                    this.check_key(cx);
                                }
                            })),
                    ),
            );
        let mut list = div()
            .id("file-list")
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .max_h(px(150.))
            .overflow_y_scroll();
        for (index, path) in self.files.iter().enumerate() {
            let filename = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            list = list.child(
                div()
                    .w_full()
                    .h(px(62.))
                    .px(px(14.))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(0x41334e))
                    .bg(rgba(0x161121e8))
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .size(px(32.))
                            .rounded_full()
                            .bg(rgb(0x352943))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(format!("{}", index + 1)),
                    )
                    .child(div().flex_1().text_sm().child(filename))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xb8a5c7))
                            .child(i18n::tr(lang, "Ready")),
                    )
                    .when(self.job.is_none(), |el| {
                        el.child(
                            div()
                                .id(("move-up", index))
                                .cursor_pointer()
                                .text_color(rgb(0xc2a6d1))
                                .child("↑")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if index > 0 {
                                        this.files.swap(index, index - 1);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id(("move-down", index))
                                .cursor_pointer()
                                .text_color(rgb(0xc2a6d1))
                                .child("↓")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if index + 1 < this.files.len() {
                                        this.files.swap(index, index + 1);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id(("remove-file", index))
                                .cursor_pointer()
                                .text_color(rgb(0xc2a6d1))
                                .child("×")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if index < this.files.len() {
                                        this.files.remove(index);
                                        cx.notify();
                                    }
                                })),
                        )
                    }),
            );
        }
        let upload = div()
            .size_full()
            .bg(rgb(0x100b1b))
            .text_color(rgb(0xf5eaf0))
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h_full()
                    .with_animation(
                        "ambient-background",
                        Animation::new(Duration::from_secs(12)).repeat(),
                        |element, phase| {
                            let angle = 80. + 15. * (phase * std::f32::consts::TAU).sin();
                            element.bg(linear_gradient(
                                angle,
                                linear_color_stop(rgba(0x783da04a), 0.),
                                linear_color_stop(rgba(0x100b1b00), 1.),
                            ))
                        },
                    ),
            )
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .px(px(27.))
                    .py(px(25.))
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xb9a4c8))
                            .child("MOT À MOT"),
                    )
                    .child(
                        div()
                            .id("drop-recordings")
                            .w_full()
                            .h(px(168.))
                            .rounded_xl()
                            .border_1()
                            .border_color(rgb(0x9a74b1))
                            .bg(rgba(0x211731c9))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .hover(|style| style.bg(rgb(0x2b1d3d)))
                            .on_click(cx.listener(|this, _, _, cx| this.browse(cx)))
                            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                                this.add_files(paths.paths().iter().cloned(), cx)
                            }))
                            .child(div().text_3xl().text_color(rgb(0xc5a1d6)).child("☁"))
                            .child(div().text_xl().child(i18n::tr(lang, "Drop MP3 files here")))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(0xd1b8d1))
                                    .child(i18n::tr(lang, "or click to browse")),
                            ),
                    )
                    .child(list)
                    .when_some(self.message.clone(), |el, message| {
                        el.child(div().text_sm().text_color(rgb(0xf4aaa8)).child(i18n::tr(lang, &message).to_string()))
                    })
                    .child(div().flex().items_center().gap_4().text_sm()
                        .child(div().id("recording-language").cursor_pointer().text_color(rgb(0xd7b8e5)).child(format!("{}: {}", i18n::tr(lang, "Recording language"), i18n::tr(lang, self.audio_language.label()))).on_click(cx.listener(|this, _, _, cx| { if this.job.is_none() { this.audio_language = match this.audio_language { api::Language::Auto => api::Language::English, api::Language::English => api::Language::French, api::Language::French => api::Language::Auto }; cx.notify(); } })))
                        .child(div().id("cleanup-toggle").cursor_pointer().text_color(rgb(0xd7b8e5)).child(format!("{} {}", if self.cleanup { "☑" } else { "☐" }, i18n::tr(lang, "Optional AI cleanup"))).on_click(cx.listener(|this, _, _, cx| { if this.job.is_none() { this.cleanup = !this.cleanup; cx.notify(); } }))))
                    .when(self.cleanup, |el| el.child(div().text_sm().text_color(rgb(0xbba8c0)).child(i18n::tr(lang, "Cleanup sends transcript text to OpenAI and may incur charges."))))
                    .child(div().text_sm().text_color(rgb(0xbba8c0)).child(i18n::tr(lang, "Audio is sent to OpenAI. Charges may apply; only upload recordings you can share.")))
                    .when(self.job.is_some(), |el| el.child(div().w_full().h(px(8.)).rounded_full().bg(rgb(0x332842)).overflow_hidden().child(div().h_full().rounded_full().bg(linear_gradient(90., linear_color_stop(rgb(0xdab4f1), 0.), linear_color_stop(rgb(0x9b6dea), 1.))).with_animation("working-progress", Animation::new(Duration::from_secs(2)).repeat(), |element, phase| element.w(px(80. + 200. * (phase * std::f32::consts::PI).sin()))))))
                    .when_some(self.chunk_progress, |el, (processed, total)| {
                        el.child(div().text_sm().text_color(rgb(0xd9c7e1)).child(i18n::chunk_progress(lang, processed, total)))
                    })
                    .when(!self.status.is_empty(), |el| el.child(div().text_sm().text_color(rgb(0xd9c7e1)).child(i18n::status(lang, &self.status))))
                    .when(self.confirm_reset, |el| el.child(div().rounded_lg().border_1().border_color(rgb(0x9a78ae)).p(px(10.)).flex().flex_col().gap_2()
                        .child(i18n::tr(lang, "Discard the current transcript and summary? Save anything you want to keep first."))
                        .child(div().flex().gap_4()
                            .child(div().id("confirm-new-transcription").debug_selector(|| "confirm-new-transcription".into()).cursor_pointer().text_color(rgb(0xe1b9f1)).child(i18n::tr(lang, "Discard and continue")).on_click(cx.listener(|this, _, _, cx| this.reset_result(cx))))
                            .child(div().id("cancel-new-transcription").debug_selector(|| "cancel-new-transcription".into()).cursor_pointer().child(i18n::tr(lang, "Keep result")).on_click(cx.listener(|this, _, _, cx| { this.confirm_reset = false; this.start_after_reset = false; cx.notify(); }))))))
                    .child(div().flex_1())
                    .child(div().flex().justify_between().items_center()
                        .when(self.original.is_some() && self.job.is_none() && !self.confirm_reset, |el| el.child(div().id("new-transcription").debug_selector(|| "new-transcription".into()).cursor_pointer().rounded_full().border_1().border_color(rgb(0xa281ba)).px(px(16.)).py(px(9.)).child(i18n::tr(lang, "New transcription")).on_click(cx.listener(|this, _, _, cx| { this.confirm_reset = true; this.start_after_reset = false; cx.notify(); }))))
                        .when(self.retry, |el| el.child(div().id("retry").cursor_pointer().child(i18n::tr(lang, "Retry current chunk")).on_click(cx.listener(|this, _, _, cx| { if let Some(job) = &this.job { let _ = job.retry.send(()); this.retry = false; cx.notify(); } }))))
                        .child(div().id("start-or-cancel").cursor_pointer().px(px(24.)).py(px(11.)).rounded_full().bg(linear_gradient(90., linear_color_stop(rgb(0xdab4f1), 0.), linear_color_stop(rgb(0xa773ee), 1.))).text_color(rgb(0x180d27)).child(if self.job.is_some() { i18n::tr(lang, "Cancel") } else { i18n::tr(lang, "Start transcription") }).on_click(cx.listener(|this, _, _, cx| { if let Some(job) = &this.job { job.cancel.cancel(); this.status = "Canceling… OpenAI may still process a submitted request.".into(); cx.notify(); } else { this.start_job(false, cx); } })))) ,
            );
        let shown = match self.result_view {
            ResultView::Original => self.original.as_deref().unwrap_or(""),
            ResultView::Cleaned => self.cleaned.as_deref().unwrap_or(""),
            ResultView::Summary => self
                .summary
                .as_deref()
                .unwrap_or(i18n::tr(lang, "No summary yet.")),
        }
        .to_owned();
        let copy_text = shown.clone();
        let formatted = markdown_view(&shown);
        let results = div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .px(px(28.))
            .pt(px(40.))
            .pb(px(24.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_xl().child(i18n::tr(lang, "Meeting transcript")))
                    .child(
                        div()
                            .flex()
                            .gap_3()
                            .child(
                                div()
                                    .id("copy-result")
                                    .cursor_pointer()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(0x9774ae))
                                    .px(px(18.))
                                    .py(px(8.))
                                    .child(i18n::tr(lang, "Copy"))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            copy_text.clone(),
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .id("save-result")
                                    .debug_selector(|| "save-result".into())
                                    .cursor_pointer()
                                    .rounded_full()
                                    .bg(rgb(0xc797ee))
                                    .text_color(rgb(0x180d27))
                                    .px(px(18.))
                                    .py(px(8.))
                                    .child(i18n::tr(lang, "Save"))
                                    .on_click(cx.listener(|this, _, _, cx| this.save_result(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .id("transcript-tab")
                            .cursor_pointer()
                            .rounded_full()
                            .px(px(20.))
                            .py(px(8.))
                            .bg(if self.result_view == ResultView::Original {
                                rgb(0x9869d5)
                            } else {
                                rgb(0x251a30)
                            })
                            .child(i18n::tr(lang, "Transcript"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.result_view = ResultView::Original;
                                cx.notify();
                            })),
                    )
                    .when(self.cleaned.is_some(), |el| {
                        el.child(
                            div()
                                .id("cleaned-tab")
                                .cursor_pointer()
                                .rounded_full()
                                .px(px(16.))
                                .py(px(8.))
                                .bg(if self.result_view == ResultView::Cleaned {
                                    rgb(0x9869d5)
                                } else {
                                    rgb(0x251a30)
                                })
                                .child(i18n::tr(lang, "Cleaned"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.result_view = ResultView::Cleaned;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .id("summary-tab")
                            .cursor_pointer()
                            .rounded_full()
                            .px(px(20.))
                            .py(px(8.))
                            .bg(if self.result_view == ResultView::Summary {
                                rgb(0x9869d5)
                            } else {
                                rgb(0x251a30)
                            })
                            .child(i18n::tr(lang, "Summary"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.result_view = ResultView::Summary;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("result-content")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(0x745c8a))
                    .bg(rgb(0x1d1429))
                    .p(px(18.))
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .child(formatted),
            )
            .child(div().text_sm().text_color(rgb(0xa998b4)).child(i18n::tr(
                lang,
                "Generating a summary sends the transcript to OpenAI and may incur charges.",
            )))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0xb7a5c1))
                    .child(i18n::status(lang, &self.status)),
            )
            .when_some(self.chunk_progress, |el, (processed, total)| {
                el.child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xb7a5c1))
                        .child(i18n::chunk_progress(lang, processed, total)),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .id("back-to-files")
                            .cursor_pointer()
                            .child(i18n::tr(lang, "← Files"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.screen = Screen::Upload;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("generate-summary")
                            .cursor_pointer()
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(0x9a78ae))
                            .px(px(18.))
                            .py(px(8.))
                            .child(if self.job.is_some() {
                                i18n::tr(lang, "Cancel summary")
                            } else {
                                i18n::tr(lang, "Generate summary")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(job) = &this.job {
                                    job.cancel.cancel();
                                } else {
                                    this.start_job(true, cx);
                                }
                            })),
                    ),
            );
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(rgb(0x100b1b))
            .text_color(rgb(0xf5eaf0))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h_full()
                    .with_animation(
                        "all-screen-ambient",
                        Animation::new(Duration::from_secs(14)).repeat(),
                        |element, phase| {
                            let angle = 75. + 20. * (phase * std::f32::consts::TAU).sin();
                            element.bg(linear_gradient(
                                angle,
                                linear_color_stop(rgba(0x67389460), 0.),
                                linear_color_stop(rgba(0x100b1b00), 1.),
                            ))
                        },
                    ),
            )
            .child(div().relative().size_full().child(match screen {
                Screen::Welcome => welcome.into_any_element(),
                Screen::Connect => connect.into_any_element(),
                Screen::Upload => upload.into_any_element(),
                Screen::Results => results.into_any_element(),
            }))
            .child(
                div()
                    .absolute()
                    .top(px(8.))
                    .right(px(12.))
                    .id("switch-language")
                    .debug_selector(|| "switch-language".into())
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(0xc3a5d0))
                    .child(if lang == i18n::Language::French {
                        "FR / EN"
                    } else {
                        "EN / FR"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.language_preference =
                            if this.language_preference.language(i18n::system_language())
                                == i18n::Language::French
                            {
                                i18n::Preference::English
                            } else {
                                i18n::Preference::French
                            };
                        if let Some(input) = &this.key_input {
                            let lang = this.language_preference.language(i18n::system_language());
                            let label = i18n::tr(lang, "API key").to_owned();
                            input.update(cx, |input, _| {
                                input.set_accessibility(
                                    gpui_base::input::InputAccessibility::new(Some(
                                        gpui::Role::PasswordInput,
                                    ))
                                    .with_label(Some(label.into()))
                                    .with_value_exposed(false),
                                );
                            });
                        }
                        if i18n::save(this.language_preference).is_err() {
                            this.message = Some("Could not save the language preference.".into());
                        }
                        cx.notify();
                    })),
            )
    }
}

fn install_close_guard(window: &Window, cx: &App, view: gpui::Entity<Preview>) {
    window.on_window_should_close(cx, move |window, cx| {
        if view.read(cx).job.is_none() && view.read(cx).original.is_none() {
            return true;
        }
        if view.read(cx).close_prompt_open {
            return false;
        }
        let lang = view
            .read(cx)
            .language_preference
            .language(i18n::system_language());
        view.update(cx, |state, _| state.close_prompt_open = true);
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            i18n::tr(lang, "Close Mot à Mot?"),
            Some(i18n::tr(
                lang,
                "An active job will stop and unsaved results will be lost.",
            )),
            &[i18n::tr(lang, "Close"), i18n::tr(lang, "Keep working")],
            cx,
        );
        let handle = window.window_handle();
        let view = view.clone();
        cx.spawn(async move |cx| {
            let confirmed = matches!(answer.await, Ok(0));
            let _ = handle.update(cx, |_, window, cx| {
                view.update(cx, |state, cx| {
                    state.close_prompt_open = false;
                    cx.notify();
                });
                if confirmed {
                    window.remove_window();
                }
            });
        })
        .detach();
        false
    });
}

fn report_startup_failure(error: &str) {
    eprintln!("Could not open Mot à Mot: {error}");
    #[cfg(windows)]
    {
        let lang = i18n::load().language(i18n::system_language());
        let message = format!(
            "{}.\n\n{}: {error}",
            i18n::tr(lang, "Mot à Mot could not start"),
            i18n::tr(lang, "Details")
        );
        rfd::MessageDialog::new()
            .set_title(i18n::tr(lang, "Mot à Mot could not start"))
            .set_description(message)
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        gpui_base::init(cx);
        let bounds = Bounds::centered(None, size(px(630.), px(520.)), cx);
        let task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| {
                window.set_window_title("Mot à Mot");
                let view = cx.new(Preview::new);
                install_close_guard(window, cx, view.clone());
                view
            },
        );
        cx.spawn(async move |cx| {
            if let Err(error) = task.await {
                report_startup_failure(&format!("{error:#}"));
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    async fn closing_with_a_result_requires_confirmation(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |window, cx| {
                    let view = cx.new(Preview::new);
                    install_close_guard(window, cx, view.clone());
                    view
                })
            })
            .await
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let view = window.root(&mut visual).unwrap();
        view.update(&mut visual, |view, cx| {
            view.original = Some("unsaved".into());
            view.language_preference = i18n::Preference::English;
            cx.notify();
        });
        assert!(!visual.simulate_close());
        assert!(visual.has_pending_prompt());
        visual.simulate_prompt_answer("Keep working");
        visual.run_until_parked();
        assert!(!view.read_with(&visual, |view, _| view.close_prompt_open));
        assert_eq!(
            view.read_with(&visual, |view, _| view.original.clone()),
            Some("unsaved".into())
        );
    }

    #[gpui::test]
    async fn clicking_drop_zone_opens_multi_file_picker(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let window = cx
            .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(Preview::new)))
            .await
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        window
            .root(&mut visual)
            .unwrap()
            .update(&mut visual, |state, cx| {
                state.screen = Screen::Upload;
                cx.notify();
            });
        visual.simulate_click(gpui::point(px(100.), px(120.)), gpui::Modifiers::default());
        assert!(visual.did_prompt_for_paths());
        visual.simulate_path_prompt_response(|options| {
            assert!(options.files);
            assert!(options.multiple);
            assert!(!options.directories);
            None
        });
        visual.run_until_parked();
    }

    #[gpui::test]
    async fn chosen_recording_appears_in_the_file_list(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let window = cx
            .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(Preview::new)))
            .await
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let preview = window.root(&mut visual).unwrap();
        preview.update(&mut visual, |state, cx| {
            state.screen = Screen::Upload;
            cx.notify();
        });
        let recording =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/stereo-tone.mp3");
        assert!(recording.is_file());
        visual.simulate_click(gpui::point(px(100.), px(120.)), gpui::Modifiers::default());
        visual.simulate_path_prompt_response(|_| Some(vec![recording.clone(), recording.clone()]));
        visual.run_until_parked();
        assert_eq!(
            preview.read_with(&visual, |state, _| state.files.clone()),
            vec![recording]
        );
    }

    #[gpui::test]
    async fn onboarding_allows_typing_and_masks_key(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let window = cx
            .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(Preview::new)))
            .await
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let preview = window.root(&mut visual).unwrap();
        preview.update(&mut visual, |state, cx| {
            state.screen = Screen::Connect;
            cx.notify();
        });
        visual.simulate_click(gpui::point(px(100.), px(220.)), gpui::Modifiers::default());
        visual.simulate_keystrokes("s k");
        assert_eq!(
            preview.read_with(&visual, |state, _| state.key.clone()),
            "sk"
        );
        visual.update(|_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("replacement-key".into()))
        });
        preview.update(&mut visual, |state, cx| {
            state.verified = true;
            cx.notify();
        });
        visual.simulate_keystrokes("ctrl-a ctrl-v");
        assert_eq!(
            preview.read_with(&visual, |state, _| state.key.clone()),
            "replacement-key"
        );
        assert!(!preview.read_with(&visual, |state, _| state.verified));
        visual.simulate_keystrokes("home delete");
        assert_eq!(
            preview.read_with(&visual, |state, _| state.key.clone()),
            "eplacement-key"
        );
    }

    #[gpui::test]
    async fn language_switch_does_not_overlap_result_actions(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let window = cx
            .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(Preview::new)))
            .await
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let preview = window.root(&mut visual).unwrap();
        preview.update(&mut visual, |state, cx| {
            state.screen = Screen::Results;
            state.original = Some("Example transcript".into());
            cx.notify();
        });
        let language = visual
            .debug_bounds("switch-language")
            .expect("language control");
        let save = visual.debug_bounds("save-result").expect("save button");
        assert!(
            language.bottom() <= save.top(),
            "language switch overlaps save button"
        );
    }

    #[gpui::test]
    async fn new_transcription_button_requires_confirmation(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let window = cx
            .update(|cx| {
                cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            size(px(630.), px(520.)),
                        ))),
                        ..Default::default()
                    },
                    |_, cx| cx.new(Preview::new),
                )
            })
            .await
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let preview = window.root(&mut visual).unwrap();
        preview.update(&mut visual, |state, cx| {
            state.screen = Screen::Upload;
            state.original = Some("existing transcript".into());
            state.files.push(PathBuf::from("new-recording.mp3"));
            state.files.push(PathBuf::from("second-recording.mp3"));
            cx.notify();
        });
        let button = visual
            .debug_bounds("new-transcription")
            .expect("new transcription button");
        visual.simulate_click(button.center(), gpui::Modifiers::default());
        assert!(preview.read_with(&visual, |state, _| state.confirm_reset));
        assert!(preview.read_with(&visual, |state, _| state.original.is_some()));
        let cancel = visual
            .debug_bounds("cancel-new-transcription")
            .expect("keep result button");
        visual.simulate_click(cancel.center(), gpui::Modifiers::default());
        assert!(!preview.read_with(&visual, |state, _| state.confirm_reset));
        assert!(preview.read_with(&visual, |state, _| state.original.is_some()));
        let button = visual.debug_bounds("new-transcription").unwrap();
        visual.simulate_click(button.center(), gpui::Modifiers::default());
        let confirm = visual
            .debug_bounds("confirm-new-transcription")
            .expect("discard button");
        visual.simulate_click(confirm.center(), gpui::Modifiers::default());
        assert!(preview.read_with(&visual, |state, _| state.original.is_none()));
        assert_eq!(
            preview.read_with(&visual, |state, _| state.files.clone()),
            vec![
                PathBuf::from("new-recording.mp3"),
                PathBuf::from("second-recording.mp3")
            ]
        );
    }

    #[gpui::test]
    fn new_transcription_confirmation_preserves_files_and_key(cx: &mut gpui::TestAppContext) {
        let state = cx.new(Preview::new);
        state.update(cx, |state, cx| {
            state.key = "test-session-key".into();
            state.files = vec![PathBuf::from("new-recording.mp3")];
            state.original = Some("old transcript".into());
            state.summary = Some("old summary".into());
            state.has_speech = true;
            state.start_job(false, cx);
            assert!(state.confirm_reset);
            assert!(state.original.is_some());
            state.start_after_reset = false;
            state.reset_result(cx);
        });
        state.read_with(cx, |state, _| {
            assert!(state.original.is_none());
            assert!(state.summary.is_none());
            assert!(!state.has_speech);
            assert!(!state.confirm_reset);
            assert_eq!(state.files, vec![PathBuf::from("new-recording.mp3")]);
            assert_eq!(state.key, "test-session-key");
        });
    }

    #[gpui::test]
    fn finished_worker_disconnect_does_not_overwrite_success(cx: &mut gpui::TestAppContext) {
        let (event_tx, events) = std::sync::mpsc::channel();
        let (retry, _) = std::sync::mpsc::channel();
        event_tx
            .send(job::Event::ChunkProgress {
                processed: 3,
                total: 3,
            })
            .unwrap();
        event_tx
            .send(job::Event::OriginalReady("Transcript".into(), true))
            .unwrap();
        event_tx.send(job::Event::Done(None)).unwrap();
        drop(event_tx);
        let state = cx.new(Preview::new);
        state.update(cx, |state, cx| {
            state.job = Some(job::Job {
                cancel: tokio_util::sync::CancellationToken::new(),
                retry,
                events,
            });
            state.poll_job(cx);
        });
        state.read_with(cx, |state, _| {
            assert!(state.screen == Screen::Results);
            assert_eq!(state.status, "Transcription complete.");
            assert_eq!(state.chunk_progress, Some((3, 3)));
            assert!(state.job.is_none());
        });
    }

    #[test]
    #[ignore = "requires the user's test key and network access"]
    fn live_key_verification() {
        let key = std::fs::read_to_string("/tmp/motamot").expect("test key file");
        assert_eq!(
            verify_key(key.trim(), "https://api.openai.com/v1/models"),
            Ok(())
        );
    }

    #[test]
    #[ignore = "uploads a synthetic recording and may incur an API charge"]
    fn live_synthetic_transcription() {
        let key = std::fs::read_to_string("/tmp/motamot").expect("test key file");
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/stereo-tone.mp3");
        let job = job::Job::spawn(
            vec![path],
            key.trim().to_owned(),
            api::Language::Auto,
            false,
        )
        .unwrap();
        let mut received_original = false;
        loop {
            match job
                .events
                .recv_timeout(Duration::from_secs(180))
                .expect("worker response")
            {
                job::Event::OriginalReady(_, _) => received_original = true,
                job::Event::Done(_) => break,
                job::Event::Retry(message) | job::Event::Failed(message) => {
                    panic!("transcription failed: {message}")
                }
                job::Event::Canceled => panic!("transcription canceled"),
                _ => (),
            }
        }
        assert!(received_original);
    }

    #[test]
    #[ignore = "sends a synthetic transcript and may incur an API charge"]
    fn live_synthetic_summary() {
        let key = std::fs::read_to_string("/tmp/motamot").expect("test key file");
        let job = job::Job::spawn_summary(
            "The team agreed to meet on Tuesday to review the prototype.".into(),
            key.trim().to_owned(),
        )
        .unwrap();
        loop {
            match job
                .events
                .recv_timeout(Duration::from_secs(180))
                .expect("worker response")
            {
                job::Event::SummaryReady(summary) => {
                    assert!(!summary.trim().is_empty());
                    break;
                }
                job::Event::Failed(message) => panic!("summary failed: {message}"),
                job::Event::Canceled => panic!("summary canceled"),
                _ => (),
            }
        }
    }

    #[test]
    #[ignore = "uploads a user-specified recording and can incur API charges"]
    fn live_user_recording_and_notes() {
        let key = std::fs::read_to_string("/tmp/motamot").expect("test key file");
        let path = std::env::var_os("MOTAMOT_TEST_RECORDING").expect("recording path");
        let job = job::Job::spawn(
            vec![path.into()],
            key.trim().into(),
            api::Language::Auto,
            false,
        )
        .unwrap();
        let transcript = loop {
            match job
                .events
                .recv_timeout(Duration::from_secs(180))
                .expect("worker response")
            {
                job::Event::OriginalReady(text, has_speech) => {
                    assert!(has_speech, "no speech was returned");
                    break text;
                }
                job::Event::Retry(message) | job::Event::Failed(message) => {
                    panic!("transcription failed: {message}")
                }
                job::Event::Canceled => panic!("transcription canceled"),
                _ => (),
            }
        };
        let notes = job::Job::spawn_summary(transcript, key.trim().into()).unwrap();
        loop {
            match notes
                .events
                .recv_timeout(Duration::from_secs(180))
                .expect("worker response")
            {
                job::Event::SummaryReady(text) => {
                    assert!(!text.trim().is_empty(), "summary is empty");
                    break;
                }
                job::Event::Failed(message) => panic!("summary failed: {message}"),
                job::Event::Canceled => panic!("summary canceled"),
                _ => (),
            }
        }
    }

    #[test]
    fn accepts_mp3_extensions_case_insensitively() {
        assert!(is_mp3(std::path::Path::new("meeting.MP3")));
        assert!(!is_mp3(std::path::Path::new("meeting.wav")));
        assert!(!is_mp3(std::path::Path::new("mp3")));
    }
}
