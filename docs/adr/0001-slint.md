# ADR 0001. Rust and Slint for the desktop UI

**Accepted by the RustMixer owner.** Effective from stage 0. Write the main interface, mixer, detached windows and editors in Rust and Slint. Reopen framework selection only for a documented technical reason with separate approval. [Previous measurements](../ui.md) remain historical evidence. Comparison work has ended. The original win32-lab archives the GDI experiment and is excluded from the normal benchmark script.

The constraints are native windows on Microsoft Windows, independent operation on a zero budget, dynamic panels, partial meter updates and the ability to stop rendering. The build, second window, current endpoints and hiding have been verified. The declarative model supports typed callbacks and separate state. Use winit and software rendering with the minimum feature set. Evaluate renderer choices within Slint separately.

- Keep the engine and control API independent of Slint. The UI can exit completely. The model shows the latest revisioned state. The prototype still reads peak levels directly. Moving to engine telemetry must keep UI calls outside the audio callback.
- Prefer [ListView](https://docs.slint.dev/latest/docs/slint/reference/std-widgets/views/listview/) for variable strip counts, shared data across detached windows and visibility events in place of constant repainting. A hidden window stops polling. The tray retains a shell handler.
- Apply §19 and the [protocol](../performance.md) to all processes and the driver together. Track WS, Private WS and Private Bytes separately. Monitor p99 responsiveness throughout implementation. Focus memory optimization after feature integration and retain the UI architecture and quality. Release requires the full feature set and accessibility, including HiDPI, keyboard navigation and multiple monitors.
- UI code stays under GPL-3.0-only. A separate [license review](../licensing.md) gates public distribution.

## Localization

Use English as the source language. Mark messages in Slint with `@tr` and pass variable values as arguments so each translation can choose their order. Preserve the spelling of product names and the device names reported by Windows. Keep dynamic client messages in the UI and machine-readable counters in the protocol. Build and apply translations on the UI thread. Before shipping a new language, check the mixer, inspector, tray and detached controls at different DPI settings for clipping and keyboard access.
