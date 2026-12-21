# Mot à Mot

A Windows 11 desktop utility that transcribes one meeting from one or more MP3 files, previews the result, and saves Markdown. It uses OpenAI `gpt-transcribe`; it does not label speakers.

## GPUI preview

The new GPUI interface is an **experimental preview** in this repository. The current GitHub release uses the existing interface; the screenshots below show the preview running on Linux with fictional example content.

| Welcome and key setup | Recordings |
| --- | --- |
| ![Welcome screen with a purple waveform](docs/screenshots/gpui-welcome.png) | ![File selection with two example recordings](docs/screenshots/gpui-files.png) |
| ![OpenAI key verification screen](docs/screenshots/gpui-connect.png) | ![Transcript preview](docs/screenshots/gpui-transcript.png) |

![Meeting summary preview](docs/screenshots/gpui-summary.png)

The preview starts with a welcome screen and OpenAI key verification. Add recordings by dropping MP3 files onto the window or clicking the drop area, arrange them in order, and start transcription. The results screen provides the transcript, optional cleaned version, and generated meeting summary, with copy and Markdown save actions. Use **New transcription** to clear an earlier result after confirmation; the selected files remain in place. The interface can switch between English and French.

Audio is uploaded to OpenAI for transcription; optional cleanup and summaries send transcript text to OpenAI. These requests can incur API charges. On Linux the key is kept for the session. On Windows the preview can load or explicitly save a key in Windows Credential Manager.

For build instructions and current limitations, see the [GPUI preview documentation](prototypes/gpui-spike/README.md). The preview has been exercised on Linux and in a Windows 11 VM, but its accessibility, full Markdown rendering, and release integration are still in progress.

## Download

Get the latest [GitHub release](https://github.com/gmoigneu/motamot/releases/latest). Choose **windows-amd64** for an Intel or AMD x64 PC, or **windows-arm64** for Windows on Arm. Extract the ZIP and open `motamot.exe`. These builds are unsigned, so Windows SmartScreen may show a warning. The release includes SHA-256 checksums and the corresponding source.

Mot à Mot requires a graphics driver with OpenGL 2.0 or later. Some virtual machines provide only OpenGL 1.1 by default and need an appropriate graphics driver or a software OpenGL implementation.

The v0.3 release also requires the [Microsoft Visual C++ x64 Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe) on Windows x64 if it is not already installed. The source configuration builds subsequent MSVC releases with the C runtime linked statically.

## Use

The interface supports English and French. It follows the system UI language by default; change **Interface language** in the settings to choose either language explicitly. This setting is saved locally and is independent of the recording language. Meeting transcripts and summaries retain the language of the recording.

1. Add your MP3s and put them in chronological order. They should be consecutive parts, not simultaneous microphone tracks.
2. Choose **Auto-detect**, **English**, or **French**. A specific choice gives OpenAI a language hint; use Auto-detect for mixed-language recordings. Enter your OpenAI API key and start transcription. To reuse the key after restarting on Windows, click **Save key**. Mot à Mot stores it in Windows Credential Manager for the current Windows user on this PC, not in a plaintext settings file. Use **Forget saved key** to remove it locally (this does not revoke it at OpenAI). If you don't save it, the key is session-only. Audio chunks are uploaded to OpenAI and can incur charges. Only upload recordings you have permission to share.
3. If an upload pauses on an error, resolve the issue and choose **Retry current chunk**. Earlier results are kept in memory and aren't uploaded again. Review the transcript in the app, then choose **Save Markdown…** or **Copy text**. Switch between Original, Cleaned, and Summary to review or export each available version.

To create meeting notes, choose **Generate summary** after transcription. The app sends the original transcript (text, not audio) to OpenAI `gpt-5.4-mini`; for long meetings it sends sections separately and combines the results. This is optional and can incur additional API charges. Summaries may miss details or misstate decisions, owners, and dates, so check them against the original. A failed or canceled summary leaves the transcript available; the summary can be saved separately as Markdown.

**Optional AI cleanup** is off by default. When enabled, the app sends each nonempty transcript section (text, not audio) to OpenAI `gpt-5.4-mini` after transcription. It requests conservative edits to punctuation and obvious misheard words, not translation or rewriting. This adds time and API charges, and edits may be wrong. The Cleaned tab can export a separate version; the original is always available when transcription completes, including if cleanup fails or is canceled.

The app decodes audio locally and sends mono or stereo WAV chunks of roughly 90 seconds, capped below OpenAI's 25 MB file limit. It prefers a quiet boundary near each cut but may split continuous speech; transcription accuracy can suffer at those cuts. Audio chunks are not saved to disk. Throttling receives bounded automatic retries; timeouts and server errors require an explicit retry because OpenAI may already have processed the request. Cancel stops local work, not necessarily processing at OpenAI. Unfinished jobs cannot be saved or resumed after closing the app.

## Build and test

On Windows 11 (x64 or ARM64), install the native Rust stable MSVC toolchain and Visual Studio Build Tools with **Desktop development with C++**, the Windows SDK, and tools for your architecture. ARM64 also needs LLVM `clang` on `PATH` to build `ring`. Run:

```powershell
cargo test --locked
cargo build --release --locked
```

Launch `target\release\motamot.exe`. FFmpeg and Python are not required to run or build the application. Tests use synthetic audio and loopback HTTP; they do not need an API key or make paid requests. For an offline build from the release's `-source.tar.gz` archive, use `cargo build --release --frozen`; dependencies and the Cargo configuration to use them are included. Each binary ZIP records the actual Rust toolchain used in `build-toolchain.txt`. For contribution and release checks, see [the project plan](.project/plan/PLAN.md).

## License

This project is released under the [GNU Affero General Public License, version 3 only](LICENSE) (`AGPL-3.0-only`). Dependencies retain their own licenses. The release ZIPs include third-party license files. The matching `-source.tar.gz` asset includes the exact project source, lockfile, build instructions, and vendored dependency source and licenses.
