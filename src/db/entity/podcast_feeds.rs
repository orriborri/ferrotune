use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "podcast_feeds")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub music_folder_id: i64,
    #[sea_orm(column_type = "Text", unique)]
    pub url: String,
    #[sea_orm(column_type = "Text", nullable)]
    pub title: Option<String>,
    pub last_checked_at: Option<DateTimeWithTimeZone>,
    #[sea_orm(column_type = "Text", nullable)]
    pub last_error: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::music_folders::Entity",
        from = "Column::MusicFolderId",
        to = "super::music_folders::Column::Id",
        on_update = "NoAction",
        on_delete = "Cascade"
    )]
    MusicFolders,
}

impl Related<super::music_folders::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::MusicFolders.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
