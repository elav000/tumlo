# Tumlo

Tumlo is a fork of [Spotifast](https://github.com/crmne/spotifast). For the
original project's overview, features, and setup instructions, see the
[Spotifast README](https://github.com/crmne/spotifast#readme).

This fork adds Jellyfin as a provider alongside Spotify. When Tumlo reopens in
**All providers**, it shows the combined catalog while your saved accounts and
configured Spotify player prepare in the background. Play resumes your saved
Spotify track once Soloist is ready. Jellyfin identifies the client as Tumlo,
and macOS saves Spotify and Jellyfin credentials under `me.lavenderfarms.tumlo`.
See the [roadmap](ROADMAP.md) for the current status.

In Jellyfin, use a track, album, or playlist menu to download original audio or
ask the server for MP3 at up to 320 kbps. Click the stop square inside the
progress ring to cancel a transfer. Open **Downloads** in the Jellyfin
sidebar to browse saved albums and playlists, or play and remove saved tracks
with the server offline. Use **Remove download** in an album’s menu to clear
its local copies together. **Remove all downloads** in the Downloads view
clears saved audio for the selected Jellyfin account.
Jellyfin playback uses a completed local copy when available.
