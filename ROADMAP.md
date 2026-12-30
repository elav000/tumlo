# Tumlo roadmap

Tumlo supports Spotify and Jellyfin. Use either catalog on its own or browse
**All providers** in Home, Search and Library. The local queue can mix sources.
Jellyfin also supports offline downloads and remote playback controls.

## Next steps

- **Upstream sync:** Verify the [scheduled Codex Cloud trial](docs/_reference/upstream-sync.md#trial)
  on a disposable protected branch. Confirm the weekly schedule and switch
  from rehearsal to automatic publication only after the trial succeeds.
- **Offline playback:** Check transcoding and interrupted downloads across
  Jellyfin versions. Restart Tumlo with networking disabled and verify playback
  and artwork. Store artwork with downloads only if the shared cache falls short.

## Open questions

- **macOS audio routes:** Can AirPlay and multi-room destinations appear beside
  CoreAudio devices for local playback? Test latency and disappearing routes on
  hardware. Leave remote device selection to the playback provider.
- **Streaming stalls:** Measure when Jellyfin sends the first useful bytes of an
  HTTP range. Only consider decoding partial ranges if that would reduce stalls
  without compromising response validation or memory limits.
- **Other providers:** Plex is a possible future adapter, not a committed feature.

## Provider rules

- Share views and controls. Providers supply data, destinations and supported
  actions. In **All providers**, load each source independently and keep results
  tied to the exact server and account, even when two items look identical.
- Browsing does not transfer playback. The playing item owns the controls,
  device picker, links and stream details. Switching Jellyfin accounts stops
  the previous account’s transport and clears its queue.
- Keep manual queue entries distinct, including duplicates. Preserve their
  `ProviderStamp` across restarts without saving credentials. Report and skip
  unavailable sources rather than silently choosing another account.
- Manual entries play before one provider’s **Next up** list. Resume that
  context after the detour. Providers handle playback and exclusive output
  handoff. Spotify Connect remote queues stay Spotify-only.
- Keep completed downloads separate from the evictable streaming cache.
  **Offline** uses only the selected account’s saved audio.

See the [architecture diagram](docs/assets/images/provider-architecture.svg),
[queue rules](docs/_reference/queue.md) and [connection and storage reference](docs/_reference/how-it-connects.md).
For history, see [completed milestones](docs/_reference/completed-milestones.md)
and the [original fork notes](docs/_reference/jellyfin-fork.md).
