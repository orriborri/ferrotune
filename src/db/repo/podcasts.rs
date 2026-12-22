//! Podcast feeds, their episodes, subscriptions and per-user episode state.

use std::collections::HashMap;

use chrono::Utc;
use sea_orm::sea_query::{Expr, NullOrdering, OnConflict};
use sea_orm::{
    ActiveModelTrait,
    ActiveValue::{NotSet, Set},
    ColumnTrait, ConnectionTrait, EntityTrait, IntoActiveModel, JoinType, Order, QueryFilter,
    QueryOrder, QuerySelect, QueryTrait, RelationTrait, TransactionTrait,
};

use crate::db::entity;
use crate::db::Database;
use crate::error::{Error, Result};
use crate::podcasts::{Episode, Feed};

pub use entity::podcast_episode_user_states::Model as EpisodeUserState;
pub use entity::podcast_episodes::Model as PodcastEpisode;
pub use entity::podcast_feeds::Model as PodcastFeed;
pub use entity::podcast_subscriptions::Model as PodcastSubscription;

use entity::podcast_feeds;

/// Feeds with at least one unpaused Subscription: the ones the poller checks.
pub async fn list_checked_feed_ids(database: &Database) -> Result<Vec<i64>> {
    use entity::podcast_subscriptions::{Column, Entity};

    Ok(Entity::find()
        .select_only()
        .column(Column::FeedId)
        .filter(Column::Paused.eq(false))
        .distinct()
        .order_by_asc(Column::FeedId)
        .into_tuple::<i64>()
        .all(database.conn())
        .await?)
}

pub async fn find_feed_by_url(database: &Database, url: &str) -> Result<Option<PodcastFeed>> {
    Ok(podcast_feeds::Entity::find()
        .filter(podcast_feeds::Column::Url.eq(url))
        .one(database.conn())
        .await?)
}

/// Creates the feed for `url`, or refreshes the metadata of the existing one.
/// Leaves the check status alone; see `record_check`.
pub async fn upsert_feed_metadata(
    database: &Database,
    url: &str,
    feed: &Feed,
) -> Result<PodcastFeed> {
    let model = podcast_feeds::ActiveModel {
        url: Set(url.to_string()),
        title: Set(Some(feed.title.clone())),
        author: Set(feed.author.clone()),
        description: Set(feed.description.clone()),
        categories: Set(Some(
            serde_json::to_string(&feed.categories).map_err(|e| Error::Database(e.to_string()))?,
        )),
        artwork_url: Set(feed.artwork.clone()),
        website: Set(feed.website.clone()),
        language: Set(feed.language.clone()),
        ..Default::default()
    };
    podcast_feeds::Entity::insert(model)
        .on_conflict(
            OnConflict::column(podcast_feeds::Column::Url)
                .update_columns([
                    podcast_feeds::Column::Title,
                    podcast_feeds::Column::Author,
                    podcast_feeds::Column::Description,
                    podcast_feeds::Column::Categories,
                    podcast_feeds::Column::ArtworkUrl,
                    podcast_feeds::Column::Website,
                    podcast_feeds::Column::Language,
                ])
                .to_owned(),
        )
        .exec_without_returning(database.conn())
        .await?;
    // Read back by URL: without sea-orm's `sqlite-use-returning-for-3_35`
    // feature, SQLite reads `last_insert_rowid`, which an upsert that updates
    // never sets.
    find_feed_by_url(database, url)
        .await?
        .ok_or_else(|| Error::Database(format!("feed {url} missing after upsert")))
}

/// Records a failure without touching `last_checked_at` or the previous outcome.
pub async fn record_error(database: &Database, id: i64, error: &str) -> Result<()> {
    podcast_feeds::ActiveModel {
        id: Set(id),
        last_error: Set(Some(error.to_string())),
        ..Default::default()
    }
    .update(database.conn())
    .await?;
    Ok(())
}

/// Records the outcome of a check: the time, and the error if it failed.
pub async fn record_check(database: &Database, id: i64, error: Option<&str>) -> Result<()> {
    podcast_feeds::ActiveModel {
        id: Set(id),
        last_checked_at: Set(Some(Utc::now().fixed_offset())),
        last_error: Set(error.map(str::to_string)),
        ..Default::default()
    }
    .update(database.conn())
    .await?;
    Ok(())
}

pub async fn find_feed_by_id(database: &Database, id: i64) -> Result<Option<PodcastFeed>> {
    Ok(podcast_feeds::Entity::find_by_id(id)
        .one(database.conn())
        .await?)
}

pub async fn rename_feed(database: &Database, id: i64, url: &str) -> Result<()> {
    podcast_feeds::ActiveModel {
        id: Set(id),
        url: Set(url.to_string()),
        ..Default::default()
    }
    .update(database.conn())
    .await?;
    Ok(())
}

/// Adds new episodes by (feed, guid) and refreshes the metadata of known ones.
/// Never deletes; leaves `song_id` and `first_seen_at` alone.
pub async fn upsert_episodes(
    database: &Database,
    feed_id: i64,
    episodes: &[Episode],
) -> Result<()> {
    use entity::podcast_episodes::{Column, Entity};

    let now = Utc::now().fixed_offset();
    // Chunked to stay under SQLite's bound-parameter limit.
    for chunk in episodes.chunks(100) {
        let models = chunk
            .iter()
            .map(|episode| entity::podcast_episodes::ActiveModel {
                feed_id: Set(feed_id),
                guid: Set(episode.guid.clone()),
                audio_url: Set(episode.audio_url.clone()),
                title: Set(episode.title.clone()),
                show_notes: Set(episode.show_notes.clone()),
                artwork_url: Set(episode.artwork.clone()),
                published_at: Set(episode.published_at),
                duration_seconds: Set(episode.duration_seconds),
                season: Set(episode.season),
                episode_number: Set(episode.episode_number),
                link: Set(episode.link.clone()),
                first_seen_at: Set(now),
                ..Default::default()
            });
        Entity::insert_many(models)
            .on_conflict(
                OnConflict::columns([Column::FeedId, Column::Guid])
                    .update_columns([
                        Column::AudioUrl,
                        Column::Title,
                        Column::ShowNotes,
                        Column::ArtworkUrl,
                        Column::PublishedAt,
                        Column::DurationSeconds,
                        Column::Season,
                        Column::EpisodeNumber,
                        Column::Link,
                    ])
                    .to_owned(),
            )
            .exec(database.conn())
            .await?;
    }
    Ok(())
}

pub async fn list_episodes(database: &Database, feed_id: i64) -> Result<Vec<PodcastEpisode>> {
    use entity::podcast_episodes::{Column, Entity};

    Ok(Entity::find()
        .filter(Column::FeedId.eq(feed_id))
        .order_by_with_nulls(Column::PublishedAt, Order::Desc, NullOrdering::Last)
        .order_by(Column::Id, Order::Desc)
        .all(database.conn())
        .await?)
}

/// Episodes of the user's own Subscriptions whose title or Show Notes contain
/// `query`, ignoring case, except the ones the user has Discarded. Newest first,
/// at most `limit`.
pub async fn search_episodes_for_user(
    database: &Database,
    user_id: i64,
    query: &str,
    limit: u64,
) -> Result<Vec<PodcastEpisode>> {
    use entity::podcast_episodes::{Column, Entity};
    use entity::podcast_subscriptions;
    use sea_orm::sea_query::{Condition, ExprTrait, Func, LikeExpr};

    let pattern = format!(
        "%{}%",
        crate::api::smart_playlists::escape_like_pattern(&query.to_lowercase())
    );
    let subscribed_feeds = podcast_subscriptions::Entity::find()
        .select_only()
        .column(podcast_subscriptions::Column::FeedId)
        .filter(podcast_subscriptions::Column::UserId.eq(user_id))
        .into_query();
    let discarded_episodes = entity::podcast_episode_user_states::Entity::find()
        .select_only()
        .column(entity::podcast_episode_user_states::Column::EpisodeId)
        .filter(entity::podcast_episode_user_states::Column::UserId.eq(user_id))
        .filter(entity::podcast_episode_user_states::Column::Discarded.eq(true))
        .into_query();
    // shortcut: SQLite's lower() folds ASCII only, so non-ASCII titles match case-sensitively there; use a Unicode case fold if that matters.
    let contains = |column: Column| {
        Expr::expr(Func::lower(Expr::col((Entity, column))))
            .like(LikeExpr::new(pattern.clone()).escape('\\'))
    };
    Ok(Entity::find()
        .filter(Column::FeedId.in_subquery(subscribed_feeds))
        .filter(Column::Id.not_in_subquery(discarded_episodes))
        .filter(
            Condition::any()
                .add(contains(Column::Title))
                .add(contains(Column::ShowNotes)),
        )
        .order_by_with_nulls(Column::PublishedAt, Order::Desc, NullOrdering::Last)
        .order_by(Column::Id, Order::Desc)
        .limit(limit)
        .all(database.conn())
        .await?)
}

/// Whether any Episode has a Song, which blocks changing the Podcast Library.
pub async fn any_episode_downloaded(database: &Database) -> Result<bool> {
    use entity::podcast_episodes::{Column, Entity};

    Ok(Entity::find()
        .filter(Column::SongId.is_not_null())
        .one(database.conn())
        .await?
        .is_some())
}

/// A Song's path relative to its music folder, and that folder's id.
pub async fn find_song_location(
    database: &Database,
    song_id: &str,
) -> Result<Option<(String, Option<i64>)>> {
    use entity::songs::{Column, Entity};

    Ok(Entity::find_by_id(song_id.to_string())
        .select_only()
        .columns([Column::FilePath, Column::MusicFolderId])
        .into_tuple::<(String, Option<i64>)>()
        .one(database.conn())
        .await?)
}

/// A Song's duration in seconds; 0 when the file's length is unknown.
pub async fn find_song_duration_seconds(database: &Database, song_id: &str) -> Result<Option<i64>> {
    use entity::songs::{Column, Entity};

    Ok(Entity::find_by_id(song_id.to_string())
        .select_only()
        .column(Column::Duration)
        .into_tuple::<i64>()
        .one(database.conn())
        .await?)
}

pub async fn set_episode_song(
    database: &Database,
    episode_id: i64,
    song_id: Option<&str>,
) -> Result<()> {
    entity::podcast_episodes::ActiveModel {
        id: Set(episode_id),
        song_id: Set(song_id.map(str::to_string)),
        ..Default::default()
    }
    .update(database.conn())
    .await?;
    Ok(())
}

pub async fn find_episode_by_id(database: &Database, id: i64) -> Result<Option<PodcastEpisode>> {
    Ok(entity::podcast_episodes::Entity::find_by_id(id)
        .one(database.conn())
        .await?)
}

/// The Episode whose Song is `song_id`, if it is a Downloaded Episode.
pub async fn find_episode_by_song_id(
    database: &Database,
    song_id: &str,
) -> Result<Option<PodcastEpisode>> {
    use entity::podcast_episodes::{Column, Entity};

    Ok(Entity::find()
        .filter(Column::SongId.eq(song_id))
        .one(database.conn())
        .await?)
}

/// Every user's state on the Episodes of a feed.
pub async fn list_user_states_for_feed(
    database: &Database,
    feed_id: i64,
) -> Result<Vec<EpisodeUserState>> {
    use entity::podcast_episode_user_states::{Entity, Relation};

    Ok(Entity::find()
        .join(JoinType::InnerJoin, Relation::PodcastEpisodes.def())
        .filter(entity::podcast_episodes::Column::FeedId.eq(feed_id))
        .all(database.conn())
        .await?)
}

/// `retention` is `archive` or `rolling`; `backlog_count` of `None` means All.
pub async fn create_subscription(
    database: &Database,
    user_id: i64,
    feed_id: i64,
    retention: &str,
    rolling_count: Option<i64>,
    backlog_count: Option<i64>,
    labels: &[String],
) -> Result<PodcastSubscription> {
    let txn = database.conn().begin().await?;
    let subscription = entity::podcast_subscriptions::ActiveModel {
        user_id: Set(user_id),
        feed_id: Set(feed_id),
        retention: Set(retention.to_string()),
        rolling_count: Set(rolling_count),
        backlog_count: Set(backlog_count),
        paused: Set(false),
        playback_speed: Set(1.0),
        subscribed_at: Set(Utc::now().fixed_offset()),
        ..Default::default()
    }
    .insert(&txn)
    .await?;
    // A new Subscription starts clean: discards left by an earlier one must not hold back its backlog.
    entity::podcast_episode_user_states::Entity::update_many()
        .col_expr(
            entity::podcast_episode_user_states::Column::Discarded,
            Expr::value(false),
        )
        .filter(entity::podcast_episode_user_states::Column::UserId.eq(user_id))
        .filter(
            entity::podcast_episode_user_states::Column::EpisodeId.in_subquery(
                entity::podcast_episodes::Entity::find()
                    .select_only()
                    .column(entity::podcast_episodes::Column::Id)
                    .filter(entity::podcast_episodes::Column::FeedId.eq(feed_id))
                    .into_query(),
            ),
        )
        .exec(&txn)
        .await?;
    replace_labels(&txn, subscription.id, labels).await?;
    txn.commit().await?;
    Ok(subscription)
}

pub async fn find_subscription(
    database: &Database,
    user_id: i64,
    feed_id: i64,
) -> Result<Option<PodcastSubscription>> {
    use entity::podcast_subscriptions::{Column, Entity};

    Ok(Entity::find()
        .filter(Column::UserId.eq(user_id))
        .filter(Column::FeedId.eq(feed_id))
        .one(database.conn())
        .await?)
}

pub async fn list_subscriptions_for_user(
    database: &Database,
    user_id: i64,
) -> Result<Vec<PodcastSubscription>> {
    use entity::podcast_subscriptions::{Column, Entity};

    Ok(Entity::find()
        .filter(Column::UserId.eq(user_id))
        .order_by(Column::Id, Order::Asc)
        .all(database.conn())
        .await?)
}

pub async fn list_subscriptions_for_feed(
    database: &Database,
    feed_id: i64,
) -> Result<Vec<PodcastSubscription>> {
    use entity::podcast_subscriptions::{Column, Entity};

    Ok(Entity::find()
        .filter(Column::FeedId.eq(feed_id))
        .order_by(Column::Id, Order::Asc)
        .all(database.conn())
        .await?)
}

/// Finds a subscription only if it belongs to `user_id`, so other users' ids read as missing.
pub async fn find_subscription_for_user(
    database: &Database,
    user_id: i64,
    id: i64,
) -> Result<Option<PodcastSubscription>> {
    use entity::podcast_subscriptions::{Column, Entity};

    Ok(Entity::find_by_id(id)
        .filter(Column::UserId.eq(user_id))
        .one(database.conn())
        .await?)
}

/// Sets the retention, and pauses or resumes when `paused` is given. Replaces
/// the labels when `labels` is given, and the backlog when `backlog_count` is
/// given (`Some(None)` means All). Sets the playback speed when given.
#[allow(clippy::too_many_arguments)]
pub async fn update_subscription(
    database: &Database,
    id: i64,
    retention: &str,
    rolling_count: Option<i64>,
    paused: Option<bool>,
    labels: Option<&[String]>,
    backlog_count: Option<Option<i64>>,
    playback_speed: Option<f64>,
) -> Result<()> {
    let txn = database.conn().begin().await?;
    let current = entity::podcast_subscriptions::Entity::find_by_id(id)
        .one(&txn)
        .await?
        .ok_or_else(|| Error::NotFound(format!("Podcast subscription {id} not found")))?;
    // Pausing stamps the time, which decides what the Subscription still keeps; unpausing clears it.
    let paused_at = match paused {
        Some(true) if !current.paused => Set(Some(Utc::now().fixed_offset())),
        Some(false) => Set(None),
        _ => NotSet,
    };
    entity::podcast_subscriptions::ActiveModel {
        id: Set(id),
        retention: Set(retention.to_string()),
        rolling_count: Set(rolling_count),
        paused: paused.map_or(NotSet, Set),
        paused_at,
        backlog_count: backlog_count.map_or(NotSet, Set),
        playback_speed: playback_speed.map_or(NotSet, Set),
        ..Default::default()
    }
    .update(&txn)
    .await?;
    if let Some(labels) = labels {
        replace_labels(&txn, id, labels).await?;
    }
    txn.commit().await?;
    Ok(())
}

pub async fn list_labels(database: &Database, subscription_id: i64) -> Result<Vec<String>> {
    use entity::podcast_subscription_labels::{Column, Entity};

    Ok(Entity::find()
        .select_only()
        .column(Column::Label)
        .filter(Column::SubscriptionId.eq(subscription_id))
        .order_by_asc(Column::Label)
        .into_tuple::<String>()
        .all(database.conn())
        .await?)
}

/// Replaces the subscription's labels. Runs on the caller's transaction.
async fn replace_labels<C: ConnectionTrait>(
    conn: &C,
    subscription_id: i64,
    labels: &[String],
) -> Result<()> {
    use entity::podcast_subscription_labels::{ActiveModel, Column, Entity};

    Entity::delete_many()
        .filter(Column::SubscriptionId.eq(subscription_id))
        .exec(conn)
        .await?;
    if !labels.is_empty() {
        Entity::insert_many(labels.iter().map(|label| ActiveModel {
            subscription_id: Set(subscription_id),
            label: Set(label.clone()),
        }))
        .exec(conn)
        .await?;
    }
    Ok(())
}

/// Unsubscribes: marks every known episode of the feed discarded for the
/// subscriber, leaving played and position alone, then removes the
/// subscription. Other users' state is untouched.
pub async fn unsubscribe(database: &Database, subscription: &PodcastSubscription) -> Result<()> {
    use entity::podcast_episode_user_states::{ActiveModel, Column, Entity};

    let txn = database.conn().begin().await?;
    let episode_ids = entity::podcast_episodes::Entity::find()
        .select_only()
        .column(entity::podcast_episodes::Column::Id)
        .filter(entity::podcast_episodes::Column::FeedId.eq(subscription.feed_id))
        .into_tuple::<i64>()
        .all(&txn)
        .await?;
    // Chunked to stay under SQLite's bound-parameter limit.
    for chunk in episode_ids.chunks(100) {
        Entity::insert_many(chunk.iter().map(|&episode_id| ActiveModel {
            user_id: Set(subscription.user_id),
            episode_id: Set(episode_id),
            discarded: Set(true),
            updated_at: Set(Utc::now().fixed_offset()),
            ..Default::default()
        }))
        .on_conflict(
            OnConflict::columns([Column::UserId, Column::EpisodeId])
                .update_columns([Column::Discarded, Column::UpdatedAt])
                .to_owned(),
        )
        .exec(&txn)
        .await?;
    }
    entity::podcast_episode_wanted::Entity::delete_many()
        .filter(entity::podcast_episode_wanted::Column::UserId.eq(subscription.user_id))
        .filter(
            entity::podcast_episode_wanted::Column::EpisodeId.in_subquery(
                entity::podcast_episodes::Entity::find()
                    .select_only()
                    .column(entity::podcast_episodes::Column::Id)
                    .filter(entity::podcast_episodes::Column::FeedId.eq(subscription.feed_id))
                    .into_query(),
            ),
        )
        .exec(&txn)
        .await?;
    entity::podcast_subscriptions::Entity::delete_by_id(subscription.id)
        .exec(&txn)
        .await?;
    txn.commit().await?;
    Ok(())
}

/// Whether `user_id` may see the song as a Podcast Library song: true for any
/// other song, and for a Podcast Library song the user Wants. Missing songs are false.
pub async fn podcast_song_visible_to(
    database: &Database,
    user_id: i64,
    song_id: &str,
) -> Result<bool> {
    Ok(entity::songs::Entity::find()
        .select_only()
        .column(entity::songs::Column::Id)
        .filter(entity::songs::Column::Id.eq(song_id))
        .filter(Expr::cust(podcast_song_visible_sql("songs.id", user_id)))
        .into_tuple::<String>()
        .one(database.conn())
        .await?
        .is_some())
}

/// Whether an Episode points at this song, i.e. it is a Podcast Library song.
pub async fn is_podcast_song(database: &Database, song_id: &str) -> Result<bool> {
    Ok(entity::podcast_episodes::Entity::find()
        .filter(entity::podcast_episodes::Column::SongId.eq(song_id))
        .one(database.conn())
        .await?
        .is_some())
}

/// Replaces the Wanted rows of every Episode of `feed_id` with `wanted`
/// (user id, episode id), in one transaction.
pub async fn replace_wanted(
    database: &Database,
    feed_id: i64,
    wanted: &[(i64, i64)],
) -> Result<()> {
    use entity::podcast_episode_wanted::{ActiveModel, Column, Entity};

    let txn = database.conn().begin().await?;
    Entity::delete_many()
        .filter(
            Column::EpisodeId.in_subquery(
                entity::podcast_episodes::Entity::find()
                    .select_only()
                    .column(entity::podcast_episodes::Column::Id)
                    .filter(entity::podcast_episodes::Column::FeedId.eq(feed_id))
                    .into_query(),
            ),
        )
        .exec(&txn)
        .await?;
    // Chunked to stay under SQLite's bound-parameter limit.
    for chunk in wanted.chunks(100) {
        // A concurrent refresh may have written the same row since our delete.
        Entity::insert_many(chunk.iter().map(|&(user_id, episode_id)| ActiveModel {
            user_id: Set(user_id),
            episode_id: Set(episode_id),
        }))
        .on_conflict(
            OnConflict::columns([Column::UserId, Column::EpisodeId])
                .do_nothing()
                .to_owned(),
        )
        .exec(&txn)
        .await?;
    }
    txn.commit().await?;
    Ok(())
}

/// SQL condition on a song id expression (e.g. `songs.id`): the song is not a
/// Podcast Library song, or `user_id` Wants its Episode. Inlines the id, which
/// is an i64 from the auth layer, so it adds no bind parameter.
pub fn podcast_song_visible_sql(song_id: &'static str, user_id: i64) -> String {
    format!(
        "({} OR EXISTS (SELECT 1 FROM podcast_episodes pe JOIN podcast_episode_wanted w ON w.episode_id = pe.id WHERE pe.song_id = {song_id} AND w.user_id = {user_id}))",
        not_podcast_song_sql(song_id)
    )
}

/// Whether the album holds Podcast Library songs and nothing else, i.e. it is a show.
/// Music views do not list a show, and its page reads as missing.
pub async fn album_is_podcast_only(database: &Database, album_id: &str) -> Result<bool> {
    podcast_only(database, entity::songs::Column::AlbumId.eq(album_id)).await
}

/// Whether the artist's songs are all Podcast Library songs, i.e. it is a show's author.
pub async fn artist_is_podcast_only(database: &Database, artist_id: &str) -> Result<bool> {
    podcast_only(database, entity::songs::Column::ArtistId.eq(artist_id)).await
}

async fn podcast_only(database: &Database, scope: sea_orm::sea_query::SimpleExpr) -> Result<bool> {
    use sea_orm::{sea_query::Expr, PaginatorTrait};
    let count = |podcast: bool| {
        let rule = if podcast {
            format!("NOT ({})", not_podcast_song_sql("songs.id"))
        } else {
            not_podcast_song_sql("songs.id")
        };
        entity::songs::Entity::find()
            .filter(scope.clone())
            .filter(Expr::cust(rule))
            .count(database.conn())
    };
    Ok(count(true).await? > 0 && count(false).await? == 0)
}

/// SQL condition on a song id expression (e.g. `songs.id`): no Episode points
/// at the song, i.e. it is not a Podcast Library song. Music-wide features use this.
pub fn not_podcast_song_sql(song_id: &'static str) -> String {
    format!("NOT EXISTS (SELECT 1 FROM podcast_episodes pe WHERE pe.song_id = {song_id})")
}

// shortcut: a user controlling a feed can point new-feed-url at another show's URL and have their Episodes merged into it; acceptable for trusted users, restrict merges to matching guids if untrusted users get access
/// Folds feed `from` into feed `into`, then deletes `from`, in one transaction.
/// Episodes match by guid: a duplicate keeps `into`'s row, takes `from`'s Song
/// when it has none, and takes the states `into` lacks. Subscriptions match by
/// user: one is kept with the more generous Retention, the union of labels,
/// paused only if both were, and the earlier `subscribed_at`. Returns the Songs
/// of duplicates that lost their episode, for the caller to remove.
pub async fn merge_feed(database: &Database, from: i64, into: i64) -> Result<Vec<String>> {
    use entity::podcast_episode_user_states as states;
    use entity::podcast_episodes::{Column as EpisodeColumn, Entity as Episodes};
    use entity::podcast_subscription_labels as labels;
    use entity::podcast_subscriptions::{Column as SubscriptionColumn, Entity as Subscriptions};

    let txn = database.conn().begin().await?;
    let mut targets: HashMap<String, PodcastEpisode> = Episodes::find()
        .filter(EpisodeColumn::FeedId.eq(into))
        .all(&txn)
        .await?
        .into_iter()
        .map(|episode| (episode.guid.clone(), episode))
        .collect();
    let mut orphaned_songs = Vec::new();
    for episode in Episodes::find()
        .filter(EpisodeColumn::FeedId.eq(from))
        .all(&txn)
        .await?
    {
        let Some(target) = targets.remove(&episode.guid) else {
            entity::podcast_episodes::ActiveModel {
                id: Set(episode.id),
                feed_id: Set(into),
                ..Default::default()
            }
            .update(&txn)
            .await?;
            continue;
        };
        for state in states::Entity::find()
            .filter(states::Column::EpisodeId.eq(episode.id))
            .all(&txn)
            .await?
        {
            let target_has_state = states::Entity::find_by_id((state.user_id, target.id))
                .one(&txn)
                .await?
                .is_some();
            if !target_has_state {
                let mut moved = state.into_active_model();
                moved.episode_id = Set(target.id);
                moved.insert(&txn).await?;
            }
        }
        let song_id = match (episode.song_id, &target.song_id) {
            (Some(song_id), None) => Set(Some(song_id)),
            (Some(song_id), Some(_)) => {
                orphaned_songs.push(song_id);
                NotSet
            }
            (None, _) => NotSet,
        };
        // The earlier first sighting survives, so the merged Episode keeps its place in the order.
        entity::podcast_episodes::ActiveModel {
            id: Set(target.id),
            song_id,
            first_seen_at: Set(target.first_seen_at.min(episode.first_seen_at)),
            ..Default::default()
        }
        .update(&txn)
        .await?;
    }

    let mut kept_subscriptions: HashMap<i64, PodcastSubscription> = Subscriptions::find()
        .filter(SubscriptionColumn::FeedId.eq(into))
        .all(&txn)
        .await?
        .into_iter()
        .map(|subscription| (subscription.user_id, subscription))
        .collect();
    for subscription in Subscriptions::find()
        .filter(SubscriptionColumn::FeedId.eq(from))
        .all(&txn)
        .await?
    {
        let Some(kept) = kept_subscriptions.remove(&subscription.user_id) else {
            entity::podcast_subscriptions::ActiveModel {
                id: Set(subscription.id),
                feed_id: Set(into),
                ..Default::default()
            }
            .update(&txn)
            .await?;
            continue;
        };
        let (retention, rolling_count) = more_generous(
            (&kept.retention, kept.rolling_count),
            (&subscription.retention, subscription.rolling_count),
        );
        let mut all_labels = Vec::new();
        for id in [kept.id, subscription.id] {
            all_labels.extend(
                labels::Entity::find()
                    .select_only()
                    .column(labels::Column::Label)
                    .filter(labels::Column::SubscriptionId.eq(id))
                    .into_tuple::<String>()
                    .all(&txn)
                    .await?,
            );
        }
        let both_paused = kept.paused && subscription.paused;
        let paused_at = match (kept.paused_at, subscription.paused_at) {
            (Some(a), Some(b)) if both_paused => Some(a.max(b)),
            _ => None,
        };
        entity::podcast_subscriptions::ActiveModel {
            id: Set(kept.id),
            retention: Set(retention),
            rolling_count: Set(rolling_count),
            backlog_count: Set(more_generous_backlog(
                kept.backlog_count,
                subscription.backlog_count,
            )),
            paused: Set(both_paused),
            paused_at: Set(paused_at),
            subscribed_at: Set(kept.subscribed_at.min(subscription.subscribed_at)),
            ..Default::default()
        }
        .update(&txn)
        .await?;
        replace_labels(&txn, kept.id, &dedupe_labels(all_labels)).await?;
        Subscriptions::delete_by_id(subscription.id)
            .exec(&txn)
            .await?;
    }

    podcast_feeds::Entity::delete_by_id(from).exec(&txn).await?;
    txn.commit().await?;
    Ok(orphaned_songs)
}

/// The more generous of two Retentions: Archive beats Rolling, and a larger N
/// beats a smaller one.
fn more_generous(a: (&str, Option<i64>), b: (&str, Option<i64>)) -> (String, Option<i64>) {
    let rank = |(retention, count): (&str, Option<i64>)| {
        if retention == "rolling" {
            (1, count.unwrap_or(0))
        } else {
            (2, 0)
        }
    };
    let winner = if rank(b) > rank(a) { b } else { a };
    (winner.0.to_string(), winner.1)
}

/// The more generous backlog: All (`None`) wins, else the larger count.
fn more_generous_backlog(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        _ => None,
    }
}

fn dedupe_labels(labels: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    labels
        .into_iter()
        .filter(|label| seen.insert(label.clone()))
        .collect()
}

/// The per-user state fields one write sets; a `None` field is left as it is.
#[derive(Default)]
pub struct EpisodeStateChange {
    pub discarded: Option<bool>,
    pub fetched: Option<bool>,
    pub played: Option<bool>,
    pub position_ms: Option<i64>,
}

/// Writes only the fields `change` names, creating the state row if needed, so
/// a progress save cannot undo a concurrent Discard.
pub async fn update_episode_state(
    database: &Database,
    user_id: i64,
    episode_id: i64,
    change: EpisodeStateChange,
) -> Result<()> {
    use entity::podcast_episode_user_states::{ActiveModel, Column, Entity};

    let now = Utc::now().fixed_offset();
    Entity::insert(ActiveModel {
        user_id: Set(user_id),
        episode_id: Set(episode_id),
        updated_at: Set(now),
        ..Default::default()
    })
    .on_conflict(
        OnConflict::columns([Column::UserId, Column::EpisodeId])
            .do_nothing()
            .to_owned(),
    )
    .exec_without_returning(database.conn())
    .await?;

    let mut update = Entity::update_many()
        .col_expr(Column::UpdatedAt, Expr::value(now))
        .filter(Column::UserId.eq(user_id))
        .filter(Column::EpisodeId.eq(episode_id));
    if let Some(discarded) = change.discarded {
        update = update.col_expr(Column::Discarded, Expr::value(discarded));
    }
    if let Some(fetched) = change.fetched {
        update = update.col_expr(Column::Fetched, Expr::value(fetched));
    }
    if let Some(played) = change.played {
        update = update.col_expr(Column::Played, Expr::value(played));
    }
    if let Some(position_ms) = change.position_ms {
        update = update.col_expr(Column::PositionMs, Expr::value(position_ms));
    }
    update.exec(database.conn()).await?;
    Ok(())
}

pub async fn get_episode_state(
    database: &Database,
    user_id: i64,
    episode_id: i64,
) -> Result<Option<EpisodeUserState>> {
    Ok(
        entity::podcast_episode_user_states::Entity::find_by_id((user_id, episode_id))
            .one(database.conn())
            .await?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::podcasts::parse_feed;
    use sea_orm::ActiveValue;
    use std::time::Duration;

    async fn setup_database() -> Database {
        let database = Database::new_sqlite_in_memory()
            .await
            .expect("create sqlite memory db");
        entity::users::ActiveModel {
            id: ActiveValue::Set(1),
            username: ActiveValue::Set("podcast-test".to_string()),
            password_hash: ActiveValue::Set("x".to_string()),
            is_admin: ActiveValue::Set(false),
            ..Default::default()
        }
        .insert(database.conn())
        .await
        .expect("insert user");
        entity::artists::ActiveModel {
            id: ActiveValue::Set("artist-1".to_string()),
            name: ActiveValue::Set("Host".to_string()),
            ..Default::default()
        }
        .insert(database.conn())
        .await
        .expect("insert artist");
        entity::songs::ActiveModel {
            id: ActiveValue::Set("song-1".to_string()),
            title: ActiveValue::Set("Episode".to_string()),
            artist_id: ActiveValue::Set("artist-1".to_string()),
            file_path: ActiveValue::Set("/tmp/song-1.mp3".to_string()),
            file_size: ActiveValue::Set(0),
            file_format: ActiveValue::Set("mp3".to_string()),
            ..Default::default()
        }
        .insert(database.conn())
        .await
        .expect("insert song");
        database
    }

    fn feed(xml: &str) -> Feed {
        parse_feed(xml).unwrap()
    }

    #[tokio::test]
    async fn wanted_rows_decide_which_podcast_songs_their_user_sees() {
        let database = setup_database().await;
        entity::songs::ActiveModel {
            id: ActiveValue::Set("song-2".to_string()),
            title: ActiveValue::Set("Music".to_string()),
            artist_id: ActiveValue::Set("artist-1".to_string()),
            file_path: ActiveValue::Set("/tmp/song-2.mp3".to_string()),
            file_size: ActiveValue::Set(0),
            file_format: ActiveValue::Set("mp3".to_string()),
            ..Default::default()
        }
        .insert(database.conn())
        .await
        .expect("insert song");
        let parsed = feed(
            r#"<rss><channel><title>Show</title>
            <item><title>One</title><guid>g1</guid><enclosure url="https://x/1.mp3"/></item>
            </channel></rss>"#,
        );
        let stored = upsert_feed_metadata(&database, "https://x/feed", &parsed)
            .await
            .unwrap();
        upsert_episodes(&database, stored.id, &parsed.episodes)
            .await
            .unwrap();
        let episode = list_episodes(&database, stored.id).await.unwrap().remove(0);
        set_episode_song(&database, episode.id, Some("song-1"))
            .await
            .unwrap();

        assert!(is_podcast_song(&database, "song-1").await.unwrap());
        assert!(!is_podcast_song(&database, "song-2").await.unwrap());
        // Podcast songs are hidden until someone Wants their Episode; other songs always show.
        assert!(!podcast_song_visible_to(&database, 1, "song-1")
            .await
            .unwrap());
        assert!(podcast_song_visible_to(&database, 1, "song-2")
            .await
            .unwrap());

        replace_wanted(&database, stored.id, &[(1, episode.id)])
            .await
            .unwrap();
        assert!(podcast_song_visible_to(&database, 1, "song-1")
            .await
            .unwrap());
        assert!(!podcast_song_visible_to(&database, 2, "song-1")
            .await
            .unwrap());

        // Replacing a Feed's rows drops the ones no longer Wanted.
        replace_wanted(&database, stored.id, &[]).await.unwrap();
        assert!(!podcast_song_visible_to(&database, 1, "song-1")
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn wanted_rows_are_written_while_a_download_holds_the_feed_lock() {
        let database = setup_database().await;
        let parsed = feed(
            r#"<rss><channel><title>Show</title>
            <item><title>One</title><guid>g1</guid><enclosure url="https://x/1.mp3"/></item>
            </channel></rss>"#,
        );
        let stored = upsert_feed_metadata(&database, "https://x/feed", &parsed)
            .await
            .unwrap();
        upsert_episodes(&database, stored.id, &parsed.episodes)
            .await
            .unwrap();
        let episode = list_episodes(&database, stored.id).await.unwrap().remove(0);
        set_episode_song(&database, episode.id, Some("song-1"))
            .await
            .unwrap();
        create_subscription(&database, 1, stored.id, "archive", None, None, &[])
            .await
            .unwrap();

        // A reconcile holding the feed lock (a slow download) must not hold up a request.
        let _held = crate::podcasts::lock_feed(stored.id).await;
        let wanted = tokio::time::timeout(
            Duration::from_secs(5),
            crate::podcasts::refresh_wanted(&database, stored.id),
        )
        .await
        .expect("refresh_wanted waits for the feed lock")
        .unwrap();
        assert!(wanted.contains(&(1, episode.id)));
        assert!(podcast_song_visible_to(&database, 1, "song-1")
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn episodes_upsert_by_guid_and_keep_their_song() {
        let database = setup_database().await;
        let first = feed(
            r#"<rss><channel><title>Show</title>
            <item><title>One</title><guid>g1</guid><enclosure url="https://x/1.mp3"/></item>
            </channel></rss>"#,
        );
        let stored = upsert_feed_metadata(&database, "https://x/feed", &first)
            .await
            .unwrap();
        upsert_episodes(&database, stored.id, &first.episodes)
            .await
            .unwrap();
        let episode = list_episodes(&database, stored.id).await.unwrap().remove(0);
        set_episode_song(&database, episode.id, Some("song-1"))
            .await
            .unwrap();

        // A later check: the title changed, one episode vanished from the feed,
        // one is new. The old one stays, keeps its song, and gets the new title.
        let later = feed(
            r#"<rss><channel><title>Show renamed</title>
            <item><title>One (fixed)</title><guid>g1</guid><enclosure url="https://x/1.mp3"/></item>
            <item><title>Two</title><guid>g2</guid><enclosure url="https://x/2.mp3"/></item>
            </channel></rss>"#,
        );
        let refreshed = upsert_feed_metadata(&database, "https://x/feed", &later)
            .await
            .unwrap();
        assert_eq!(refreshed.id, stored.id);
        assert_eq!(refreshed.title.as_deref(), Some("Show renamed"));
        upsert_episodes(&database, stored.id, &later.episodes)
            .await
            .unwrap();

        let episodes = list_episodes(&database, stored.id).await.unwrap();
        let titles: Vec<_> = episodes.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Two", "One (fixed)"]);
        let kept = episodes.iter().find(|e| e.guid == "g1").unwrap();
        assert_eq!(kept.id, episode.id);
        assert_eq!(kept.song_id.as_deref(), Some("song-1"));
    }

    #[tokio::test]
    async fn subscriptions_and_labels_round_trip() {
        let database = setup_database().await;
        let stored = upsert_feed_metadata(
            &database,
            "https://x/feed",
            &feed("<rss><channel><title>Show</title></channel></rss>"),
        )
        .await
        .unwrap();

        let subscription =
            create_subscription(&database, 1, stored.id, "rolling", Some(5), None, &[])
                .await
                .unwrap();
        assert!(find_subscription(&database, 1, stored.id)
            .await
            .unwrap()
            .is_some());
        assert_eq!(
            list_subscriptions_for_user(&database, 1)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            list_subscriptions_for_feed(&database, stored.id)
                .await
                .unwrap()
                .len(),
            1
        );

        update_subscription(
            &database,
            subscription.id,
            "rolling",
            Some(5),
            None,
            Some(&["news".into(), "tech".into()]),
            None,
            None,
        )
        .await
        .unwrap();
        update_subscription(
            &database,
            subscription.id,
            "rolling",
            Some(5),
            None,
            Some(&["tech".into()]),
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            entity::podcast_subscription_labels::Entity::find()
                .all(database.conn())
                .await
                .unwrap()
                .len(),
            1
        );

        unsubscribe(&database, &subscription).await.unwrap();
        assert!(find_subscription(&database, 1, stored.id)
            .await
            .unwrap()
            .is_none());
        assert!(list_labels(&database, subscription.id)
            .await
            .unwrap()
            .is_empty());
    }
}

#[cfg(test)]
mod merge_tests {
    use super::{more_generous, more_generous_backlog};

    #[test]
    fn merged_backlog_is_the_more_generous_one() {
        assert_eq!(more_generous_backlog(None, Some(3)), None);
        assert_eq!(more_generous_backlog(Some(2), None), None);
        assert_eq!(more_generous_backlog(Some(2), Some(5)), Some(5));
        assert_eq!(more_generous_backlog(Some(0), Some(0)), Some(0));
    }

    #[test]
    fn merged_retention_is_the_more_generous_one() {
        assert_eq!(
            more_generous(("rolling", Some(5)), ("archive", None)),
            ("archive".to_string(), None)
        );
        assert_eq!(
            more_generous(("archive", None), ("rolling", Some(5))),
            ("archive".to_string(), None)
        );
        assert_eq!(
            more_generous(("rolling", Some(2)), ("rolling", Some(7))),
            ("rolling".to_string(), Some(7))
        );
        assert_eq!(
            more_generous(("rolling", Some(7)), ("rolling", Some(2))),
            ("rolling".to_string(), Some(7))
        );
    }
}
