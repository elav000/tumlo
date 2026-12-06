# Provider stream quality implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** The footer's audio-format badge and tooltip describe the active provider's actual stream, never another provider's cached stream.

**Architecture:** Add a shared stream presentation beside the existing playback presentations in `src/provider.rs`. Adapt Soloist's reported details for Spotify, and publish Jellyfin's probed decoder details through its transport snapshot. The footer consumes only that presentation. Hide the badge until the active stream's details are known.

**Tech Stack:** Existing Rust, egui, Symphonia and provider/transport code. No new dependencies or settings.

**Spec:** The user's request in this conversation: move the footer quality indicator into the provider layer and correct its Jellyfin behavior. Preserve the badge's position, responsive hiding and existing Spotify details. Jellyfin must describe the opened stream, including offline MP3 copies, rather than assume the catalog's original format.

## Global constraints

- Work on `main`, one focused commit; preserve other providers' behavior.
- No network or disk waits on the UI thread.
- Keep provider, account and track ownership explicit; discard stale stream details on a track transition.
- Unknown codec, bitrate or bit depth must not become a fabricated quality claim.
- Preserve current themes and responsive layout. No redesign or new setting.

## Review focus

- A URI-less Soloist report must never appear during Jellyfin playback.
- Browsing Spotify while Jellyfin plays must keep Jellyfin's badge, and conversely.
- An offline MP3 copy of a lossless original must show MP3.
- Starting, switching, stopping or failing a track must not retain the preceding track's badge.
- Missing bitrate or bit depth must omit that field while preserving known details.

## Task 1: Provider-owned stream details and footer

**Files:**
- Modify `src/provider.rs`: common stream presentation and active-owner adapter.
- Modify `src/media/decode.rs`: expose probed codec, sample rate, bit depth and known bitrate information.
- Modify `src/jellyfin/transport.rs`: publish decoder details for the current transport epoch and clear them on transitions.
- Modify `src/ui/player_bar.rs`: render the shared presentation instead of calling Soloist directly.
- Test `src/demo.rs`, nearby provider/transport/decoder tests: ownership, transitions, actual downloaded format and missing details.
- Update `README.md` and the relevant existing reference documentation for the displayed information.

**Interfaces:** A shared stream presentation carries a compact label, lossless status and optional factual tooltip fields. Provider adapters own all provider-specific interpretation; the UI owns localized text and drawing. Jellyfin snapshots retain details only for the current source/account/item and transport epoch.

- [x] Write and run a regression reproducing the URI-less Soloist badge leaking onto Jellyfin playback; confirm it fails before implementation.
- [x] Add the shared presentation, Spotify adapter and decoder-derived Jellyfin details. Preserve existing Soloist tooltip semantics without applying Spotify quality tiers or normalization to Jellyfin.
- [x] Add focused tests for all review-focus conditions, using real decoder fixtures and existing deterministic demo helpers.
- [x] Route the footer through the common presentation and run focused tests.
- [x] Update documentation and inspect matching demo captures in light/dark themes at narrow/normal sizes. Keep captures outside Git.
- [x] Run the full checks listed in `CONTRIBUTING.md`, then commit the focused change on `main`. Report actual platform coverage.
