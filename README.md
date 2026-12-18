# Mot à Mot

A Windows 11 desktop utility that transcribes one meeting from one or more MP3 files and saves one Markdown document. It uses OpenAI `gpt-transcribe`; v1 does not label speakers.

## Use

1. Add your MP3s and put them in chronological order. They should be consecutive parts, not simultaneous microphone tracks.
2. Choose **Auto-detect**, **English**, or **French**. A specific choice gives OpenAI a language hint; use Auto-detect for mixed-language recordings. Enter your OpenAI API key and start transcription. To reuse the key after restarting on Windows, click **Save key**. Mot à Mot stores it in Windows Credential Manager for the current Windows user on this PC, not in a plaintext settings file. Use **Forget saved key** to remove it locally (this does not revoke it at OpenAI). If you don't save it, the key is session-only. Audio chunks are uploaded to OpenAI and can incur charges. Only upload recordings you have permission to share.
3. If an upload pauses on an error, resolve the issue and choose **Retry current chunk**. Earlier results are kept in memory and aren't uploaded again. After completion, choose **Save original…**.

**Optional AI cleanup** is off by default. When enabled, the app sends each nonempty transcript section (text, not audio) to OpenAI `gpt-5.4-mini` after transcription. It requests conservative edits to punctuation and obvious misheard words, not translation or rewriting. This adds time and API charges, and edits may be wrong. **Save cleaned…** exports a separate version; the original is always available when transcription completes, including if cleanup fails or is canceled.

The app decodes audio locally and sends mono or stereo WAV chunks of roughly two minutes, capped below OpenAI's 25 MB file limit. It prefers a quiet boundary near each cut but may split continuous speech; transcription accuracy can suffer at those cuts. Audio chunks are not saved to disk. Throttling receives bounded automatic retries; timeouts and server errors require an explicit retry because OpenAI may already have processed the request. Cancel stops local work, not necessarily processing at OpenAI. Unfinished jobs cannot be saved or resumed after closing the app.

## Build and test

On Windows 11 x64, install the Rust stable toolchain and Visual Studio Build Tools with **Desktop development with C++** (MSVC and Windows SDK). Run:

```powershell
cargo test --locked
cargo build --release --locked
```

Launch `target\release\motamot.exe`. FFmpeg and Python are not required to run or build the application. Tests use synthetic audio and loopback HTTP; they do not need an API key or make paid requests. For contribution and release checks, see [the project plan](.project/plan/PLAN.md).

## License

This project is released under the [GNU Affero General Public License, version 3 only](LICENSE) (`AGPL-3.0-only`). Dependencies retain their own licenses. For a binary distribution, provide the corresponding source for that exact build, including the lockfile and build instructions, alongside the applicable third-party notices and any dependency source required by their licenses. No binary release is included in this checkout.
