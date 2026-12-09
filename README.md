# Tumlo

Tumlo is a fork of [Spotifast](https://github.com/crmne/spotifast). For the
original project's overview, features, and setup instructions, see the
[Spotifast README](https://github.com/crmne/spotifast#readme).

This fork adds Jellyfin as a provider alongside Spotify. When Tumlo reopens in
**All providers**, it shows the combined catalog while your saved accounts and
configured Spotify player prepare in the background. Play resumes your saved
Spotify track once Soloist is ready. When Tumlo reopens in Jellyfin alone,
Soloist stays idle until you switch to Spotify or a restored Spotify queue or
playback context needs it. Jellyfin identifies the client as Tumlo, and macOS
saves Spotify and Jellyfin credentials under `me.lavenderfarms.tumlo`.

Jellyfin music libraries load more albums as you scroll. Search shows browsable
albums or music libraries until you type a query.
Artist pages preview biographies with **See more** for longer descriptions.
Jellyfin detail pages show the server icon and nickname.

See the [roadmap](ROADMAP.md) for the current status.

In Jellyfin, use a track, album, or playlist menu to download original audio or
ask the server for MP3 at up to 320 kbps. Click the stop square inside the
progress ring to cancel a transfer. Choose **Offline** from the source picker
to browse or search saved Jellyfin albums, playlists, artists, and songs in
Library and play them without a connection. Use **Remove download** in an
album’s menu to clear its local copies together. **Remove all downloads** on
Offline’s Home page clears saved audio for the active Jellyfin account.
Ordinary Jellyfin playback also uses a completed local copy when available.

Tumlo does not publish binary releases. Update checks and automatic updates are
disabled, including for saved preferences from older builds. To refresh a local
macOS install, quit Tumlo and run `packaging/macos/install-local.sh`. About links
to this fork and its written release notes.

The player bar's format badge follows the provider playing the song. Jellyfin
reports the opened audio's codec, bit depth and sample rate, including offline
copies. A bitrate prefixed with `~` is an average estimated from file size.
Unknown details stay hidden; Spotify Soloist keeps its own reported details.
