# Mot à Mot app development

This crate builds the GPUI desktop interface. It reuses the transcription, summary, export, language preference, and Windows credential modules in the repository’s `src` directory. The root crate retains the earlier interface for regression testing.

The app includes a welcome screen, masked API key entry and an OpenAI authentication check, a multi-file picker and drop zone, ordered file controls, a completed/total chunk count across all selected files, and transcript/summary views with copy and save. Audio and summary requests are real and can incur API charges. Linux keeps the key for the session; on Windows the app can load an existing key and explicitly save one in Windows Credential Manager.

On Ubuntu Linux, install the system dependencies and run the app from this directory:

```sh
sudo apt-get install libfontconfig1-dev libfreetype6-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-dev libwayland-dev
cargo +stable run --locked
```

The app was tested with Rust 1.100.1. Run `cargo +stable test --locked` for the automated tests; the default suite makes no paid requests. The explicitly ignored `live_*` tests use the test key from `/tmp/motamot` and make network requests; transcription and summary tests can incur charges. The user-recording test also requires `MOTAMOT_TEST_RECORDING` to point to a recording you are authorized to upload.

The Linux renderer and Windows 11 VM renderer, Windows file picker, transcription, and summary have been exercised. Native drag-and-drop, accessibility, and production performance need further testing. Markdown copy and save preserve the original text; the in-app renderer supports common headings, lists, and emphasis.

GPUI 0.3.0 was checked with Rust 1.100.1; this crate has its own dependency lockfile. On Windows, install the native Rust MSVC toolchain and Visual Studio Build Tools with the Windows SDK including `fxc.exe`, then run `cargo +stable run --locked` from this directory. Cross-compiled Windows builds need precompiled GPUI shaders supplied through `GPUI_SHADERS_DIR`, as described in `gpui_renderer_d3d11`'s build script.
