# Development order and acceptance criteria

Apply the [RustMixer criteria](performance.md) in stages 0–8. Run hardware checks on an available Windows rig. Keep every unfinished test in the [register](open.md) until evidence is available.

Each of the [29 tasks](backlog.md) includes checks and labels. Numbering follows §24. Every stage needs a release-mode run, a record of changes, comparison with the previous result and documentation updates. Zero expenditure and local development apply throughout. Keep experiments labeled as such until the criteria pass.

| Stage | Dependency | Exit criteria |
|---|---|---|
| 0. Available research complete | Specification | [Report](stage0.md) consolidates the research and experiments. Hardware and external requirements are [tracked separately](open.md) |
| 1. Foundation | Stage 0 and owner authorization. In progress | Real microphone plus a second source to headphones, separate headless process, invalidation recovery, local IPC, one hour without skips and measured round trip |
| 2. System devices | Research alongside 1, [package gates](signing.md) | A signed pair works in any application without third-party dependencies. Clean install, repeat install, upgrade, reboot, rollback and uninstall preserve other devices. Interim user-mode work leaves this task open |
| 3. Routing | Stage 1 and port contract | Common matrix and graph, multiple formats, independent rates and feedback protection. Click-free plan changes, one hour without queue drift and measured p99 |
| 4. Workspace | Stage 1, [Rust + Slint](adr/0001-slint.md), stage 3 for the matrix | Edit, save and restore layouts and handle abnormal exit. Check §15–18 mechanisms, UIA, all themes, multiple screens and tray while the independent mix runs |
| 5. Processing | Stage 1, buffers from 3, editor from 4 | DSP reference tests, measured bypass, group delay and dynamics. Test third-party host crashes and hangs |
| 6. Automation | Stage 1, API and graph from 3. Virtual port binding after 2 | PTT and profile with windows closed, session handling, ACLs and API fuzzing with resource limits |
| 7. Extensions | Stage 1 and buses from 3. Integrate 4–6 as ready | Verify separate tracks, import, lossy networks and a private report. Inactive modules release resources |
| 8. Stabilization | Starts with 1. Full acceptance after 1–7 including 2 | 72 h, §22 hardware and applications, [RustMixer performance acceptance](performance.md) on the full graph, reproducible delivery with signature and rollback checks. Public release requires authorization |

## Risk register

| Risk | Likelihood / impact | Detection and response |
|---|---|---|
| No zero-cost signing for our package | High / blocks 2 | Obtain provider confirmation instead of inferring eligibility from prices. Check programs and partners, keep the user-mode path and clearly identify missing system microphone support |
| Installation changes a Windows role | Medium / critical | Compare defaults before and after. Publish only on explicit request. Stop rollout on differences |
| USB and onboard clock drift | High / high | Log clocks and ring fill for an hour. Separate queues and bounded ASRC correction |
| UI delays RT | Medium / critical | Block the UI thread and terminate its process during capture. Use only snapshots and bounded IPC |
| Long tail at small buffers | High / high | Measure lateness, xruns and DPCs separately. Identify the driver or long callback |
| Plugin hangs or corrupts memory | High / critical | Separate process, deadline, bypass and stop repeating failed loads |
| Profile causes feedback | Medium / high | Validate cycles, mark loopback and physical returns, provide emergency mute |
| Configuration or audio disclosure | Medium / high | Session IPC, minimal reports, ACLs, no arbitrary commands, network off |
| Hidden windows and plugins retain growing memory | High / high | Measure the whole group, run 100 open cycles, stop invisible subscriptions and unload the UI |
| SDK or dependency terms change | Medium / high | Lockfile, SBOM, license and terms review before accepting upgrades, isolate optional hosts |
| Hidden regression | High / high | Repeat the saved RustMixer graph on the same PC. Record SHA and period. Include all processes and the driver |

## Next experiments

Focus on 01.01–01.03 and continued Slint work. For 00.01 record available results at every stage. Tasks 00.04–00.06 need dedicated conditions. System cables require full testing of our driver. Signing gates its distribution and dependent checks. Overall costs and final features remain unchanged. [Open questions](open.md).
