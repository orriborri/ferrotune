use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "podcast_episodes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub feed_id: i64,
    #[sea_orm(column_type = "Text")]
    pub guid: String,
    #[sea_orm(column_type = "Text")]
    pub audio_url: String,
    #[sea_orm(column_type = "Text")]
    pub title: String,
    #[sea_orm(column_type = "Text", nullable)]
    pub show_notes: Option<String>,
    #[sea_orm(column_type = "Text", nullable)]
    pub artwork_url: Option<String>,
    pub published_at: Option<DateTimeWithTimeZone>,
    pub duration_seconds: Option<i64>,
    pub season: Option<i64>,
    pub episode_number: Option<i64>,
    #[sea_orm(column_type = "Text", nullable)]
    pub link: Option<String>,
    #[sea_orm(column_type = "Text", nullable)]
    pub song_id: Option<String>,
    /// Set when the episode is first stored; never updated.
    pub first_seen_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::podcast_feeds::Entity",
        from = "Column::FeedId",
        to = "super::podcast_feeds::Column::Id",
        on_update = "NoAction",
        on_delete = "Cascade"
    )]
    PodcastFeeds,
    #[sea_orm(
        belongs_to = "super::songs::Entity",
        from = "Column::SongId",
        to = "super::songs::Column::Id",
        on_update = "NoAction",
        on_delete = "SetNull"
    )]
    Songs,
}

impl Related<super::podcast_feeds::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::PodcastFeeds.def()
    }
}

impl Related<super::songs::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Songs.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
