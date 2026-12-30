# Licensing review before a distribution decision

## Original code

[LICENSE](../LICENSE) assigns MIT to the independent engine and tools and GPL-3.0-only to src/slint.rs, src/ui/ and the combined Slint executable. Cargo uses license-file and publish=false. The license for the complete release remains open. The MIT core can stay compatible with GPLv3. A combined work with GPL Slint is distributed in full under GPLv3. Check the standalone engine without Slint against its actual chain. Process separation alone cannot determine the licensing status of a future combined product.

Both UI components have SPDX headers consistent with LICENSE. If GitHub cannot identify the mixed license fully, consult the [tree terms](../LICENSE) and [GPLv3 text](../LICENSE-GPL-3.0.txt) directly.

## Slint

Cargo.lock pins Slint 1.19.1. Published packages offer three paths. We checked local crate LICENSES, the [developer FAQ](https://slint.dev/faqs) and [open-source application terms](https://slint.dev/get-started/).

1. GPL-3.0-only is the current free open-source path. When distributing binaries comply with [GPL §§4–6](../LICENSE-GPL-3.0.txt), preserve notices and provide corresponding source, generator files, build scripts, versions and changes. Prepare a source kit and access method per tag before publication. Verify a repeat build. The Royalty-free banner condition belongs to a different license.
2. [Royalty-free 2.0](https://slint.dev/legal/royalty-free/2.0/) allows free desktop integration. It requires AboutSlint under §2(a) or an accessible badge on a public page under §2(b). Conditions restrict standalone library distribution and embedded use. This agreement alone conflicts with our goal of open licenses for the entire build. RustMixer retains the GPL route.
3. A commercial agreement exceeds the budget.

## Locked graph review

In PowerShell run `$items = @(./tools/licenses.ps1)`, then `$items | Group-Object SPDX | Sort-Object Count -Descending`. The script reads cargo metadata --offline --locked for x86_64-pc-windows-msvc and walks normal and build edges with features enabled, separating dev-only dependencies. The reviewed graph contained 304 third-party packages counting versions and build dependencies. Before reachability filtering only the root declared license-file without license. Eleven packages in the full target metadata offer Slint alternatives. If backend tests or Skia appear, check actual linkage. Prior cargo tree normal counts have a different scope.

Terms include MIT, Apache-2.0, Unicode-3.0, BSD, ISC, Zlib, BSL-1.0 and OR/AND expressions. Record the selected OR branch, satisfy all AND terms and check files with individual licenses. windows and windows-sys offer MIT/Apache-2.0. Manually match external resources, logos, presets, embedded fonts and proc-macro dependencies to package files. Manifest SPDX checks cover declarations. Before release inventory notices and sources in the actual distribution and audit plugins, installer, SDKs and RustSec separately. Artifacts stay local.

### Slint accessibility feature

The desktop client enables Slint's `accessibility` feature. Cargo added 18 packages to the cross-platform lockfile. Five new resolved Windows x64 packages enter the normal and build graph. The previous package versions remain pinned. The independent Windows engine builds without this feature. Verify with [the local inventory](../tools/licenses.ps1) and [repeat the audit](../SECURITY.md) if the feature set, lockfile or target changes.

| Package | Version | Declared SPDX |
|---|---|---|
| accesskit | 0.25.2 | MIT OR Apache-2.0 |
| accesskit_consumer | 0.39.3 | MIT OR Apache-2.0 |
| accesskit_windows | 0.35.3 | MIT OR Apache-2.0 |
| accesskit_winit | 0.34.3 | Apache-2.0 |
| uuid | 1.30.0 | Apache-2.0 OR MIT |

The five packages offer a free open-source license path. Retain applicable notices and review target-specific license files before distribution. The [size and resident-memory comparison](engine.md#accessibility-cost) covers this release build of the prototype.

## Individual components

The [current VST3 SDK](https://github.com/steinbergmedia/vst3sdk/blob/master/LICENSE.txt) uses MIT. Plugin licenses and trademark terms remain independent. Check the precise [ASIO SDK](https://www.steinberg.net/developers/) distribution and GPL conditions before integration. No third-party executables, licensed cables or driver samples were added as dependencies. Assess SYSVAD and WDK terms before choosing code for our package. Decide final distribution licensing from the audited sources actually used.
