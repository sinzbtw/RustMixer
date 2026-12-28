# Contributing to RustMixer

Follow our [code of conduct](CODE_OF_CONDUCT.md). Report vulnerabilities through the [private channel](SECURITY.md#report-a-vulnerability).

## Where to start

- Ask installation, routing or hardware questions in [Discussions](https://github.com/sinzbtw/RustMixer/discussions).
- Use the [bug template](https://github.com/sinzbtw/RustMixer/issues/new?template=bug.md) for reproducible problems and the [feature template](https://github.com/sinzbtw/RustMixer/issues/new?template=feature.md) for specific proposals. You can also [start a blank issue](https://github.com/sinzbtw/RustMixer/issues/new).
- Check [open issues](https://github.com/sinzbtw/RustMixer/issues) and fill in the [PR template](.github/PULL_REQUEST_TEMPLATE.md) before submitting a fix. List the hardware tests you actually performed. Keep private logs local.

## Preparing a change

Read the [constraints](AGENTS.md), [plan](docs/plan.md) and [local tasks](docs/backlog.md) first. Pick one verifiable task. Use English for commit messages, source comments, documentation, issues, reviews, pull requests and public discussions. Explain what users will notice. Keep the English and Russian README versions in sync in each change.

1. Build the baseline and record the measurement scenario.
2. When changing graph ownership, ABI, budgets or licensing, include the technical rationale, alternatives and criteria for revisiting the decision. Changing constraints requires separate approval.
3. Test the specific risk, update the guide and changelog, run the [checks](docs/testing.md) and repeat measurements.
4. Report Windows version, sample rate, quantum, routes, window mode, results, deviations and known gaps in the PR. Remove paths, personal names, dumps, profiles and audio.

[LICENSE](LICENSE) defines contribution terms. The engine and independent tools use MIT. UI sources in `src/slint.rs` and `src/ui/` and the combined Slint application use [GPL-3.0-only](LICENSE-GPL-3.0.txt). For borrowed work identify version, license and source. Check the [distribution terms](docs/licensing.md) before the first release.
