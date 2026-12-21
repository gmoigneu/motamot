# Mot à Mot GPUI prototype

This is an isolated development build of the proposed interface; it is not yet the released Mot à Mot application. It reuses the production transcription, summary, export, language preference, and Windows credential modules. The existing app remains the primary build.

The prototype includes a welcome screen, masked API key entry and an OpenAI authentication check, a multi-file picker and drop zone, ordered file controls, an animated indeterminate progress bar, and transcript/summary views with copy and save. Audio and summary requests are real and can incur API charges. Linux keeps the key for the session; on Windows the prototype can load an existing key and explicitly save one in Windows Credential Manager.

On Linux, install GPUI's documented system dependencies and run `cargo +1.100.1 run --locked` from this directory. `cargo +1.100.1 test --locked` runs the automated tests without making paid requests. The explicitly ignored `live_*` tests use the test key from `/tmp/motamot` and make network requests; the transcription and summary tests can incur charges.

This remains a work in progress: native picker and drag-and-drop need end-to-end desktop tests, Markdown rendering is limited, the key input needs a production-grade accessible text control, the new UI does not yet expose all existing settings, and its visual fidelity and motion need refinement. Windows VM rendering, integration into the main app/release, and production performance remain unverified.

GPUI 0.3.0 was checked with Rust 1.100.1; the main app's toolchain and dependencies have not been changed. On Windows, use a native MSVC toolchain with the Windows SDK including `fxc.exe`. Cross-compiled Windows builds need precompiled GPUI shaders supplied through `GPUI_SHADERS_DIR`, as described in `gpui_renderer_d3d11`'s build script.
