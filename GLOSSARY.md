# Ferrotune

A self-hosted music server. This glossary covers the podcast support built on
top of the music library.

## Podcasts

**Feed**:
A podcast's RSS source, identified by its URL. One Feed exists per URL on a server, however many users follow it.
_Avoid_: Podcast (when meaning the source), channel

**Podcast Directory**:
A searchable catalogue of Feeds outside the server: Podcast Index when configured, Apple Podcasts otherwise.
_Avoid_: Catalog, provider

**Show Link**:
A web address a user pastes to subscribe, resolved to a Feed: an RSS URL, an Apple Podcasts page or a Yle Areena page.
_Avoid_: Share link

**Subscription**:
One user's choice to follow a Feed. Each user has their own Subscriptions; unsubscribing affects only that user.
_Avoid_: Follow, feed (when meaning the user's choice)

**Subscription Label**:
A name a user gives their own Subscriptions to group shows, such as "news". Smart playlists can select Episodes by it.
_Avoid_: Tag (that means audio file tags), category

**Orphaned Feed**:
A Feed nobody subscribes to anymore. It is no longer checked for new Episodes, and the Episodes already downloaded are kept.

**Episode**:
One audio item a Feed publishes, whether or not it is on the server.
_Avoid_: Track, item

**Downloaded Episode**:
An Episode stored as a Song in the Podcast Library. Any subscriber can download an Episode again, which lifts only their own Discard.

**Show Notes**:
The text a Feed publishes with an Episode, often naming hosts and guests. Searchable within a user's own Subscriptions.
_Avoid_: Description, summary

**Podcast Library**:
The one music folder on a server that holds Downloaded Episodes. Its Songs stay out of music-wide features such as shuffle, scrobbling and listening stats, and out of smart playlists unless a rule names the Podcast Library or a Feed.
_Avoid_: Podcast folder

### Retention

**Retention**:
How many of a Feed's Episodes a Subscription wants kept: Archive or Rolling. A Feed keeps Episodes for its most generous Subscription.

**Archive**:
Retention that keeps every Episode downloaded from the moment of subscribing.
_Avoid_: Keep all

**Rolling**:
Retention that keeps only the newest N Episodes and deletes older ones.
_Avoid_: Latest, auto-delete

**Backlog**:
The Episodes downloaded when a Subscription is created: the newest N, or All. Older Episodes can still be downloaded one by one.

### Listening

**Started**:
An Episode a user has a saved position in but has not Played.

**Played**:
An Episode a user has listened to within its last 30 seconds, or marked as played.
_Avoid_: Finished, listened

**Discarded**:
An Episode a user no longer wants. It is hidden from that user, and deleted once every subscriber of its Feed has Discarded it.
_Avoid_: Deleted, removed
