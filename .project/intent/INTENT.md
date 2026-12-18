# Intent — Mot à Mot v1

A small Windows 11 Rust utility turns one meeting's MP3 recordings, including recordings several hours long, into a single editable Markdown transcript using remote OpenAI speech-to-text. A transcript records what was said, not a summary. V1 does not need speaker labels. Project source is licensed under GNU AGPL v3.0 only (`AGPL-3.0-only`).

| ID | Surface | Observable success |
| --- | --- | --- |
| SC1 | Queue | Select one or more MP3s for a single meeting, remove and reorder files, and see the sequence. Treat multiple files as consecutive parts in the given order; do not interleave or deduplicate simultaneous recordings. |
| SC2 | Key and upload | Enter a masked key; on Windows, optionally save it to Windows Credential Manager and reload it after restart. Provide a way to forget it. Explain that audio is sent to OpenAI and usage can incur charges. Do not send anything until the user starts. No embedded keys, plaintext credential files, or diagnostic audio/transcript dumps. |
| SC3 | Long audio | Locally decode source MP3s incrementally, preserve mono/stereo channels, encode WAV chunks under the API cap, and send them sequentially. Support hours-long inputs without loading the complete source audio into RAM or writing chunk audio files. Prefer quiet cut points; do not skip or overlap decoded frames. |
| SC4 | Job view | The window remains responsive. Show the current file and chunk, and allow cancellation. Automatically retry bounded transient throttling. On a recoverable failure, explain it and let the user retry just the pending chunk, keeping completed results. Never present an incomplete job as complete. |
| SC5 | Markdown | On success, save one UTF-8 `.md` in selected file/chunk order, with labeled sections when multiple files were submitted. Preserve the returned text in its original language, without speaker labels. Confirm before overwriting and preserve an existing export on a failed write. |
| SC6 | Distribution | Provide Windows 11 x64 and ARM64 builds that need no Rust, Python, FFmpeg or API server other than OpenAI at runtime. Distribute under AGPL v3.0 with matching source and applicable dependency notices. |
| SC7 | Language | Default to Auto-detect. English and French send the selected language as a hint on every audio chunk without asking for translation. |
| SC8 | Optional text cleanup | Off by default. Disclose the extra text upload, cost, and potential incorrect edits. Request conservative corrections without rewriting, translating, or adding content. Provide separate original and cleaned exports; the completed original remains available on cleanup error or cancellation. |

## Edges and exclusions

- Invalid, missing, or unreadable source audio is an error. Empty decoded audio is distinct from a successful transcription with no speech text.
- File sections and chunks follow explicit queue and source order, not file naming or timestamp guesses. Use paths to disambiguate identical basenames. Test Unicode paths and text.
- Retry retains the pending bytes without repeating completed chunks. Ambiguous failures require explicit retry because the first request may have been processed. Cancel prevents further uploads but cannot recall submitted audio or guarantee no charge.
- Progress and completed chunk texts live in memory. Restart recovery and partial export are deferred. Persist only the Markdown the user chooses to save and, on request, the key in Windows Credential Manager.
- No speaker diarization, live capture, translation, summarization, simultaneous-track alignment, or installer/updater in v1.
