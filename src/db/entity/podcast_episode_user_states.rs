use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "podcast_episode_user_states")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub user_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub episode_id: i64,
    pub discarded: bool,
    pub fetched: bool,
    pub played: bool,
    pub position_ms: Option<i64>,
    pub updated_at: DateTimeWithTimeZone,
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
        belongs_to = "super::podcast_episodes::Entity",
        from = "Column::EpisodeId",
        to = "super::podcast_episodes::Column::Id",
        on_update = "NoAction",
        on_delete = "Cascade"
    )]
    PodcastEpisodes,
}

impl Related<super::users::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Users.def()
    }
}

impl Related<super::podcast_episodes::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::PodcastEpisodes.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
