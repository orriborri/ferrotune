# Downloaded Episodes play as Songs in a Podcast Library

Podcast Episodes are downloaded as audio files into a dedicated Podcast Library (a music folder) and indexed as ordinary Songs, instead of getting their own streaming, download and player paths. This reuses scanning, streaming, offline downloads, cover art and both clients' players for free, which keeps the feature small enough to maintain alongside a fast-moving music server.

A small Episode record still exists per Feed item, downloaded or not: it carries the Feed's metadata (Show Notes, dates) and per-user state (Played, Discarded, resume position), and points at its Song once downloaded. It is not a second playable type: clients play the Song.

The costs:

- Every music-wide feature (shuffle, random, smart playlists, scrobbling, listening stats, duplicates) and every music view (artists, albums, genres, folders, starred, search) has to leave Podcast Library Songs out explicitly.
- A Podcast Library Song takes its title, album (show), artist (show author) and artwork from the Feed, not from the file's tags, which are often junk.
- Folder access is not enough for visibility: a user reaches only the Podcast Library Songs of Feeds they subscribe to (by id, in queues and in playlists), so private feeds and other users' shows stay hidden.

## Amended 2026-12-22: podcasts never appear in music views

Originally a user who Wanted an Episode also saw its show as an album, its author as an artist, and its Episodes in music search. That mixed two libraries in one set of lists, so a Podcast Library Song is now left out of every music view for everyone: artists, albums, genres, the folder tree, starred, music search, and the artist and album pages of a show (which read as not found). Episodes are reached through the Podcasts section, which starts its queue from explicit song ids. A Song reached by id (stream, cover art, waveform, queue, playlist entry) still follows the Wanted rule above.

## Considered Options

- **Separate Episode entity with its own playback**: cleanest model, but duplicates streaming, downloads and player integration in the server, the web client and the native Android client.
- **Episodes as plain Songs in any folder** (the first prototype): no exclusions, so podcasts leak into shuffle and Last.fm; no record of Episodes that are not downloaded.
- **Only Downloaded Episodes exist**: no Episode record, but then older Episodes cannot be browsed or fetched one by one.
