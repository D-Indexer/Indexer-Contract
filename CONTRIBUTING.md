# Contributing to this repository

Thanks for taking the time to contribute! This document covers the workflow we expect for every change, with a focus on keeping `main` green.

## Getting started

1. Fork the repository and create a topic branch from `main`.
2. Make your change, keeping it focused. Small, reviewable PRs merge faster and break less.
3. Run the local checks before pushing:

   ```sh
   make check
   ```

   This runs formatting, clippy, the test suite, the wasm build, the script checks and the interface snapshot check — the same set of checks CI enforces.

4. Open a pull request against `main` and fill in the template.

## Merge policy

`main` must always parse, build and pass its tests. A PR that is green on its own can still break `main` when it is combined with other PRs that merged in the meantime, so we enforce the following rules.

### Never merge on a red or stale base

- **Red base:** if `main` is currently failing, do not merge into it. Wait for the failure to be fixed (the `main-canary` workflow tracks this in a `main-broken` issue) or help fix it.
- **Stale base:** if your branch is behind `main`, it has not been tested against the code it will actually merge into. Bring it up to date before merging.

### Use the merge queue

`main` is protected by a **merge queue**. When you add a PR to the queue, GitHub builds a temporary branch containing `main` plus every PR queued ahead of you, and runs the required checks against that combination. The PR merges only if those checks pass.

- Add your PR to the queue with **Merge when ready** once it has been approved and its own checks are green.
- If the queue run fails, the PR is removed from the queue and you are notified. Rebase or merge `main` into your branch, fix the failure, and re-add it.
- Do not bypass the queue. Direct pushes to `main` are disabled.

### When there is no queue (forks, mirrors, local testing)

If you are working somewhere the merge queue is not available, use the **Update branch** button on the PR (or merge `main` into your branch locally) and wait for CI to run again on the updated branch before merging. Never merge a PR whose checks ran against an older `main`.

### Required checks

The following checks are required before a PR can enter the queue or merge:

- `fmt`
- `clippy`
- `test`
- the wasm build
- `script-check`
- the interface snapshot check

These are configured as a repository ruleset, exported to [`.github/rulesets/main.json`](.github/rulesets/main.json) so the configuration is reviewable in PRs. Changes to the ruleset go through the same review process as code.

## Shared files and CODEOWNERS

A few files are hot spots for conflicts because every feature branch tends to touch them:

- `src/errors.rs` (the `ContractError` enum)
- `src/types.rs` (the `DataKey` enum and shared types)
- `Cargo.toml` (the workspace manifest)

Changes to these files require review from a maintainer, as configured in [`.github/CODEOWNERS`](.github/CODEOWNERS). When adding a variant to a shared enum, keep the diff minimal and avoid reordering existing variants — that keeps merge conflicts small and easy to resolve.

## Keeping `main` healthy

The [`main-canary`](.github/workflows/main-canary.yml) workflow runs on every push to `main`. If it fails, it opens (or updates) a `main-broken` issue and labels open PRs as blocked. If you see that issue, please help fix `main` before merging anything else — a broken `main` blocks everyone.

When the canary passes again, the issue is closed automatically.

## Pull request checklist

- [ ] `make check` passes locally.
- [ ] The PR is rebased on (or has merged) the latest `main`.
- [ ] Public functions, events and errors are documented in `README.md` and `docs/EVENTS.md` where relevant.
- [ ] New behaviour is covered by tests.
- [ ] The PR is added to the merge queue rather than merged directly.

## Reporting issues

Use the issue templates. For security issues, please follow the process in `SECURITY.md` rather than opening a public issue.