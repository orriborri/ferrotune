# Downloaded Episodes play as Songs in a Podcast Library

Podcast Episodes are downloaded as audio files into a dedicated Podcast Library (a music folder) and indexed as ordinary Songs, instead of getting their own streaming, download and player paths. This reuses scanning, streaming, offline downloads, cover art and both clients' players for free, which keeps the feature small enough to maintain alongside a fast-moving music server.

A small Episode record still exists per Feed item, downloaded or not: it carries the Feed's metadata (Show Notes, dates) and per-user state (Played, Discarded, resume position), and points at its Song once downloaded. It is not a second playable type: clients play the Song.

The costs:

- Every music-wide feature (shuffle, random, smart playlists, scrobbling, listening stats, duplicates) has to leave Podcast Library Songs out explicitly.
- A Podcast Library Song takes its title, album (show), artist (show author) and artwork from the Feed, not from the file's tags, which are often junk.
- Folder access is not enough for visibility: a user sees only the Podcast Library Songs of Feeds they subscribe to, so private feeds and other users' shows stay hidden.

## Considered Options

- **Separate Episode entity with its own playback**: cleanest model, but duplicates streaming, downloads and player integration in the server, the web client and the native Android client.
- **Episodes as plain Songs in any folder** (the first prototype): no exclusions, so podcasts leak into shuffle and Last.fm; no record of Episodes that are not downloaded.
- **Only Downloaded Episodes exist**: no Episode record, but then older Episodes cannot be browsed or fetched one by one.
