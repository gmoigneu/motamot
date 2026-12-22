// SPDX-License-Identifier: AGPL-3.0-only
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    time::{Duration, SystemTime},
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
    ChunkProgress { processed: usize, total: usize },
    Retry(String),
    OriginalReady(String, bool),
    SummaryReady(String),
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
    pub fn spawn_summary(transcript: String, key: String) -> std::io::Result<Self> {
        let (event_tx, events) = mpsc::channel();
        let (retry, _retry_rx) = mpsc::channel();
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        std::thread::Builder::new()
            .name("summary".into())
            .spawn(move || {
                let outcome = OpenAi::new(key, Language::Auto).and_then(|api| {
                    summarize_transcript(&transcript, &event_tx, &token, |text, final_summary| {
                        api.summarize(text, final_summary, &token)
                    })
                    .map_err(str::to_owned)
                });
                let event = if token.is_cancelled() {
                    Event::Canceled
                } else {
                    match outcome {
                        Ok(summary) => Event::SummaryReady(summary),
                        Err(message) => {
                            Event::Failed(format!("Summary could not be generated: {message}"))
                        }
                    }
                };
                let _ = event_tx.send(event);
            })?;
        Ok(Self {
            cancel,
            retry,
            events,
        })
    }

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
                    let has_speech = parts
                        .iter()
                        .flat_map(|part| &part.chunks)
                        .any(|text| !text.trim().is_empty());
                    event_tx
                        .send(Event::OriginalReady(render(&parts), has_speech))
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

const SUMMARY_CHUNK_BYTES: usize = 24_000;

fn text_sections(text: &str, limit: usize) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + limit).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if end < text.len()
            && let Some(space) = text[start..end].rfind(char::is_whitespace)
            && space > limit / 2
        {
            end = start + space;
        }
        chunks.push(&text[start..end]);
        start = end;
    }
    chunks
}

fn summarize_transcript(
    transcript: &str,
    tx: &Sender<Event>,
    cancel: &CancellationToken,
    mut summarize: impl FnMut(&str, bool) -> Result<String, &'static str>,
) -> Result<String, &'static str> {
    if transcript.trim().is_empty() {
        return Err("The transcript is empty.");
    }
    let mut current = transcript.to_owned();
    for _ in 0..5 {
        if cancel.is_cancelled() {
            return Err("Summary canceled.");
        }
        let chunks = text_sections(&current, SUMMARY_CHUNK_BYTES);
        if chunks.len() == 1 {
            let _ = tx.send(Event::Progress("Writing meeting summary…".into()));
            return summarize(chunks[0], true);
        }
        let total = chunks.len();
        let mut notes = Vec::with_capacity(total);
        for (index, chunk) in chunks.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err("Summary canceled.");
            }
            let _ = tx.send(Event::Progress(format!(
                "Summarizing transcript — Section {}/{}…",
                index + 1,
                total
            )));
            notes.push(summarize(chunk, false)?);
        }
        let reduced = notes.join("\n\n");
        if reduced.len() >= current.len() {
            return Err("The transcript is too long to summarize safely in one pass.");
        }
        current = reduced;
    }
    Err("The transcript is too long to summarize safely.")
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

fn source_version(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let metadata = path.metadata().ok()?;
    metadata
        .is_file()
        .then(|| (metadata.len(), metadata.modified().ok()))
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
    let mut plans = Vec::with_capacity(files.len());
    let mut total = 0;
    for (i, path) in files.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err("Canceled".into());
        }
        let name = filename(path);
        let label = format!("File {}/{}: {name}", i + 1, files.len());
        let version = source_version(path).ok_or_else(|| format!("{label} — Cannot open MP3."))?;
        let _ = tx.send(Event::Progress(format!("{label} — Preparing audio…")));
        let file = Mp3Chunks::open(path).map_err(|e| format!("{label} — {e}"))?;
        let count = file.count(cancel).map_err(|e| format!("{label} — {e}"))?;
        if count == 0 {
            return Err(format!("{label} — No decodable audio samples."));
        }
        total += count;
        plans.push((path, version, count, name, label));
    }

    let mut processed = 0;
    let _ = tx.send(Event::ChunkProgress { processed, total });
    let mut parts = Vec::with_capacity(plans.len());
    for (path, version, count, filename, file_label) in plans {
        if cancel.is_cancelled() {
            return Err("Canceled".into());
        }
        if source_version(path) != Some(version) {
            return Err(format!("{file_label} — The MP3 changed after preparation."));
        }
        let mut file = Mp3Chunks::open(path).map_err(|e| format!("{file_label} — {e}"))?;
        let mut chunks = Vec::with_capacity(count);
        for index in 1..=count {
            let mp3 = file
                .next_chunk(cancel)
                .map_err(|e| format!("{file_label} — {e}"))?
                .ok_or_else(|| format!("{file_label} — The MP3 changed after preparation."))?;
            let label = format!("{file_label} — Chunk {index}");
            chunks.push(upload_chunk(mp3, &label, api, retry, tx, cancel)?);
            if cancel.is_cancelled() {
                return Err("Canceled".into());
            }
            processed += 1;
            let _ = tx.send(Event::ChunkProgress { processed, total });
        }
        if file
            .next_chunk(cancel)
            .map_err(|e| format!("{file_label} — {e}"))?
            .is_some()
        {
            return Err(format!("{file_label} — The MP3 changed after preparation."));
        }
        parts.push(Part { filename, chunks });
    }
    Ok(parts)
}

// Leave room for text expansion and reasoning in the cleanup request's output budget.
const CLEANUP_SECTION_BYTES: usize = 3_000;

fn cleanup_parts(
    parts: &[Part],
    tx: &Sender<Event>,
    cancel: &CancellationToken,
    mut clean: impl FnMut(&str) -> Result<String, &'static str>,
) -> Result<Option<Vec<Part>>, &'static str> {
    let sections_by_part: Vec<_> = parts
        .iter()
        .map(|part| {
            part.chunks
                .iter()
                .map(|text| text_sections(text, CLEANUP_SECTION_BYTES))
                .collect::<Vec<_>>()
        })
        .collect();
    let total = sections_by_part
        .iter()
        .flatten()
        .flatten()
        .filter(|text| !text.trim().is_empty())
        .count();
    if total == 0 {
        return Ok(None);
    }
    let mut cleaned = Vec::with_capacity(parts.len());
    let mut count = 0;
    for (part, sections_by_chunk) in parts.iter().zip(sections_by_part) {
        let mut chunks = Vec::with_capacity(part.chunks.len());
        for sections in sections_by_chunk {
            let mut edited_chunk = String::new();
            for section in sections {
                if cancel.is_cancelled() {
                    return Err("Cleanup canceled.");
                }
                let content = section.trim();
                if content.is_empty() {
                    edited_chunk.push_str(section);
                    continue;
                }
                count += 1;
                let _ = tx.send(Event::Progress(format!(
                    "Cleaning transcript text — Section {count}/{total}…"
                )));
                let edited = clean(content)?;
                // Keep the original separators so a request boundary doesn't add a paragraph break.
                let leading = section.len() - section.trim_start().len();
                let trailing = leading + content.len();
                edited_chunk.push_str(&section[..leading]);
                edited_chunk.push_str(edited.trim());
                edited_chunk.push_str(&section[trailing..]);
            }
            chunks.push(edited_chunk);
        }
        cleaned.push(Part {
            filename: part.filename.clone(),
            chunks,
        });
    }
    Ok(Some(cleaned))
}

fn upload_chunk(
    mp3: Bytes,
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
        let message = match api.transcribe(mp3.clone(), cancel) {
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
                    // is still polled by this worker, and the same MP3 bytes are retained.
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

    #[test]
    fn summary_chunks_preserve_unicode_and_all_input() {
        let text = format!("{}\u{2003}{}", "é".repeat(9_000), "会".repeat(4_000));
        let chunks = text_sections(&text, SUMMARY_CHUNK_BYTES);
        assert!(chunks.len() > 1);
        assert!(
            chunks
                .iter()
                .all(|chunk| chunk.len() <= SUMMARY_CHUNK_BYTES)
        );
        assert_eq!(chunks.concat(), text);
    }

    #[test]
    fn summarizes_long_transcript_in_order_and_propagates_failures() {
        let transcript = format!("{} {}", "a".repeat(20_000), "b".repeat(20_000));
        let (tx, _) = mpsc::channel();
        let mut calls = Vec::new();
        let result = summarize_transcript(
            &transcript,
            &tx,
            &CancellationToken::new(),
            |text, final_summary| {
                calls.push((text.to_owned(), final_summary));
                if final_summary {
                    Ok("# Meeting summary\n\nFinished.".into())
                } else if text.contains('a') {
                    Ok("First section".into())
                } else {
                    Ok("Second section".into())
                }
            },
        )
        .unwrap();
        assert_eq!(result, "# Meeting summary\n\nFinished.");
        assert_eq!(calls.len(), 3);
        assert!(!calls[0].1 && !calls[1].1 && calls[2].1);
        assert_eq!(calls[2].0, "First section\n\nSecond section");
        assert!(
            summarize_transcript(&transcript, &tx, &CancellationToken::new(), |_, _| Err(
                "offline"
            ))
            .is_err()
        );
        let canceled = CancellationToken::new();
        canceled.cancel();
        assert!(
            summarize_transcript(&transcript, &tx, &canceled, |_, _| panic!(
                "must not request"
            ))
            .is_err()
        );
    }

    struct Flaky {
        calls: RefCell<Vec<Bytes>>,
    }

    impl Transcriber for Flaky {
        fn transcribe(&self, mp3: Bytes, _: &CancellationToken) -> Result<String, Failure> {
            let mut calls = self.calls.borrow_mut();
            calls.push(mp3);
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
        let fixture = crate::audio::test_fixture();
        let files = [fixture.clone(), fixture];
        let api = Flaky {
            calls: RefCell::new(Vec::new()),
        };
        let (tx, rx) = mpsc::channel();
        let (retry, retry_rx) = mpsc::channel();
        let cancel = CancellationToken::new();
        let markdown = std::thread::scope(|scope| {
            let worker = scope.spawn(move || {
                let mut progress = Vec::new();
                let mut retried = false;
                while let Ok(event) = rx.recv_timeout(Duration::from_secs(5)) {
                    match event {
                        Event::ChunkProgress { processed, total } => {
                            progress.push((processed, total));
                            if processed == total {
                                return (progress, retried);
                            }
                        }
                        Event::Retry(message) => {
                            assert!(message.contains("File 2/2"));
                            assert!(message.contains("Chunk 1"));
                            assert_eq!(progress, [(0, 2), (1, 2)]);
                            retried = true;
                            retry.send(()).unwrap();
                        }
                        _ => {}
                    }
                }
                panic!("No final progress event");
            });
            let result = render(&run(&files, &api, &retry_rx, &tx, &cancel).unwrap());
            let (progress, retried) = worker.join().unwrap();
            assert_eq!(progress, [(0, 2), (1, 2), (2, 2)]);
            assert!(retried);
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
    fn cleanup_splits_long_transcripts_and_preserves_text_order() {
        let transcript = format!(
            "  {}{}  ",
            "Bonjour à tous. ".repeat(400),
            "会".repeat(1_500)
        );
        let parts = [Part {
            filename: "meeting.mp3".into(),
            chunks: vec![transcript.clone(), " ".into(), "fin".into()],
        }];
        let (tx, rx) = mpsc::channel();
        let mut calls = Vec::new();
        let cleaned = cleanup_parts(&parts, &tx, &CancellationToken::new(), |section| {
            assert!(
                section.len() <= 3_000,
                "cleanup sent {} bytes",
                section.len()
            );
            calls.push(section.len());
            Ok(section.trim().to_uppercase())
        })
        .unwrap()
        .unwrap();

        assert!(calls.len() > 2);
        assert_eq!(
            cleaned[0].chunks,
            [transcript.to_uppercase(), " ".into(), "FIN".into()]
        );
        assert_eq!(parts[0].chunks[0], transcript);
        let progress: Vec<_> = rx
            .try_iter()
            .filter_map(|event| match event {
                Event::Progress(message) => Some(message),
                _ => None,
            })
            .collect();
        assert_eq!(progress.len(), calls.len());
        for (index, message) in progress.iter().enumerate() {
            assert_eq!(
                message,
                &format!(
                    "Cleaning transcript text — Section {}/{}…",
                    index + 1,
                    calls.len()
                )
            );
        }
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
            Bytes::from_static(b"MP3"),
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
        let fixture = crate::audio::test_fixture();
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
