# Unattended Tumlo sync implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Publish a verified linear upstream rebase without a PR, escalating failures only.

**Architecture:** The personal Codex Cloud schedule prepares Git objects. A trusted helper verifies GitHub CI and publishes. Only unprivileged runners execute candidate builds and tests.

**Tech Stack:** Python standard library, Git, GitHub CLI, existing Actions CI.

**Spec:** [Approved design](../specs/2026-12-30-upstream-sync-design.md)

## Global constraints

Sunday 09:17 America/Los_Angeles. Only write to elav000/tumlo. Never change main protection, use new secrets, run candidate scripts with owner access, merge, or publish incomplete checks. Two repair rounds maximum, 90 minutes maximum CI wait. Keep the rehearsal until the protected trial and schedule are verified.

## Execution record

- [x] Candidate CI and forced scope implemented. All 28 policy tests and actionlint passed.
- [x] Guarded controller implemented. All 18 local sync tests passed, including protected-target simulation and stale leases. Both Cargo suites, Clippy, formatting, packaging, policy, rustdoc and site build passed locally.
- [x] Independent review completed. Added the ninth required job (docs), exact operational text, ordered replay metadata and live owner-rule checks. The candidate nonce prevents old CI runs being reused.
- [x] Verified a dedicated GitHub trial rule on `probe/sync-protected-target`. The original main rule remains in place.
- [x] Scheduled Cloud trial 52848063233 replaced the protected target, preserved recovery and cleaned its lock. Removed the two disposable refs and trial rule. Only the identical-tree trial used Linux-only validation.
- [x] Enabled production with all nine jobs required and scoped standing authorization.
- [x] Confirmed the recurring Sunday 09:17 Pacific Cloud task and retired the GitHub timer. Manual rehearsal remains available.

## Review focus

- Stale Cloud checkout: fetch both live tips before deciding.
- Candidate changes automation: refuse before any candidate push.
- Green but incomplete or unrelated CI: reject even on docs-only changes.
- Concurrent updates: never clobber a changed ref.
- Cleanup failure: distinguish already-published from not published.

### Task 1: Candidate CI

**Files:** `.github/workflows/ci.yml`, `.github/scripts/ci-scope.py`, `.github/scripts/test-policy-checks.py`.

**Interface:** `scope(event, paths, labels, ref='') -> (bool, list[str])`; `GITHUB_REF` supplies ref. Candidate branch `sync-candidate/<fork-sha>-<upstream-sha>-<attempt>` pins the settings comparison base.

- [ ] Add `test_candidate_scope`: `self.assertEqual(ci_scope.scope('push', ['README.md'], set(), 'refs/heads/sync-candidate/test'), (True, ci_scope.EVERYTHING))`. Assert ordinary docs pushes keep Linux-only scope.
- [ ] Run `python3 .github/scripts/test-policy-checks.py` and confirm the new ref argument fails.
- [ ] Include candidate pushes, force full scope, validate branch format, fetch and check settings against the recorded base. Disable persisted checkout credentials on candidate jobs, keep permissions read-only and secrets unavailable. Require Linux all-feature output to include passing provider queue, mini-player, sidebar artwork and headless rendering tests. Retain the existing platform matrix, packaging, lint and Nix jobs.
- [ ] Repeat policy tests and run `actionlint .github/workflows/ci.yml`; require success. Commit only these three files.

### Task 2: Guarded Git and CI operations

**Files:** Create `.github/scripts/upstream_sync.py` and `.github/scripts/test-upstream-sync.py`; run the latter from the CI policy job.

**Interface:** `prepare`, `submit`, `publish` CLI commands share a run record outside the worktree containing target, fork, upstream, attempt, candidate and start time. `verify_ci(run, jobs, branch, sha)` raises on mismatches. Fixed remote URLs; no caller-supplied production destination. Load trusted code from the fetched fork tip, never the candidate.

- [ ] Build local bare-repository tests: `test_stale_checkout` asserts fetched base wins; `test_current` asserts no ref creation; `test_controls` and `test_merge` assert rejection before push. Mock GitHub run responses: `test_ci_identity` and `test_missing_job` reject wrong repo, workflow, branch, SHA, event, timeout, duplicate, cancelled, skipped or missing jobs. Test moved tips, recovery collision, attempt limits and cleanup after success.
- [ ] Run `python3 .github/scripts/test-upstream-sync.py`; confirm missing helper failure.
- [ ] Fetch full histories in fresh isolated storage, reject ambiguous ancestry and duplicate active candidates. Capture original tips before rebase; keep conflict resolution with Codex. Validate linearity, recorded baseline, protected paths and live refs before create-only candidate push. Limit repair retries and invalidate old CI.
- [ ] Require exactly one completed successful `ci.yml` push run for the candidate. Require `policy`, `scope`, `quality`, `Nix package` and `test (<os>)` for all four named systems. Verify job conclusions and SHA, not just workflow status.
- [ ] Recheck tips and create a unique create-only remote recovery branch. Publish exactly the tested commit using an exact target lease. Verify published SHA and live upstream comparison. Lease-delete only unchanged owned candidate refs. Preserve evidence and report publication state on error.
- [ ] Run both Python suites, actionlint and contribution checks. Require passing positive and negative tests, including real Git non-fast-forward replacement and stale-lease refusal against local remotes. Commit helper, tests and CI wiring.

### Task 3: Trial and activation

**Files:** `docs/_reference/upstream-sync.md`, `AGENTS.md`, `ROADMAP.md`, `.github/workflows/upstream-sync.yml`.

**Interface:** One-time trial prompt, then weekly prompt using Task 2 commands. Trial mode permits only a dedicated disposable target under an exact temporary owner-only rule. Production disabled until trial and schedule confirmation.

- [ ] Document isolation, conflict handling, repair limits, recovery and both prompts. Test target separation: `test_trial_cannot_publish_main` must reject main even if the run record is edited. Verify the negative case before adding the trial guard, then rerun the suite.
- [ ] Publish reviewed tooling to the fork after contribution checks. Use a synthetic divergent test history without workflow changes. Verify the separate temporary ruleset, run the scheduled Cloud trial, inspect all nine CI jobs, non-fast-forward push, recovery and cleanup. Confirm main unchanged. Stop on any permission prompt or missing evidence; never substitute a local owner push for Cloud proof.
- [ ] After verified success, remove only the trial rule and refs. Record narrow standing authorization in `AGENTS.md`, update roadmap and sync reference, and confirm the owner enabled the weekly task. Only then remove the old timer, retaining manual dispatch. Verify YAML, tests, clean status and remote refs; commit rollout changes by path.
