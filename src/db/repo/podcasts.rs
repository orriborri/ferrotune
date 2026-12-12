//! Podcast feed subscriptions polled by `crate::podcasts`.

use chrono::Utc;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, Order, QueryOrder};

use crate::db::entity;
use crate::db::Database;
use crate::error::Result;

pub use entity::podcast_feeds::Model as PodcastFeed;

pub async fn list_feeds(database: &Database) -> Result<Vec<PodcastFeed>> {
    Ok(entity::podcast_feeds::Entity::find()
        .order_by(entity::podcast_feeds::Column::Id, Order::Asc)
        .all(database.conn())
        .await?)
}

pub async fn create_feed(
    database: &Database,
    music_folder_id: i64,
    url: &str,
    title: &str,
) -> Result<PodcastFeed> {
    let model = entity::podcast_feeds::ActiveModel {
        music_folder_id: Set(music_folder_id),
        url: Set(url.to_string()),
        title: Set(Some(title.to_string())),
        ..Default::default()
    };
    Ok(model.insert(database.conn()).await?)
}

/// Removes a subscription; returns whether it existed. Downloaded episodes stay.
pub async fn delete_feed(database: &Database, id: i64) -> Result<bool> {
    let result = entity::podcast_feeds::Entity::delete_by_id(id)
        .exec(database.conn())
        .await?;
    Ok(result.rows_affected > 0)
}

/// Records the outcome of a poll: the feed's current title, or the error.
pub async fn record_check(
    database: &Database,
    id: i64,
    title: Option<&str>,
    error: Option<&str>,
) -> Result<()> {
    let mut model = entity::podcast_feeds::ActiveModel {
        id: Set(id),
        last_checked_at: Set(Some(Utc::now().fixed_offset())),
        last_error: Set(error.map(str::to_string)),
        ..Default::default()
    };
    if let Some(title) = title {
        model.title = Set(Some(title.to_string()));
    }
    model.update(database.conn()).await?;
    Ok(())
}
