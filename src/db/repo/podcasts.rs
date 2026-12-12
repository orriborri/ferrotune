//! Podcast feeds, their episodes, subscriptions and per-user episode state.

use chrono::Utc;
use sea_orm::sea_query::{NullOrdering, OnConflict};
use sea_orm::{
    ActiveModelTrait,
    ActiveValue::{NotSet, Set},
    ColumnTrait, ConnectionTrait, EntityTrait, Order, QueryFilter, QueryOrder, QuerySelect,
    TransactionTrait,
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

pub async fn list_feeds(database: &Database) -> Result<Vec<PodcastFeed>> {
    Ok(podcast_feeds::Entity::find()
        .order_by(podcast_feeds::Column::Id, Order::Asc)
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
        subscribed_at: Set(Utc::now().fixed_offset()),
        ..Default::default()
    }
    .insert(&txn)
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
/// the labels when `labels` is given.
pub async fn update_subscription(
    database: &Database,
    id: i64,
    retention: &str,
    rolling_count: Option<i64>,
    paused: Option<bool>,
    labels: Option<&[String]>,
) -> Result<()> {
    let txn = database.conn().begin().await?;
    entity::podcast_subscriptions::ActiveModel {
        id: Set(id),
        retention: Set(retention.to_string()),
        rolling_count: Set(rolling_count),
        paused: paused.map_or(NotSet, Set),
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
    entity::podcast_subscriptions::Entity::delete_by_id(subscription.id)
        .exec(&txn)
        .await?;
    txn.commit().await?;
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
