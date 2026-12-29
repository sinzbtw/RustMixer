# Delivery workflow

## Repository access

The default branch `main` accepts direct fast-forward pushes. The active ruleset protects just that branch against deletion and history rewrites. There are no further push restrictions or mandatory pre-merge reviews or checks. PRs allow squash merging. GitHub deletes the source branch after merging where permitted. Documentation lives in `docs/`. The [contribution guide](../CONTRIBUTING.md) describes contact channels.

## Security checks

- GitHub derives the dependency graph from Cargo.toml, Cargo.lock and workflows. Dependabot alerts and security fixes are enabled. The [configuration](../.github/dependabot.yml) checks Cargo and Actions weekly. Minor and patch groups are separate by ecosystem and purpose. Review major updates individually. Check Rust 0.x minor releases for compatibility breaks. Verify full action SHAs against publisher releases. Merge manually.
- CodeQL uses GitHub default setup on a standard hosted runner. Check Security → Code scanning reports including Rust. No duplicate CodeQL job in YAML is required.
- Secret scanning checks published code. Push protection helps stop detected secrets from leaving the machine. [Private reporting](../SECURITY.md) is enabled.
- GITHUB_TOKEN defaults to read access at repository level. This token cannot create or approve PRs. Ordinary [workflow](../.github/workflows/lab.yml) jobs have only `contents: read`. Only publication on an explicitly approved tag receives `contents: write`. External actions are pinned to full SHAs. Standard checkout does not retain credentials for git push.

## Build and distribution

Standard GitHub-hosted runners check pushes and PRs in the public project. CI pins the lockfile and action SHAs. Checkout discards credentials. Fork PR jobs run unprivileged and read-only. Never upload signing keys to a runner.

- On each push and PR check formatting, Clippy, Windows builds with both feature sets, tests, documentation links and CLI scenarios. Graph timings in CI are observations. An independent job runs RustSec. Physical ports, hardware budgets and stress tests run locally only.

On Windows run `python tools/test_audit.py` and `python tools/audit.py`. Verify the [dependency boundary and advisory assessment](../SECURITY.md) starting from the full RustSec report each time with no name-based exclusions. A missing report or integrity violation stops delivery.
- Scheduled nightly builds include executables, licenses, the lockfile and the revision's source archive in a short-lived verification artifact. The [driver build](driver.md#local-wavert-build) runs offline transport tests and links an unsigned x64 image in the runner workspace. Keep that image out of artifacts. Production package, installer and release checks remain separate. [Signing requirements](signing.md).
- Automatic publication requires a vX.Y.Z tag push with both RUSTMIXER_APPROVED_TAG and RUSTMIXER_APPROVED_REVISION set, owner approval for the specific tag, a signed source package, passing hardware checks, matching tag and version, a verified signed Windows installer and our own package. Delivery stays blocked until ready and approved. Publishing the repository and tasks does not authorize a release.
- Keep builds locally reproducible. Download dependencies with cargo fetch --locked and build with cargo build --release --locked --features slint-ui. Screen for private information before first publication and every push. Block local paths, secrets and confidential data. Update [SECURITY](../SECURITY.md) with findings.

tools/privacy.ps1 checks the index. With -History it also checks all ref histories and authors. It covers tracked files, package names and text contents. Pattern-based secret detection requires additional manual review before distribution.
