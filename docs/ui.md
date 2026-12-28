# Native UI lab

Archived research preceding approval of Rust + Slint. The comparison is closed. See the [decision](adr/0001-slint.md) and [current Slint protocol](stage0.md).

The experiment measured the cost of a background client and identical Core Audio work. Every variant requires an independent engine. The lab included two structurally different candidates and began by examining state ownership and redraw costs.

| Candidate | Mixer, panels and windows | Keyboard, DPI, integration | Maintenance cost |
|---|---|---|---|
| [Slint](https://slint.dev/legal/license/) | Declarative model, conditional panels and separate Window. Dock tree and state transfer need custom work | Typed Rust API, logical pixels, standard controls. Check focus when moving to another display | GPLv3 for the lab. Alternative attribution terms exist. Track compiler, renderer and font footprint |
| [egui](https://github.com/emilk/egui) | Immediate mode suits graphs and debugging. Measure relayout per update. Needs a native host and docking adapter | Test Rust, Viewport, DPI and AccessKit on Windows | MIT/Apache-2.0. Candidate for a third trial if partial updates proved expensive |
| [Iced](https://github.com/iced-rs/iced) | update/view, subscriptions, multiple windows and pane_grid fit workspaces | Rust. Check keyboard, panel movement, tiny-skia and wgpu sizes | MIT. Measure two renderer profiles separately if docking is problematic |
| [Win32 and Direct2D](https://learn.microsoft.com/en-us/windows/win32/direct2d/direct2d-overview) | Control HWND, invalidation region and GPU lifecycle directly. Use GDI for a Win32 baseline first | Rust FFI. Requires WM_DPICHANGED, UI Automation, focus and device loss tests | System DLLs. Implement interaction and accessibility ourselves. GDI prototype built, Direct2D unmeasured |
| [Qt 6](https://www.qt.io/development/open-source-lgpl-obligations) | QDockWidget and floating windows provide editor operations | Qt Widgets, high DPI, keyboard and a Rust/C++ bridge | LGPLv3 for eligible modules. Check DLL replacement, notices and modified sources. Account for C++ size and individual module licenses |
| [WinUI 3](https://github.com/microsoft/microsoft-ui-xaml) | Native XAML controls, additional AppWindows, custom docking | WinRT, separate Rust integration and activation contract | MIT UI. Check Windows App SDK conditions, runtime loading and multiple-window costs separately |

GDI provided a minimal Windows setup. Slint tested declarative software rendering without a mandatory GPU. Both shared a model. The lab sought a memory floor and the cost of ordinary controls. The owner closed the comparison and selected Rust + Slint.

## Paired release runs

See the [protocol](performance.md) for hardware. One process per variant, 22 active endpoints, 30 ms requested interval and −12 dB threshold. Main window about 940×700, summary window, light/dark themes, divider, swapping and tray. IAudioMeterInformation returns real readings with a −60 dB floor. N/A marks a failed query. Hiding stops meter queries but leaves the restore timer running. Release, strip=symbols, no manual LTO or opt-level tuning.

First series at requested 33 ms, 15 s per run. With zero readings above the floor in the main windows, p95 intervals were 54.066 ms for Win32 and 33.703 ms for Slint. Poll counts differed substantially. In the second series both timers requested 30 ms. Warmup 2 s, measurement 20 s, start to exit 26 s. Intervals include startup and shutdown. Ready is an internal marker. Verify first DWM presentation separately.

| Scenario | Mean/p95 CPU, % | Mean WS / Private WS / Private Bytes, MiB | Ready, ms | Polls | p95, ms | Readings > −60 |
|---|---|---|---:|---:|---:|---:|
| GDI, main | 0.53 / 1.50 | 14.59 / 1.93 / 2.55 | 45 | 828 | 36.506 | 941 |
| Slint, main | 0.23 / 0.47 | 24.77 / 6.11 / 6.86 | 59 | 857 | 30.644 | 857 |
| GDI, inspector | 0.43 / 1.24 | 14.49 / 1.81 / 2.43 | 58 | 829 | 35.974 | 829 |
| Slint, inspector | 0.21 / 0.57 | 25.03 / 6.37 / 7.12 | 129 | 855 | 30.699 | 1315 |
| GDI, tray | 0.01 / 0.09 | 15.59 / 1.80 / 2.47 | 55 | 0 | — | — |
| Slint, tray | 0.01 / 0.10 | 25.67 / 5.99 / 6.76 | 75 | 1 before hiding | — | — |

The GDI EXE measured 184,320 bytes and Slint 13,566,976 bytes. In the Windows x64 release normal tree cargo tree reported 16 and 226 unique dependencies respectively excluding the root, including transitive dependencies. The complete lockfile covers additional targets. Read mean WS, Private WS and Private Bytes separately. With the same device count CPU depends on activity, changed rows and repaint behavior. GDI recreates the back buffer on each change. Slint receives individual row updates. Initial data favors GDI memory and Slint polling p95. The 14–15 samples per variant give a preliminary range. External activity could change between trials. A fixed source, randomized order and repetition are needed for stronger inference.

## Verification log and remaining questions

- Both programs ran on a physical PC. Release builds received endpoint values and timer events. Tested three scenarios, automatic exit of each process and a successful shell response to icon registration. Poll time and actual frame presentation time differ.
- Manual protocol for both variants. Change one input threshold. Check that the summary responds as it crosses the current level and system volume stays intact. Swap sides and scroll to the final device. Drag the divider, change theme and resize the main window. Open Inspect, move it to another display, close and reopen. Press Tray and left-click the icon. Test exit with Inspector open and on shell failure. Capture video and ETW locally only with the data owner's consent.
- Manual actions, accessibility, DPI 100/150/200%, multiple monitors, contrast, precise frame times, GPU, Explorer restart and long hotplug tests remain open. GDI uses custom hit testing and the system font without a complete keyboard path. Slint uses standard buttons and Slider. Swap panels with one command and resize them by dragging. Inspector summarizes counters. Full tabs, docking and movement of arbitrary modules belong to stage 4.
- [ADR 0001](adr/0001-slint.md) records the approved stack. Results above predate that decision. Only Slint proceeds to load testing.
