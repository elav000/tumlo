---
title: Fork upstream sync
description: Keep the Jellyfin fork current with upstream while preserving clear GitHub ahead/behind counts.
---

The Jellyfin fork's `main` is based on upstream
`crmne/spotifast:main` at `2463f0208de7d80ff35203d95e1f795bebedb42a`.
Fork-only commits are rebased on that upstream ancestry, keeping GitHub's
ahead/behind count meaningful while preserving a linear history. The recovery
ref for the 2026-12-30 UTC sync is
`recovery/pre-upstream-2026-12-30-3879670`. Earlier recovery refs are
`recovery/pre-upstream-2026-12-12-8a8a6a2`,
`recovery/pre-upstream-2026-12-03-6c11319`,
`recovery/pre-upstream-2026-11-22-7ed7fba1`,
`recovery/pre-upstream-2026-11-10-d0fefafc`,
`recovery/pre-upstream-2026-11-04-45a0f74`,
`recovery/pre-upstream-2026-10-28-837c52d`,
`recovery/pre-upstream-2026-10-25-e9ec4f4`,
`recovery/pre-upstream-2026-10-17-b56cd28`, and
`recovery/pre-upstream-rebase-2026-10-18-b977bb4`.

For each future update, fetch upstream and rebase the fork-only commits onto its
new `main`. Do not merge upstream or push to it. This rewrites published commits
on `elav000/tumlo`; do it only with explicit maintainer approval, create a
recovery ref first, and push to the fork using an exact `--force-with-lease`
guard. Aim to do this integration about once a week while fork work is active,
then let CI finish as the final sync check. Update this page to the new upstream
baseline after the rebase. Keep the fork's commits linear and verify the
ahead/behind count against upstream.

Resolve overlaps by preserving shared provider presentations and source-bound
actions. In particular, upstream queue surfaces must consume `playback_queue()`;
Spotify occurrence-aware rows must retain their position metadata, while
provider rows retain their explicit current/playing/loading state. Keep shared
encoded-media caching, output ownership and the fork update channel intact.

Run the contribution checks, provider queue/mini-player regressions and visual
smoke tests. The Nix package reads the combined lockfile directly, so dependency
updates need no separate vendor hash. Verify `nix build .#default` locally or in
CI. Install a verified Mac milestone without interrupting a running app.

## Weekly rehearsal

The **Upstream sync rehearsal** workflow runs on Sundays at 9:17 a.m.
Pacific. It can also run on demand from the fork's Actions tab. The run
summary records both commit SHAs and the ahead/behind counts. When the fork is
current, the run ends after the comparison.

When upstream has advanced, the workflow rebases a disposable checkout. A
stopped rebase reports the unmerged paths in the summary and the stopped commit
in the job log. A clean rebase runs formatting and the Linux test suites at the
candidate SHA. The resulting `tumlo-upstream-candidate` artifact contains a Git
bundle based on the recorded Tumlo SHA and is available for seven days.

In a checkout that has the recorded Tumlo commit, run `git bundle verify`
on the downloaded bundle, then `git fetch <bundle> refs/heads/tumlo-upstream-candidate`
to fetch the tested commit for inspection. Review the incoming changes and use
the full sync procedure above for final verification and approval. The Actions
run summary is the delivery location for rehearsal results.
