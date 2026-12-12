use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "podcast_subscription_labels")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub subscription_id: i64,
    #[sea_orm(primary_key, auto_increment = false, column_type = "Text")]
    pub label: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::podcast_subscriptions::Entity",
        from = "Column::SubscriptionId",
        to = "super::podcast_subscriptions::Column::Id",
        on_update = "NoAction",
        on_delete = "Cascade"
    )]
    PodcastSubscriptions,
}

impl Related<super::podcast_subscriptions::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::PodcastSubscriptions.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
