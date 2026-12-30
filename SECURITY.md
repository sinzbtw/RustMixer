# RustMixer security policy

## Report a vulnerability

Submit a [private vulnerability report](https://github.com/sinzbtw/RustMixer/security/advisories/new) under **Security → Advisories → Report a vulnerability**. The repository owner receives the report. Keep vulnerability details out of public Issues, Discussions, pull requests and CI logs.

Include the revision, Windows version, affected component, required privileges, steps to reproduce, expected behavior and potential impact. Remove keys, SIDs, device names and IDs, absolute paths, other people's messages and audio. If a live secret was exposed, revoke it with the provider and share the location of the leak without the secret itself.

Discuss applicability, fixes and disclosure timing in the private report. If the form is unavailable, request its restoration in Discussions without posting technical details.

## Supported versions

Development is active on `main`. There are no supported stable releases yet. Include the exact SHA even when reproducing an issue in a nightly build. Release publication and lab driver installation each require separate authorization.

## RustSec and platform boundaries

[RUSTSEC-2026-0741](https://rustsec.org/advisories/RUSTSEC-2026-0741.html) affects zvariant through 5.15.1. The lockfile now selects the patched 5.15.2 and zvariant_utils 4.2.1. Both retain the MIT license and require Rust 1.87. The audit test rejects the previous vulnerable version even when the target graph excludes it.

The complete lockfile includes zbus 5.19.0. Two reviewed D-Bus findings affect this version.

- [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html) covers a loss of connectivity. Fixes start at 6.9.0.
- [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740.html) covers loss of connectivity and memory exhaustion. Fixes start at 6.10.0.

The pinned i-slint-backend-winit 1.19.1 requests zbus ^5.14.0 on targets outside Windows, Apple, WASM and Android. That requirement excludes both fixed versions. The x64 Windows MSVC graph excludes zbus in both feature sets, including build and test dependencies. Treat the current lockfile as unsafe for platforms that enable this dependency. Before expanding platform support, update the backend to a compatible patched release, resolve the lockfile and repeat the full audit.

Audit all of Cargo.lock, including optional dependencies. CI checks advisories against cargo tree --locked on Windows x64 with all features and with none, including build, normal and dev dependencies. CI emits a warning for each exact reviewed ID paired with zbus 5.19.0 outside the Windows graph. The job fails if that package enters the Windows tree, its version changes while still affected, a different vulnerability appears, a report is missing or the audit fails. Recheck when upgrading Slint or adding a target. Remove the corresponding entry after an upstream fix. Report maintenance warnings separately from active vulnerabilities.

Run the lab locally as a standard user. Device enumeration and peak sampling stay on the PC. CLI reports can include device names. PowerShell counter collection is opt-in. Meter levels contain no PCM. Files in measurements stay local.

Review unsafe code, FFI, IPC, ACLs, profiles, directory permissions and dependency changes. Preserve the working configuration on parser failures. Network code is optional and off at startup. Installation alone grants no trust to plugins or drivers. Confine test certificates and Driver Verifier to an isolated development lab.

[GitHub checks](docs/ci.md) complement Cargo.lock auditing and manual review of RT, IPC and unsafe code. Regular CI jobs use `contents: read`. Only the approved tag publication job receives `contents: write`. Keep signing keys separate from CI and verify hashes and supply chains. Remove tokens, absolute paths and personal data before pushing changes or uploading artifacts.
