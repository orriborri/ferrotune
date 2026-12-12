# Episodes are Songs in a Podcast Library

Podcast Episodes are downloaded as audio files into a dedicated Podcast Library (a music folder) and indexed as ordinary Songs, instead of being a separate Episode model with their own tables, API and client views. This reuses scanning, streaming, offline downloads, cover art and both clients' players for free, which keeps the feature small enough to maintain alongside a fast-moving music server. The cost is that every music-wide feature (shuffle, random, smart playlists, scrobbling, listening stats, duplicates) has to leave Podcast Library Songs out explicitly, and podcast-only behaviour (resume position, Played state) is added beside the Song rather than in an Episode type.

## Considered Options

- **Separate Episode entity**: cleanest model, but duplicates streaming, downloads and player integration in the server, the web client and the native Android client.
- **Episodes as plain Songs in any folder** (the first prototype): no exclusions, so podcasts leak into shuffle and Last.fm.
