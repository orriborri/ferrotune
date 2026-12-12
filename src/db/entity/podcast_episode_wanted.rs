use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

/// A subscriber Wants an Episode (see `reconcile_feed`). Rows of one Feed are replaced together.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "podcast_episode_wanted")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub user_id: i64,
    #[sea_orm(primary_key, auto_increment = false)]
    pub episode_id: i64,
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
