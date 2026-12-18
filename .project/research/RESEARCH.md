# Preliminary research — Mot à Mot

API details are desk findings. No account access, live quality, latency, or Windows runtime claims have been verified. See the [implementation plan](../plan/PLAN.md) for offline evidence.

## Domain and API

- **High confidence, SC3–5:** The [OpenAI speech-to-text guide](https://developers.openai.com/api/docs/guides/speech-to-text) recommends `gpt-transcribe` for recorded audio via multipart `POST /v1/audio/transcriptions`. Its documented JSON provides text and detected languages, not speaker turns. MP3 is accepted and the documented upload cap is **25 MB per file**. Cap generated uploads at 24,000,000 bytes rather than limiting the source file; still handle a server-side size rejection.
- **High confidence, SC5:** The [deprecation notice](https://developers.openai.com/api/docs/deprecations) schedules `gpt-4o-transcribe-diarize` shutdown for **February 26, 2027**. The guide describes `diarized_json` (`speaker`, `start`, `end`) and `chunking_strategy: auto` for audio longer than 30 seconds; that is compatibility guidance, not a sustainable new integration. The listed replacement transcription paths are not documented as drop-in diarization replacements. The old model must not be a release dependency.
- **High confidence for published rate, SC2:** The [pricing page](https://developers.openai.com/api/docs/pricing) lists `gpt-transcribe` at an estimated **$0.0045/minute** (about **$0.27/hour** at that rate). Treat as indicative only; verify pricing, project permissions, and rate limits before release. An account/key may be valid but lack model access or quota.

## Stack

- **Medium confidence, SC1–4 and SC6:** Candidate stack: `eframe`/`egui` for a small desktop UI, `rfd` for native open/save dialogs, `reqwest` multipart with Rust TLS for the fixed OpenAI endpoint, and `serde` for response parsing. See [eframe](https://docs.rs/eframe/latest/eframe/), [rfd](https://docs.rs/rfd/latest/rfd/), and [reqwest multipart](https://docs.rs/reqwest/latest/reqwest/multipart/). Keeping the worker, export, and API adapter separate gives tests a headless path. A Windows MSVC build proves compilation; interactive verification on Windows 11 is still needed. Tauri is an alternative if richer web UI is required, not the default for this small window.

## Pitfalls and mitigations

| Risk | Mitigation / proof needed |
| --- | --- |
| Cross-file speaker drift and overlapping voices | Use labels only where backed by audio analysis. Two files' `Speaker 1` can be different people. Test recurring turns, similar voices, noise, and crosstalk against a small reference set. Plain text does not contain enough evidence to reconstruct speakers. |
| Local diarization integration | Local diarization can estimate who spoke when without changing the remote STT requirement. It still needs a way to align turns with text: test transcribing locally cut speaker turns versus obtaining dependable time-aligned text. Short turns and overlap can lose words, while many requests can hurt latency and hit rate limits. Check model redistribution licenses, runtime size, Windows CPU performance, and quality before committing. |
| Long recordings | Source size is not the upload size. Generate bounded WAV chunks, prefer quiet cuts, and keep decoded frames ordered with no overlap. Server-side VAD does not remove the upload cap. PCM simplifies packaging and keeps channels intact, but at 48 kHz stereo it uploads about 1.38 GB for two hours; slow or metered connections may benefit from a future compressed-chunk path. |
| Billing, timeouts, retries | Mock 401/403, quota and transient 429s, 5xx, timeout, and malformed JSON. Distinguish quota exhaustion from throttling. Avoid silent resubmission when the server may already have processed a request. Cancellation stops locally and prevents later uploads, but does not guarantee remote cancellation or no charge. |
| Sensitive recordings | Get consent/authority before uploading. Keep the key in memory unless explicitly saved to Windows Credential Manager, use HTTPS, avoid transcript/audio logging, and read the endpoint-specific [OpenAI data controls](https://developers.openai.com/api/docs/guides/your-data) and applicable organization policies. Do not market the app as offline or make blanket retention claims. |
| Windows distribution | Verify Unicode paths, native dialogs, clean-machine startup, save permissions, and overwrite confirmation. An unsigned portable executable can trigger SmartScreen; signing and distribution are a separate decision if needed. |

## Language and optional cleanup

- The [transcriptions API reference](https://developers.openai.com/api/reference/resources/audio/subresources/transcriptions/methods/create) specifies `languages` (ISO 639-1 array) for `gpt-transcribe`, not the legacy singular `language`. Use multipart `languages[]` with `en` or `fr`; omit it for Auto-detect.
- The [Responses API](https://developers.openai.com/api/docs/api-reference/responses/create) supports a text-only cleanup pass with `gpt-5.4-mini` and `store: false`. Treat the transcript as data and do not provide tools. This setting is not a blanket retention guarantee. Stop cleanup on refusal, incomplete response, failed call, or cancellation, and keep the original available. Even successful edits can change meaning; do not silently substitute the cleaned version.

## Decisions informing the build

- Use `eframe`/`egui`, `rfd`, and a separate worker for the UI, `reqwest` for the single OpenAI upload route, and `serde` for JSON. No backend server. Windows opt-in key persistence uses a generic Credential Manager entry scoped to the current Windows user and local machine; other platforms have no persistent fallback.
- Use Symphonia for MP3 streaming and write in-memory PCM WAV chunks. This avoids an installed codec/transcoder and preserves the sample rate and channels. WAV has greater upload bandwidth than MP3; re-evaluate after a real multi-hour test. Disable decoder gapless trimming so estimated frame counts don't discard trailing decoded audio; some MP3 encoder padding may remain.
- Keep only one upload in flight. Join successful chunks in order at export, treating files as ordered parts of one meeting. A failed chunk stays available for in-session retry. Do not retry ambiguous server or transport errors silently.
- No speaker diarization in v1 by user ruling; no reliance on a deprecated endpoint or model. No original audio is written by the app.

## Similar products / workflows

A separate competitor review was skipped: the v1 interaction is a file queue plus Save As; API lifecycle, real audio quality, and Windows delivery are the material unknowns. The OpenAI guide is the baseline for the file-transcription workflow.
