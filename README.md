# Mot à Mot

A Windows 11 desktop utility that transcribes one meeting from one or more MP3 files, previews the result, and saves Markdown. It uses OpenAI `gpt-transcribe`; it does not label speakers.

## Screenshots

The screenshots show the redesigned app running on Linux with fictional example content.

| Welcome and key setup | Recordings |
| --- | --- |
| ![Welcome screen with a purple waveform](docs/screenshots/gpui-welcome.png) | ![File selection with two example recordings](docs/screenshots/gpui-files.png) |
| ![OpenAI key verification screen](docs/screenshots/gpui-connect.png) | ![Transcript preview](docs/screenshots/gpui-transcript.png) |

![Meeting summary preview](docs/screenshots/gpui-summary.png)

The app starts with a welcome screen and OpenAI key verification. Add recordings by dropping MP3 files onto the window or clicking the drop area, arrange them in order, and start transcription. The results screen provides the transcript, optional cleaned version, and generated meeting summary, with copy and Markdown save actions. Use **New transcription** to clear an earlier result after confirmation; the selected files remain in place. The interface can switch between English and French.

Audio is uploaded to OpenAI for transcription; optional cleanup and summaries send transcript text to OpenAI. These requests can incur API charges. On Linux the key is kept for the session. On Windows the app can load or explicitly save a key in Windows Credential Manager.

For build instructions and current limitations, see the [app development documentation](app/README.md). The interface has been exercised on Linux and in a Windows 11 VM; accessibility and native drag-and-drop need further testing.

## Download

Get the latest [GitHub release](https://github.com/gmoigneu/motamot/releases/latest). Choose **windows-amd64** for an Intel or AMD x64 PC, or **windows-arm64** for Windows on Arm. Extract the ZIP and open `motamot.exe`. These builds are unsigned, so Windows SmartScreen may show a warning. The release includes SHA-256 checksums and the corresponding source.

The redesigned app uses GPUI's Direct3D 11 renderer on Windows and requires a compatible graphics device or driver.

The Windows release links the C runtime statically.

## Use

The interface supports English and French. It follows the system UI language by default; use the language control in the upper-right corner to switch languages. This setting is saved locally and is independent of the recording language. Meeting transcripts and summaries retain the language of the recording.

1. Add your MP3s and put them in chronological order. They should be consecutive parts, not simultaneous microphone tracks.
2. Choose **Auto-detect**, **English**, or **French**. A specific choice gives OpenAI a language hint; use Auto-detect for mixed-language recordings. Enter your OpenAI API key and start transcription. To reuse the key after restarting on Windows, click **Save key**. Mot à Mot stores it in Windows Credential Manager for the current Windows user on this PC, not in a plaintext settings file. Use **Forget saved key** to remove it locally (this does not revoke it at OpenAI). If you don't save it, the key is session-only. Audio chunks are uploaded to OpenAI and can incur charges. Only upload recordings you have permission to share.
3. If an upload pauses on an error, resolve the issue and choose **Retry current chunk**. Earlier results are kept in memory and aren't uploaded again. Review the transcript in the app, then choose **Save Markdown…** or **Copy text**. Switch between Original, Cleaned, and Summary to review or export each available version.

To create meeting notes, choose **Generate summary** after transcription. The app sends the original transcript (text, not audio) to OpenAI `gpt-5.4-mini`; for long meetings it sends sections separately and combines the results. This is optional and can incur additional API charges. Summaries may miss details or misstate decisions, owners, and dates, so check them against the original. A failed or canceled summary leaves the transcript available; the summary can be saved separately as Markdown.

**Optional AI cleanup** is off by default. When enabled, the app splits the transcript into short text sections and sends them to OpenAI `gpt-5.4-mini` after transcription. It requests conservative edits to punctuation and obvious misheard words, not translation or rewriting. This adds time and API charges, and edits may be wrong. The Cleaned tab can export a separate version; the original is always available when transcription completes, including if cleanup fails or is canceled.

The app scans the selected MP3s before uploading to count all chunks. It sends the original compressed audio frames in chunks of up to 24 MB. Split chunks include a short overlap so the MP3 decoder can recover audio at each boundary. Continuous speech at a boundary may be split or repeated in the transcript. The app shows completed chunks out of the total for the job. Audio chunks are not saved to disk. Throttling receives bounded automatic retries; timeouts and server errors require an explicit retry because OpenAI may already have processed the request. Cancel stops local work, not necessarily processing at OpenAI. Unfinished jobs cannot be saved or resumed after closing the app.

## Build and test

On Windows 11 (x64 or ARM64), install the native Rust stable MSVC toolchain and Visual Studio Build Tools with **Desktop development with C++**, the Windows SDK, and tools for your architecture. ARM64 also needs LLVM `clang` on `PATH` to build `ring`. Run:

```powershell
cargo test --locked --manifest-path app/Cargo.toml
cargo build --release --locked --manifest-path app/Cargo.toml
```

Launch `app\target\release\motamot-gpui.exe`. FFmpeg and Python are not required to run or build the application. Tests use synthetic audio and loopback HTTP; they do not need an API key or make paid requests. For an offline build from the release's `-source.tar.gz` archive, use `cargo build --release --frozen --manifest-path app/Cargo.toml`; dependencies and the Cargo configuration to use them are included. Each binary ZIP records the actual Rust toolchain used in `build-toolchain.txt`. For contribution and release checks, see [the project plan](.project/plan/PLAN.md).

## License

This project is released under the [GNU Affero General Public License, version 3 only](LICENSE) (`AGPL-3.0-only`). Dependencies retain their own licenses. The release ZIPs include third-party license files. The matching `-source.tar.gz` asset includes the exact project source, lockfile, build instructions, and vendored dependency source and licenses.
