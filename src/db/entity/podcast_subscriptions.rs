use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "podcast_subscriptions")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub feed_id: i64,
    /// `archive` or `rolling`.
    #[sea_orm(column_type = "Text")]
    pub retention: String,
    pub rolling_count: Option<i64>,
    /// `None` means All.
    pub backlog_count: Option<i64>,
    pub paused: bool,
    /// Playback rate for this show's Episodes, 0.5 to 3.0.
    pub playback_speed: f64,
    /// When the Subscription was paused; Episodes first seen after it are not kept for it.
    pub paused_at: Option<DateTimeWithTimeZone>,
    pub subscribed_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::users::Entity",
        from = "Column::UserId",
        to = "super::users::Column::Id",
        on_update = "NoAction",
        on_delete = "Cascade"
    )]
    Users,
    #[sea_orm(
        belongs_to = "super::podcast_feeds::Entity",
        from = "Column::FeedId",
        to = "super::podcast_feeds::Column::Id",
        on_update = "NoAction",
        on_delete = "Cascade"
    )]
    PodcastFeeds,
}

impl Related<super::users::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Users.def()
    }
}

impl Related<super::podcast_feeds::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::PodcastFeeds.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
