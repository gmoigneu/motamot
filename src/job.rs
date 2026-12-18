// SPDX-License-Identifier: AGPL-3.0-only
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    time::Duration,
};

use bytes::Bytes;
use tokio_util::sync::CancellationToken;

use crate::{
    api::{Failure, Language, OpenAi, Transcriber},
    audio::Mp3Chunks,
    export::{Part, render},
};

pub enum Event {
    Progress(String),
    Retry(String),
    OriginalReady(String),
    Done(Option<String>),
    CleanupFailed(&'static str),
    Failed(String),
    Canceled,
}

pub struct Job {
    pub cancel: CancellationToken,
    pub retry: Sender<()>,
    pub events: Receiver<Event>,
}

pub fn filename(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl Job {
    pub fn spawn(
        files: Vec<PathBuf>,
        key: String,
        language: Language,
        cleanup: bool,
    ) -> std::io::Result<Self> {
        let (event_tx, events) = mpsc::channel();
        let (retry, retry_rx) = mpsc::channel();
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        std::thread::Builder::new()
            .name("transcription".into())
            .spawn(move || {
                let outcome = OpenAi::new(key, language).and_then(|api| {
                    let parts = run(&files, &api, &retry_rx, &event_tx, &token)?;
                    event_tx
                        .send(Event::OriginalReady(render(&parts)))
                        .map_err(|_| "Canceled")?;
                    if !cleanup {
                        return Ok(Event::Done(None));
                    }
                    Ok(
                        match cleanup_parts(&parts, &event_tx, &token, |text| {
                            api.clean(text, &token)
                        }) {
                            Ok(cleaned) => Event::Done(cleaned.map(|parts| render(&parts))),
                            Err(message) => Event::CleanupFailed(message),
                        },
                    )
                });
                let event = if token.is_cancelled() {
                    Event::Canceled
                } else {
                    outcome.unwrap_or_else(Event::Failed)
                };
                let _ = event_tx.send(event);
            })?;
        Ok(Self {
            cancel,
            retry,
            events,
        })
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

fn run(
    files: &[PathBuf],
    api: &impl Transcriber,
    retry: &Receiver<()>,
    tx: &Sender<Event>,
    cancel: &CancellationToken,
) -> Result<Vec<Part>, String> {
    if files.is_empty() {
        return Err("Select at least one MP3 file.".into());
    }
    for (i, path) in files.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err("Canceled".into());
        }
        if !path.is_file() || std::fs::File::open(path).is_err() {
            return Err(format!(
                "File {}/{}: {} — Cannot open MP3.",
                i + 1,
                files.len(),
                filename(path)
            ));
        }
    }
    let mut parts = Vec::new();
    for (i, path) in files.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err("Canceled".into());
        }
        let name = filename(path);
        let file_label = format!("File {}/{}: {name}", i + 1, files.len());
        let _ = tx.send(Event::Progress(format!("{file_label} — Preparing audio…")));
        let mut file = Mp3Chunks::open(path).map_err(|e| format!("{file_label} — {e}"))?;
        let mut chunks = Vec::new();
        while let Some(wav) = file
            .next_chunk(cancel)
            .map_err(|e| format!("{file_label} — {e}"))?
        {
            let label = format!("{file_label} — Chunk {}", chunks.len() + 1);
            chunks.push(upload_chunk(wav, &label, api, retry, tx, cancel)?);
            let _ = tx.send(Event::Progress(format!(
                "{label} complete. Checking for more audio…"
            )));
        }
        if cancel.is_cancelled() {
            return Err("Canceled".into());
        }
        if chunks.is_empty() {
            return Err(format!("{file_label} — No decodable audio samples."));
        }
        parts.push(Part {
            filename: name,
            chunks,
        });
    }
    Ok(parts)
}

fn cleanup_parts(
    parts: &[Part],
    tx: &Sender<Event>,
    cancel: &CancellationToken,
    mut clean: impl FnMut(&str) -> Result<String, &'static str>,
) -> Result<Option<Vec<Part>>, &'static str> {
    let total = parts
        .iter()
        .flat_map(|part| &part.chunks)
        .filter(|text| !text.trim().is_empty())
        .count();
    if total == 0 {
        return Ok(None);
    }
    let mut cleaned = Vec::with_capacity(parts.len());
    let mut count = 0;
    for part in parts {
        let mut chunks = Vec::with_capacity(part.chunks.len());
        for text in &part.chunks {
            if cancel.is_cancelled() {
                return Err("Cleanup canceled.");
            }
            if text.trim().is_empty() {
                chunks.push(text.clone());
                continue;
            }
            count += 1;
            let _ = tx.send(Event::Progress(format!(
                "Cleaning transcript text — Section {count}/{total}…"
            )));
            chunks.push(clean(text)?);
        }
        cleaned.push(Part {
            filename: part.filename.clone(),
            chunks,
        });
    }
    Ok(Some(cleaned))
}

fn upload_chunk(
    wav: Bytes,
    label: &str,
    api: &impl Transcriber,
    retry: &Receiver<()>,
    tx: &Sender<Event>,
    cancel: &CancellationToken,
) -> Result<String, String> {
    let mut auto_attempts = 0_u32;
    loop {
        if cancel.is_cancelled() {
            return Err("Canceled".into());
        }
        let _ = tx.send(Event::Progress(format!("{label} — Transcribing…")));
        let message = match api.transcribe(wav.clone(), cancel) {
            Ok(text) => return Ok(text),
            Err(Failure::Canceled) => return Err("Canceled".into()),
            Err(Failure::Fatal(message)) => return Err(format!("{label} — {message}")),
            Err(Failure::RetryManually(message)) => message.to_owned(),
            Err(Failure::RateLimited(after)) => {
                let delay = after
                    .unwrap_or(Duration::from_secs(2 << auto_attempts))
                    .max(Duration::from_secs(1));
                if auto_attempts < 2 && delay <= Duration::from_secs(30) {
                    auto_attempts += 1;
                    let _ = tx.send(Event::Progress(format!(
                        "{label} — Rate limited. Retrying in {} s ({auto_attempts}/2)…",
                        delay.as_secs()
                    )));
                    // The UI only sends Retry after a Retry event; during backoff cancellation
                    // is still polled by this worker, and the same WAV bytes are retained.
                    let deadline = std::time::Instant::now() + delay;
                    while let Some(remaining) =
                        deadline.checked_duration_since(std::time::Instant::now())
                    {
                        if cancel.is_cancelled() {
                            return Err("Canceled".into());
                        }
                        std::thread::sleep(remaining.min(Duration::from_millis(100)));
                    }
                    continue;
                }
                match after {
                    Some(delay) => format!(
                        "OpenAI rate limit reached. Wait at least {} seconds before retrying.",
                        delay.as_secs()
                    ),
                    None => "OpenAI rate limit reached. Wait briefly before retrying.".into(),
                }
            }
        };
        tx.send(Event::Retry(format!("{label} — {message}")))
            .map_err(|_| "Canceled")?;
        loop {
            if cancel.is_cancelled() {
                return Err("Canceled".into());
            }
            match retry.recv_timeout(Duration::from_millis(100)) {
                Ok(()) => break,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err("Canceled".into()),
            }
        }
        auto_attempts = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Flaky {
        calls: RefCell<Vec<Bytes>>,
    }

    impl Transcriber for Flaky {
        fn transcribe(&self, wav: Bytes, _: &CancellationToken) -> Result<String, Failure> {
            let mut calls = self.calls.borrow_mut();
            calls.push(wav);
            match calls.len() {
                1 => Ok("first file".into()),
                2 => Err(Failure::RetryManually("server error")),
                3 => Ok("second file retried".into()),
                _ => panic!("Unexpected upload"),
            }
        }
    }

    #[test]
    fn resumes_failed_upload_without_retranscribing_completed_parts() {
        let fixture = PathBuf::from("tests/fixtures/stereo-tone.mp3");
        let files = [fixture.clone(), fixture];
        let api = Flaky {
            calls: RefCell::new(Vec::new()),
        };
        let (tx, rx) = mpsc::channel();
        let (retry, retry_rx) = mpsc::channel();
        let cancel = CancellationToken::new();
        let markdown = std::thread::scope(|scope| {
            let worker = scope.spawn(move || {
                while let Ok(event) = rx.recv_timeout(Duration::from_secs(5)) {
                    if let Event::Retry(message) = event {
                        assert!(message.contains("File 2/2"));
                        assert!(message.contains("Chunk 1"));
                        retry.send(()).unwrap();
                        return;
                    }
                }
                panic!("No retry event");
            });
            let result = render(&run(&files, &api, &retry_rx, &tx, &cancel).unwrap());
            worker.join().unwrap();
            result
        });
        assert!(
            markdown.find("first file").unwrap() < markdown.find("second file retried").unwrap()
        );
        assert_eq!(markdown.matches("second file retried").count(), 1);
        let calls = api.calls.borrow();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[1].as_ptr(), calls[2].as_ptr());
    }

    #[test]
    fn cleanup_keeps_originals_and_skips_empty_chunks() {
        let parts = [Part {
            filename: "meeting.mp3".into(),
            chunks: vec!["bonjour".into(), " ".into(), "au revoir".into()],
        }];
        let cancel = CancellationToken::new();
        let (tx, _) = mpsc::channel();
        let mut calls = Vec::new();
        let cleaned = cleanup_parts(&parts, &tx, &cancel, |text| {
            calls.push(text.to_string());
            Ok(text.to_uppercase())
        })
        .unwrap()
        .unwrap();
        assert_eq!(calls, ["bonjour", "au revoir"]);
        assert_eq!(cleaned[0].chunks, ["BONJOUR", " ", "AU REVOIR"]);
        assert_eq!(parts[0].chunks, ["bonjour", " ", "au revoir"]);
        let mut count = 0;
        let failed = cleanup_parts(&parts, &tx, &cancel, |_| {
            count += 1;
            if count == 2 {
                Err("rate limit")
            } else {
                Ok("edited".into())
            }
        });
        assert!(matches!(failed, Err("rate limit")));
        assert_eq!(parts[0].chunks, ["bonjour", " ", "au revoir"]);
    }

    #[test]
    fn retries_throttling_twice_then_pauses() {
        struct Throttled(std::cell::Cell<usize>);
        impl Transcriber for Throttled {
            fn transcribe(&self, _: Bytes, _: &CancellationToken) -> Result<String, Failure> {
                self.0.set(self.0.get() + 1);
                Err(Failure::RateLimited(Some(Duration::from_secs(1))))
            }
        }
        let api = Throttled(std::cell::Cell::new(0));
        let (tx, rx) = mpsc::channel();
        let (retry, retry_rx) = mpsc::channel();
        drop(retry); // If the worker asks for a manual retry, exit instead of hanging.
        let result = upload_chunk(
            Bytes::from_static(b"WAV"),
            "Chunk 1",
            &api,
            &retry_rx,
            &tx,
            &CancellationToken::new(),
        );
        assert!(result.is_err());
        assert_eq!(api.0.get(), 3);
        assert_eq!(
            rx.try_iter()
                .filter(|e| matches!(e, Event::Retry(_)))
                .count(),
            1
        );
    }

    #[test]
    fn cancel_while_paused_does_not_send_another_chunk_or_finish() {
        let fixture = PathBuf::from("tests/fixtures/stereo-tone.mp3");
        let files = [fixture.clone(), fixture.clone(), fixture];
        let api = Flaky {
            calls: RefCell::new(Vec::new()),
        };
        let (tx, rx) = mpsc::channel();
        let (_retry, retry_rx) = mpsc::channel();
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        let result = std::thread::scope(|scope| {
            scope.spawn(move || {
                while let Ok(event) = rx.recv_timeout(Duration::from_secs(5)) {
                    if matches!(event, Event::Retry(_)) {
                        token.cancel();
                        return;
                    }
                }
                panic!("No retry event");
            });
            run(&files, &api, &retry_rx, &tx, &cancel)
        });
        assert!(matches!(result, Err(message) if message == "Canceled"));
        assert_eq!(api.calls.borrow().len(), 2);
    }
}
