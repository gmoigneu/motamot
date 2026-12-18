# Implementation plan — Mot à Mot v1

| Wave | Deliverable | Verification |
| --- | --- | --- |
| 1 — Audio and API | Incremental MP3 decoder to bounded PCM WAV chunks (`src/audio.rs`); OpenAI multipart `gpt-transcribe` adapter (`src/api.rs`). | Decode a synthetic stereo MP3 and compare concatenated test chunks sample-for-sample with an unchunked decode. Verify maximum stereo WAV payload, quiet/fallback cuts, multipart request and status mapping via a loopback mock. SC3–4. |
| 2 — End-to-end | Responsive Windows desktop queue (`src/main.rs`), single background job with per-chunk retry and cancellation (`src/job.rs`), ordered, safe Markdown export (`src/export.rs`). | Mock a failed upload mid-job and prove completed audio is not resubmitted. Test Unicode/no speech, output ordering, and overwrite protection. Windows walkthrough below. SC1–5. |
| 3 — Distribution | MSVC build/CI, canonical AGPL v3.0 license, reproducible locked dependencies, distribution documentation. | `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`, and `cargo build --release --locked` on Windows. Version tags run the tests and build on native Windows x64 and ARM64 runners, then publish both portable ZIPs, vendored source and notices, and SHA-256 checksums. The interactive walkthrough below is a separate manual check. SC6. |
| Feature increment — Language and cleanup | Add language selection, a text-only Responses API pass, and separate original/cleaned exports. | Verify multipart hints and the omitted Auto hint on loopback; inspect the cleanup payload and test refusal/incomplete responses and original preservation. Review live examples for changed facts in English and French. SC7–8. |

## Manual release walkthrough

1. On clean Windows 11 x64 and ARM64 machines, launch the matching release `.exe`. Add two consecutive parts including a representative multi-hour MP3 and a non-ASCII path. Reorder them and confirm the audio-upload disclosure.
2. With a billable OpenAI project key and recordings approved for upload, start a short job and then a long job. Record total runtime, how often the request throttles, and transcript quality at quiet and hard chunk boundaries. Inspect the final Markdown for correct order and missing/repeated speech at cuts.
3. Simulate an interrupted request and confirm that retry resends only the pending chunk, without duplicating text. Try cancellation during an upload and confirm that the next chunk does not start. Save to a new file, then exercise overwrite confirmation and an unwritable destination.
4. Verify Auto-detect, English, and French on representative audio. Repeat with cleanup enabled; compare both exports for names, numbers, negations, and phrases where edits could change meaning. Cancel or fail cleanup and confirm the original is still available.
5. On Windows, save a dummy key, close and reopen the app, replace the key, then forget it and verify an empty field after restart. Do not start a transcription with the dummy key. To exercise the Windows store directly, run `cargo test --locked save_replace_and_forget_key -- --ignored` as an interactive user.
6. Capture redacted evidence without API keys or private meeting contents. Publish the exact matching source, build instructions, and applicable third-party notices alongside the binary; review SmartScreen/signing separately.

## Evidence status

- Linux: formatting, Clippy with warnings denied, locked debug build, and all 14 default tests passed. API contract tests used loopback HTTP only.
- Optional long-audio test passed: a generated two-hour MP3 decoded to 61 upload-sized chunks, totaling 7,200.144 seconds including encoder padding. The stereo fixture also confirmed sample-for-sample reconstruction of decoded PCM.
- Windows x64 CI built the app and passed all 14 default tests. The Linux cross-build also opened under Wine. A live paid request and interactive Windows 11 smoke tests are outstanding.
