# RustMixer project goal

Build an independent, free audio platform for everyday use on Windows 11 and compatible Windows 10 systems. Owner decisions, the [architecture](architecture.md), [feature matrix](features.md) and [project rules](../AGENTS.md) define the full scope. Every item in the [plan](plan.md) and [backlog](backlog.md) contributes to acceptance of the complete product. The goal is active.

## Required capabilities

- Dynamic hardware and virtual devices, strips, groups, buses, cables and multichannel routes without artificial limits. A signed RustMixer driver and Windows endpoint lifecycle management without duplicates or mandatory third-party products.
- An independent Rust engine, processing across multiple clock domains, synchronization and fault recovery. A shared model for the routing matrix, classic mixer and visual node editor.
- Rust + Slint with keyboard access, themes, scaling, module movement between monitors, profiles, a workspace editor, background operation and live UI changes without stopping audio.
- The full DSP suite, isolated VST3 processing, application sessions, profiles and rules, macros, MIDI, shortcuts and a local API. Recording, soundboard, LAN audio, logging and diagnostics.
- Reproducible local checks for individual components and the whole system, [RustMixer performance criteria](performance.md) at every stage and continuous runs of 1, 24 and 72 hours. Installation, updates, removal, standard secure signing, license checks and delivery tests. Public release requires approval.
- Standard free CI, open source, compatible free distribution, independence from third-party mixers, no telemetry, paid features or mandatory network connection.

Measure all components and system overhead. The baseline graph must keep CPU at or below 1% in the background and 3.3% with the window open, and GPU at or below 0.1% and 1% respectively, with zero losses. At 128 frames and 48 kHz, p99 RTT must be ≤10 ms. For every format, added latency over the direct loop must be ≤1 period, p99 processing ≤50% of the period and maximum <100%. Test scaling through 128 strips and beyond. Compare RustMixer revisions on an unchanged graph. For each sample in every mode, sum all RustMixer components and attributable system costs. Working Set target ≤48 MB, maximum ≤64 MB. Private Working Set target ≤24 MB, maximum ≤32 MB. Use decimal MB and report Private Bytes separately. Document target misses. Enforce both maxima at acceptance. Focus memory optimization after implementing and integrating features. Preserve functionality, accessibility, UI quality, stability and architecture. All acceptance criteria use RustMixer's own workloads and measurements.

## Execution priorities

Develop our WDM/WaveRT driver, the live routing engine and the native Rust + Slint mixer concurrently. Continue all independent parts of the 25-section specification. Start from working component contracts and integrate as each becomes available. Signing gates distribution and dependent tests. Keep the budget at zero. Installation of experimental drivers, changes to Windows settings, release publication and spending require separate owner permission.

Complete each task against all its acceptance criteria, document evidence and close the corresponding GitHub Issue. When retries stop yielding evidence, record the cause, impact and condition for resuming in the [risk register](open.md). Switch to independent work until that condition changes. Run endurance tests alongside development, retain complete reports and schedule a repeat only when it answers an open question.

Acceptance requires working code, hardware measurements and evidence in the linked GitHub Issues. Each intermediate milestone establishes readiness only for that part.
