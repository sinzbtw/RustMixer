# RustMixer

Before working, read the [goal](docs/goal.md), [status](README.md) and the owner's local specification if available. Keep the specification out of Git and public artifacts. Work through stages 0–8 in small, verifiable changes. At each stage boundary, update results, open risks and exit criteria. Compilation alone cannot close a task. Real devices, processing and counters are mandatory. Test signals are allowed only in explicitly identified tests.

## Language and localization

- English is the primary language for development and public communication. Write new commits, source comments, technical and community documentation, decisions, backlog entries, GitHub Issues, labels, pull requests and templates in English. Keep existing Git history intact.
- Maintain [README.md](README.md) as the primary English guide and [README.ru.md](README.ru.md) as its complete Russian translation. Update both in the same change. Keep the English | Русский switch at the top of both, with matching status, examples, commands, limitations and links.
- English is the default UI language. Keep translatable text in the presentation layer. Preserve stable device IDs, command names, protocol keys and stored identifiers across locales. Keep translations, formatting and text layout off the audio thread. See the [Slint decision](docs/adr/0001-slint.md).

## Engineering constraints

- Budget zero. Use open source with compatible, free licenses. Check licenses, transitive dependencies and sizes. No purchases. CI runs on standard free GitHub-hosted runners only. Publishing and external submissions require separate permission.
- Prioritize Windows 11 and support Windows 10 where possible. Use Rust for the engine and native UI only. No Electron, Chromium, Node runtime or web stack. Rust + Slint is approved. The comparison is closed. Reconsider only with a technical rationale and separate approval. UI, profiles and workspaces are independent. Closing or hanging the UI must not stop audio or macros.
- Use a dynamic graph without fixed strip limits. Internal buses stay internal. Create only explicitly requested endpoints with stable identities. Leave other devices and defaults alone. No mandatory VB components, registration, telemetry or background networking.
- Before implementing a driver, substantiate a zero-cost path or present alternatives to the owner. Use standard Microsoft signing with Secure Boot enabled. Test signing is confined to an isolated lab. Use least privilege, check ACLs, IPC and lengths, and isolate third-party code.
- Real-time processing must avoid allocation, lock waits, files, networking and UI calls. Prepare buffers in advance and switch graphs at block boundaries. Process only active routes. Prioritize uninterrupted audio.
- RustMixer is an independent open-source audio platform. Apply its [performance protocol](docs/performance.md) at every stage. Development and acceptance are independent of third-party mixers. Keep external comparative research and measurements out of Git, issues, CI logs and public artifacts.
- On the baseline graph, count every process and attributable driver costs. CPU ≤1% background and ≤3.3% with a window. WS and Private WS each ≤16 MB. GPU ≤0.1% background and ≤1% with a window. Disk ≈0, network off, zero losses over 1/24/72 h. At 128 frames and 48 kHz, require p99 RTT ≤10 ms, added latency ≤1 period, p99 processing ≤50% of the period and maximum <100%. Test 2/8/32/128 strips. Compare with the last accepted RustMixer build. Separate observations from measurements. Never hide regressions by increasing buffers.
- Signing gates distribution of the project's own driver package and dependent tests. The rest proceeds independently. A third-party driver cannot permanently replace ours. On this PC test physical inputs and outputs separately without audible monitoring. Installing experimental drivers or changing system settings requires separate permission.
- Change these constraints only with technical justification and separate approval.
