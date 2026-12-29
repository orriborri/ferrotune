# Ferrotune

A self-hosted music server. This glossary covers the podcast support built on
top of the music library.

## Podcasts

**Feed**:
A podcast's RSS source, identified by its URL. One Feed exists per URL on a server, however many users follow it. When a Feed moves to a new URL it keeps its Subscriptions and Episodes; if the new URL is already another Feed, the two become one, and a user subscribed to both keeps one Subscription with the more generous Retention and the labels of both. A Feed is checked for new Episodes hourly, or when a subscriber asks. A Feed's URL is shown only to its subscribers, since private feeds carry a personal token in it.
_Avoid_: Podcast (when meaning the source), channel

**Podcast Directory**:
A searchable catalogue of Feeds outside the server: Podcast Index when the caller has a key of their own, Apple Podcasts otherwise.
_Avoid_: Catalog, provider

**Show Link**:
A web address a user pastes to subscribe, resolved to a Feed: an RSS URL, an Apple Podcasts page or a Yle Areena page.
_Avoid_: Share link

**Subscription**:
One user's choice to follow a Feed. Each user has their own Subscriptions. Unsubscribing Discards all of that user's Episodes of the Feed and affects no one else. Any user with access to the Podcast Library may subscribe.
_Avoid_: Follow, feed (when meaning the user's choice)

**Paused**:
A Subscription that keeps its Episodes but no longer gets new ones. The alternative to unsubscribing for a user who wants to keep what they have.
_Avoid_: Archived, inactive

**Subscription Label**:
A name a user gives their own Subscriptions to group shows, such as "news". Smart playlists can select Episodes by it.
_Avoid_: Tag (that means audio file tags), category

**Orphaned Feed**:
A Feed with no Subscription that is not Paused. It is no longer checked for new Episodes; the Episodes already downloaded stay for the users who Paused.

**Episode**:
One audio item a Feed publishes, whether or not it is on the server. It stays known after the Feed stops listing it. Identified by the Feed's ID for the item, or its audio URL when the Feed gives none; a replaced audio file under the same ID is the same Episode.
_Avoid_: Track, item

**Downloaded Episode**:
An Episode stored as a Song in the Podcast Library. Its title, show, author and artwork come from the Feed, not from the audio file. Its file is deleted once no subscriber, Paused or not, Wants it. Any subscriber can download an Episode again, which lifts only their own Discard.

**Wanted**:
An Episode a subscriber has not Discarded that is within their Retention, Started by them, or downloaded by them one by one.
_Avoid_: Kept, needed

**Show Notes**:
The text a Feed publishes with an Episode, often naming hosts and guests. Searchable within a user's own Subscriptions.
_Avoid_: Description, summary

**Podcast Library**:
The one music folder on a server that holds Downloaded Episodes, chosen by an admin; podcasts are off until one is chosen. Each user sees only the Episodes of their own Subscriptions in it. Its Songs stay out of music-wide features such as shuffle, scrobbling and listening stats, and out of smart playlists unless a rule names the Podcast Library or a Feed.
_Avoid_: Podcast folder

### Retention

**Retention**:
How many of a Feed's Episodes a Subscription wants kept: Archive or Rolling. It decides which Episodes the user sees as downloaded; the server keeps a file as long as any Subscription's Retention wants it. Others' Episodes outside a user's Retention appear to them as not downloaded, and fetching one is instant.

**Archive**:
Retention that keeps every Episode published since that user subscribed, plus their Backlog.
_Avoid_: Keep all

**Rolling**:
Retention that keeps the newest N of the Episodes Archive would keep (published since subscribing, plus the Backlog) and deletes older ones, except an Episode some subscriber has Started, which waits until they Play or Discard it.
_Avoid_: Latest, auto-delete

**Backlog**:
The Episodes published before subscribing that a Subscription keeps: the newest N, or All, counted for that user whatever others already have. Set when subscribing, and the user can change it later to pull older Episodes in. Older Episodes can still be downloaded one by one.

### Listening

**Started**:
An Episode a user has a saved position in but has not Played.

**Played**:
An Episode a user has listened to within its last 30 seconds, or marked as played. Playing does not Discard it.
_Avoid_: Finished, listened

**Discarded**:
An Episode a user no longer wants. It is hidden from that user and leaves their offline downloads; it is no longer Wanted by them.
_Avoid_: Deleted, removed

**New Episode**:
An Episode of one of the user's Subscriptions, published in the last 30 days, that the user has not Played or Discarded. It need not be Downloaded. The Android app lists New Episodes across all shows above the show grid.
_Avoid_: Unplayed, inbox
