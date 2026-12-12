//! SeaORM-backed list/reporting queries for the simpler album and song list surfaces.

use chrono::{DateTime, FixedOffset, Utc};
use sea_orm::sea_query::{CaseStatement, Expr, ExprTrait, SimpleExpr};
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, FromQueryResult, JoinType, Order, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, RelationTrait,
};

use crate::db::entity;
use crate::db::models::{Album, ItemType};
use crate::db::ordering::case_insensitive_order;
use crate::db::repo::users;
use crate::db::Database;
use crate::error::Result;

const ID_BACKED_CONTINUE_LISTENING_SOURCE_TYPES: [&str; 4] =
    ["playlist", "smartPlaylist", "songRadio", "albumList"];
const SINGLETON_CONTINUE_LISTENING_SOURCE_TYPES: [&str; 5] = [
    "favorites",
    "history",
    "forgottenFavorites",
    "mostPlayedRecently",
    "mostLiked",
];

fn album_select() -> sea_orm::Select<entity::albums::Entity> {
    entity::albums::Entity::find()
        .select_only()
        .column(entity::albums::Column::Id)
        .column(entity::albums::Column::Name)
        .column(entity::albums::Column::ArtistId)
        .column(entity::albums::Column::Year)
        .column(entity::albums::Column::Genre)
        .column(entity::albums::Column::SongCount)
        .column(entity::albums::Column::Duration)
        .column(entity::albums::Column::CreatedAt)
        .column(entity::albums::Column::CoverArtHash)
        .column_as(entity::artists::Column::Name, "artist_name")
        .join(JoinType::InnerJoin, entity::albums::Relation::Artists.def())
}

async fn visible_album_ids_for_folder_ids(
    database: &Database,
    user_id: i64,
    folder_ids: &[i64],
) -> Result<Vec<String>> {
    if folder_ids.is_empty() {
        return Ok(Vec::new());
    }

    let album_ids = entity::songs::Entity::find()
        .select_only()
        .column(entity::songs::Column::AlbumId)
        .filter(entity::songs::Column::MusicFolderId.is_in(folder_ids.iter().copied()))
        .filter(sea_orm::sea_query::Expr::cust(
            crate::db::repo::podcasts::podcast_song_visible_sql("songs.id", user_id),
        ))
        .filter(entity::songs::Column::AlbumId.is_not_null())
        .distinct()
        .into_tuple::<Option<String>>()
        .all(database.conn())
        .await?;

    Ok(album_ids.into_iter().flatten().collect())
}

async fn visible_song_id_query(
    database: &Database,
    user_id: i64,
) -> Result<sea_orm::Select<entity::songs::Entity>> {
    let folder_ids = users::get_enabled_accessible_music_folder_ids(database, user_id).await?;

    Ok(entity::songs::Entity::find()
        .select_only()
        .column(entity::songs::Column::Id)
        .filter(entity::songs::Column::MarkedForDeletionAt.is_null())
        .filter(entity::songs::Column::MusicFolderId.is_in(folder_ids.iter().copied()))
        .filter(sea_orm::sea_query::Expr::cust(
            crate::db::repo::podcasts::podcast_song_visible_sql("songs.id", user_id),
        )))
}

pub async fn visible_album_ids_for_user(database: &Database, user_id: i64) -> Result<Vec<String>> {
    let folder_ids = users::get_enabled_accessible_music_folder_ids(database, user_id).await?;
    visible_album_ids_for_folder_ids(database, user_id, &folder_ids).await
}

pub async fn fetch_albums_by_ids_in_order(
    database: &Database,
    album_ids: &[String],
) -> Result<Vec<Album>> {
    if album_ids.is_empty() {
        return Ok(Vec::new());
    }

    let albums = album_select()
        .filter(entity::albums::Column::Id.is_in(album_ids.iter().cloned()))
        .into_model::<Album>()
        .all(database.conn())
        .await?;

    let order_map = album_ids
        .iter()
        .enumerate()
        .map(|(index, album_id)| (album_id.as_str(), index))
        .collect::<std::collections::HashMap<_, _>>();

    let mut ordered_albums = albums;
    ordered_albums.sort_by_key(|album| {
        order_map
            .get(album.id.as_str())
            .copied()
            .unwrap_or(usize::MAX)
    });

    Ok(ordered_albums)
}

pub async fn count_visible_albums_for_user(
    database: &Database,
    user_id: i64,
    genre: Option<&str>,
    from_year: Option<i32>,
    to_year: Option<i32>,
) -> Result<i64> {
    let visible_album_ids = visible_album_ids_for_user(database, user_id).await?;
    if visible_album_ids.is_empty() {
        return Ok(0);
    }

    let mut query =
        entity::albums::Entity::find().filter(entity::albums::Column::Id.is_in(visible_album_ids));

    if let Some(genre) = genre {
        query = query.filter(entity::albums::Column::Genre.eq(genre));
    }
    if let Some(from_year) = from_year {
        query = query.filter(entity::albums::Column::Year.gte(from_year));
    }
    if let Some(to_year) = to_year {
        query = query.filter(entity::albums::Column::Year.lte(to_year));
    }

    Ok(query.count(database.conn()).await? as i64)
}

pub async fn count_starred_albums_for_user(database: &Database, user_id: i64) -> Result<i64> {
    let visible_album_ids = visible_album_ids_for_user(database, user_id).await?;
    if visible_album_ids.is_empty() {
        return Ok(0);
    }

    Ok(entity::starred::Entity::find()
        .filter(entity::starred::Column::UserId.eq(user_id))
        .filter(entity::starred::Column::ItemType.eq(ItemType::Album.as_str()))
        .filter(entity::starred::Column::ItemId.is_in(visible_album_ids))
        .count(database.conn())
        .await? as i64)
}

pub async fn list_album_ids_newest(
    database: &Database,
    user_id: i64,
    size: i64,
    offset: i64,
) -> Result<Vec<String>> {
    let visible_album_ids = visible_album_ids_for_user(database, user_id).await?;
    if visible_album_ids.is_empty() {
        return Ok(Vec::new());
    }

    entity::albums::Entity::find()
        .select_only()
        .column(entity::albums::Column::Id)
        .filter(entity::albums::Column::Id.is_in(visible_album_ids))
        .order_by_desc(entity::albums::Column::CreatedAt)
        .limit(size as u64)
        .offset(offset as u64)
        .into_tuple::<String>()
        .all(database.conn())
        .await
        .map_err(Into::into)
}

pub async fn list_album_ids_alphabetical_by_name(
    database: &Database,
    user_id: i64,
    size: i64,
    offset: i64,
) -> Result<Vec<String>> {
    let visible_album_ids = visible_album_ids_for_user(database, user_id).await?;
    if visible_album_ids.is_empty() {
        return Ok(Vec::new());
    }

    entity::albums::Entity::find()
        .select_only()
        .column(entity::albums::Column::Id)
        .filter(entity::albums::Column::Id.is_in(visible_album_ids))
        .order_by(
            case_insensitive_order(database.sea_backend(), entity::albums::Column::Name),
            Order::Asc,
        )
        .order_by_asc(entity::albums::Column::Name)
        .limit(size as u64)
        .offset(offset as u64)
        .into_tuple::<String>()
        .all(database.conn())
        .await
        .map_err(Into::into)
}

pub async fn list_album_ids_alphabetical_by_artist(
    database: &Database,
    user_id: i64,
    size: i64,
    offset: i64,
) -> Result<Vec<String>> {
    let visible_album_ids = visible_album_ids_for_user(database, user_id).await?;
    if visible_album_ids.is_empty() {
        return Ok(Vec::new());
    }

    entity::albums::Entity::find()
        .select_only()
        .column(entity::albums::Column::Id)
        .join(JoinType::InnerJoin, entity::albums::Relation::Artists.def())
        .filter(entity::albums::Column::Id.is_in(visible_album_ids))
        .order_by(
            case_insensitive_order(
                database.sea_backend(),
                (entity::artists::Entity, entity::artists::Column::Name),
            ),
            Order::Asc,
        )
        .order_by(
            Expr::col((entity::artists::Entity, entity::artists::Column::Name)),
            Order::Asc,
        )
        .order_by(
            case_insensitive_order(database.sea_backend(), entity::albums::Column::Name),
            Order::Asc,
        )
        .order_by_asc(entity::albums::Column::Name)
        .limit(size as u64)
        .offset(offset as u64)
        .into_tuple::<String>()
        .all(database.conn())
        .await
        .map_err(Into::into)
}

pub async fn list_album_ids_by_year(
    database: &Database,
    user_id: i64,
    size: i64,
    offset: i64,
    from_year: Option<i32>,
    to_year: Option<i32>,
) -> Result<Vec<String>> {
    let visible_album_ids = visible_album_ids_for_user(database, user_id).await?;
    if visible_album_ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut query = entity::albums::Entity::find()
        .select_only()
        .column(entity::albums::Column::Id)
        .filter(entity::albums::Column::Id.is_in(visible_album_ids));

    if let Some(from_year) = from_year {
        query = query.filter(entity::albums::Column::Year.gte(from_year));
    }
    if let Some(to_year) = to_year {
        query = query.filter(entity::albums::Column::Year.lte(to_year));
    }

    query
        .order_by_desc(entity::albums::Column::Year)
        .order_by(
            case_insensitive_order(database.sea_backend(), entity::albums::Column::Name),
            Order::Asc,
        )
        .order_by_asc(entity::albums::Column::Name)
        .limit(size as u64)
        .offset(offset as u64)
        .into_tuple::<String>()
        .all(database.conn())
        .await
        .map_err(Into::into)
}

pub async fn list_album_ids_by_genre(
    database: &Database,
    user_id: i64,
    size: i64,
    offset: i64,
    genre: &str,
) -> Result<Vec<String>> {
    let visible_album_ids = visible_album_ids_for_user(database, user_id).await?;
    if visible_album_ids.is_empty() {
        return Ok(Vec::new());
    }

    entity::albums::Entity::find()
        .select_only()
        .column(entity::albums::Column::Id)
        .filter(entity::albums::Column::Id.is_in(visible_album_ids))
        .filter(entity::albums::Column::Genre.eq(genre))
        .order_by(
            case_insensitive_order(database.sea_backend(), entity::albums::Column::Name),
            Order::Asc,
        )
        .order_by_asc(entity::albums::Column::Name)
        .limit(size as u64)
        .offset(offset as u64)
        .into_tuple::<String>()
        .all(database.conn())
        .await
        .map_err(Into::into)
}

pub async fn list_starred_album_ids(
    database: &Database,
    user_id: i64,
    size: i64,
    offset: i64,
) -> Result<Vec<String>> {
    let visible_album_ids = visible_album_ids_for_user(database, user_id).await?;
    if visible_album_ids.is_empty() {
        return Ok(Vec::new());
    }

    entity::starred::Entity::find()
        .select_only()
        .column(entity::starred::Column::ItemId)
        .filter(entity::starred::Column::UserId.eq(user_id))
        .filter(entity::starred::Column::ItemType.eq(ItemType::Album.as_str()))
        .filter(entity::starred::Column::ItemId.is_in(visible_album_ids))
        .order_by_desc(entity::starred::Column::StarredAt)
        .limit(size as u64)
        .offset(offset as u64)
        .into_tuple::<String>()
        .all(database.conn())
        .await
        .map_err(Into::into)
}

pub async fn visible_song_ids_for_user(
    database: &Database,
    user_id: i64,
    genre: Option<&str>,
    from_year: Option<i32>,
    to_year: Option<i32>,
) -> Result<Vec<String>> {
    // Random songs are music-wide: Podcast Library songs never come up.
    let mut query =
        visible_song_id_query(database, user_id)
            .await?
            .filter(sea_orm::sea_query::Expr::cust(
                crate::db::repo::podcasts::not_podcast_song_sql("songs.id"),
            ));

    if let Some(genre) = genre {
        query = query.filter(entity::songs::Column::Genre.eq(genre));
    }
    if let Some(from_year) = from_year {
        query = query.filter(entity::songs::Column::Year.gte(from_year));
    }
    if let Some(to_year) = to_year {
        query = query.filter(entity::songs::Column::Year.lte(to_year));
    }

    query
        .into_tuple::<String>()
        .all(database.conn())
        .await
        .map_err(Into::into)
}

pub async fn song_ids_by_genre_for_user(
    database: &Database,
    user_id: i64,
    genre: &str,
    count: i64,
    offset: i64,
) -> Result<Vec<String>> {
    visible_song_id_query(database, user_id)
        .await?
        .filter(entity::songs::Column::Genre.eq(genre))
        .order_by(
            case_insensitive_order(database.sea_backend(), entity::songs::Column::Title),
            Order::Asc,
        )
        .order_by_asc(entity::songs::Column::Title)
        .limit(count as u64)
        .offset(offset as u64)
        .into_tuple::<String>()
        .all(database.conn())
        .await
        .map_err(Into::into)
}

// =========================================================================
// Phase 4: Frequent / Recent album lists, forgotten favorites,
// continue-listening source resolution and playlist batch lookups.
// =========================================================================

/// `(album_id, last_played)` pair for the Recent album list.
#[derive(Debug, Clone)]
pub struct RecentAlbum {
    pub album_id: String,
    pub last_played: DateTime<Utc>,
}

#[derive(Debug, Clone, FromQueryResult)]
pub struct FrequentSongAggregate {
    pub song_id: String,
    pub play_count: i64,
    pub last_played: Option<DateTime<Utc>>,
}

/// `(source_type, source_id, last_played)` row for the continue-listening feed.
#[derive(Debug, Clone)]
pub struct ContinueListeningSource {
    pub source_type: String,
    pub source_id: String,
    pub last_played: DateTime<Utc>,
}

/// Minimal playlist info (id, name, song_count, duration) used by the
/// continue-listening batch lookup.
#[derive(Debug, Clone)]
pub struct PlaylistSummary {
    pub id: String,
    pub name: String,
    pub song_count: i64,
    pub duration: i64,
}

#[derive(Debug, Clone)]
pub struct NamedId {
    pub id: String,
    pub name: String,
}

/// Count scrobbles per album for the given user (and optional since cutoff),
/// then sort visible albums by scrobble count descending (0 if no scrobbles)
/// and paginate.
pub async fn list_frequent_album_ids(
    database: &Database,
    user_id: i64,
    size: i64,
    offset: i64,
    since: Option<DateTime<Utc>>,
) -> Result<Vec<String>> {
    let visible_ids = visible_album_ids_for_user(database, user_id).await?;
    if visible_ids.is_empty() {
        return Ok(Vec::new());
    }

    #[derive(FromQueryResult)]
    struct AlbumCountRow {
        album_id: String,
        scrobble_count: i64,
    }

    let mut query = entity::scrobbles::Entity::find()
        .select_only()
        .column_as(entity::songs::Column::AlbumId, "album_id")
        .expr_as(
            Expr::col((entity::scrobbles::Entity, entity::scrobbles::Column::Id))
                .count()
                .cast_as("BIGINT"),
            "scrobble_count",
        )
        .join(
            JoinType::InnerJoin,
            entity::scrobbles::Relation::Songs.def(),
        )
        .filter(entity::scrobbles::Column::UserId.eq(user_id))
        .filter(entity::songs::Column::AlbumId.is_not_null())
        .filter(sea_orm::sea_query::Expr::cust(
            crate::db::repo::podcasts::not_podcast_song_sql("songs.id"),
        ))
        .group_by(entity::songs::Column::AlbumId);

    if let Some(since) = since {
        query = query.filter(entity::scrobbles::Column::PlayedAt.gte(since.fixed_offset()));
    }

    let counts = query
        .into_model::<AlbumCountRow>()
        .all(database.conn())
        .await?;

    let count_map: std::collections::HashMap<String, i64> = counts
        .into_iter()
        .map(|row| (row.album_id, row.scrobble_count))
        .collect();

    let mut ordered = visible_ids;
    ordered.sort_by_key(|id| std::cmp::Reverse(count_map.get(id).copied().unwrap_or(0)));

    let start = (offset as usize).min(ordered.len());
    let end = (start + size as usize).min(ordered.len());
    Ok(ordered[start..end].to_vec())
}

/// Count scrobbles per visible song for the given user and optional cutoff,
/// ordered by play count and then recency.
pub async fn list_frequent_song_aggregates(
    database: &Database,
    user_id: i64,
    size: i64,
    offset: i64,
    since: Option<DateTime<Utc>>,
) -> Result<Vec<FrequentSongAggregate>> {
    use sea_orm::sea_query::Alias;

    let folder_ids = users::get_enabled_accessible_music_folder_ids(database, user_id).await?;
    if folder_ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut query = entity::scrobbles::Entity::find()
        .select_only()
        .column_as(entity::scrobbles::Column::SongId, "song_id")
        .expr_as(
            Expr::col((entity::scrobbles::Entity, entity::scrobbles::Column::Id))
                .count()
                .cast_as("BIGINT"),
            "play_count",
        )
        .expr_as(entity::scrobbles::Column::PlayedAt.max(), "last_played")
        .join(
            JoinType::InnerJoin,
            entity::scrobbles::Relation::Songs.def(),
        )
        .filter(entity::scrobbles::Column::UserId.eq(user_id))
        .filter(entity::scrobbles::Column::Submission.eq(true))
        .filter(entity::scrobbles::Column::PlayedAt.is_not_null())
        .filter(entity::songs::Column::MarkedForDeletionAt.is_null())
        .filter(entity::songs::Column::MusicFolderId.is_in(folder_ids.iter().copied()))
        .filter(sea_orm::sea_query::Expr::cust(
            crate::db::repo::podcasts::not_podcast_song_sql("songs.id"),
        ))
        .group_by(entity::scrobbles::Column::SongId)
        .order_by_desc(Expr::col(Alias::new("play_count")))
        .order_by_desc(Expr::col(Alias::new("last_played")))
        .limit(size as u64)
        .offset(offset as u64);

    if let Some(since) = since {
        query = query.filter(entity::scrobbles::Column::PlayedAt.gte(since.fixed_offset()));
    }

    query
        .into_model::<FrequentSongAggregate>()
        .all(database.conn())
        .await
        .map_err(Into::into)
}

pub async fn count_frequent_songs(
    database: &Database,
    user_id: i64,
    since: Option<DateTime<Utc>>,
) -> Result<i64> {
    use sea_orm::sea_query::Func;

    let folder_ids = users::get_enabled_accessible_music_folder_ids(database, user_id).await?;
    if folder_ids.is_empty() {
        return Ok(0);
    }

    let mut query = entity::scrobbles::Entity::find()
        .select_only()
        .expr(Func::count_distinct(Expr::col((
            entity::scrobbles::Entity,
            entity::scrobbles::Column::SongId,
        ))))
        .join(
            JoinType::InnerJoin,
            entity::scrobbles::Relation::Songs.def(),
        )
        .filter(entity::scrobbles::Column::UserId.eq(user_id))
        .filter(entity::scrobbles::Column::Submission.eq(true))
        .filter(entity::scrobbles::Column::PlayedAt.is_not_null())
        .filter(entity::songs::Column::MarkedForDeletionAt.is_null())
        .filter(entity::songs::Column::MusicFolderId.is_in(folder_ids.iter().copied()))
        .filter(sea_orm::sea_query::Expr::cust(
            crate::db::repo::podcasts::not_podcast_song_sql("songs.id"),
        ));

    if let Some(since) = since {
        query = query.filter(entity::scrobbles::Column::PlayedAt.gte(since.fixed_offset()));
    }

    let value = query.into_tuple::<i64>().one(database.conn()).await?;
    Ok(value.unwrap_or(0))
}

/// Aggregate scrobbles grouped by album id for albums visible to the user,
/// sort by most recent scrobble descending, and paginate. Only albums with at
/// least one scrobble are returned.
pub async fn list_recent_albums_for_user(
    database: &Database,
    user_id: i64,
    size: i64,
    offset: i64,
) -> Result<Vec<RecentAlbum>> {
    let visible_ids = visible_album_ids_for_user(database, user_id).await?;
    if visible_ids.is_empty() {
        return Ok(Vec::new());
    }

    #[derive(FromQueryResult)]
    struct Row {
        album_id: String,
        last_played: Option<DateTime<FixedOffset>>,
    }

    let rows = entity::scrobbles::Entity::find()
        .select_only()
        .column_as(entity::songs::Column::AlbumId, "album_id")
        .expr_as(
            Expr::col((
                entity::scrobbles::Entity,
                entity::scrobbles::Column::PlayedAt,
            ))
            .max(),
            "last_played",
        )
        .join(
            JoinType::InnerJoin,
            entity::scrobbles::Relation::Songs.def(),
        )
        .filter(entity::scrobbles::Column::UserId.eq(user_id))
        .filter(entity::songs::Column::AlbumId.is_in(visible_ids))
        .filter(sea_orm::sea_query::Expr::cust(
            crate::db::repo::podcasts::not_podcast_song_sql("songs.id"),
        ))
        .group_by(entity::songs::Column::AlbumId)
        .into_model::<Row>()
        .all(database.conn())
        .await?;

    let mut rows: Vec<RecentAlbum> = rows
        .into_iter()
        .filter_map(|r| {
            r.last_played.map(|dt| RecentAlbum {
                album_id: r.album_id,
                last_played: dt.with_timezone(&Utc),
            })
        })
        .collect();

    rows.sort_by_key(|a| std::cmp::Reverse(a.last_played));

    let start = (offset as usize).min(rows.len());
    let end = (start + size as usize).min(rows.len());
    Ok(rows[start..end].to_vec())
}

/// Count distinct albums with at least one scrobble in the user's visible
/// library.
pub async fn count_recent_albums_for_user(database: &Database, user_id: i64) -> Result<i64> {
    let visible_ids = visible_album_ids_for_user(database, user_id).await?;
    if visible_ids.is_empty() {
        return Ok(0);
    }

    let result = entity::scrobbles::Entity::find()
        .select_only()
        .expr_as(
            Expr::col(entity::songs::Column::AlbumId)
                .count_distinct()
                .cast_as("BIGINT"),
            "count",
        )
        .join(
            JoinType::InnerJoin,
            entity::scrobbles::Relation::Songs.def(),
        )
        .filter(entity::scrobbles::Column::UserId.eq(user_id))
        .filter(entity::songs::Column::AlbumId.is_in(visible_ids))
        .filter(sea_orm::sea_query::Expr::cust(
            crate::db::repo::podcasts::not_podcast_song_sql("songs.id"),
        ))
        .into_tuple::<i64>()
        .one(database.conn())
        .await?
        .unwrap_or(0);

    Ok(result)
}

#[derive(Debug, Clone, FromQueryResult)]
pub struct ForgottenFavoriteSongSummary {
    pub song_id: String,
    pub play_count: i64,
    pub last_played: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgottenFavoriteSort {
    Seeded(String),
    Name,
    Artist,
    Album,
    Year,
    Duration,
    DateAdded,
    PlayCount,
    LastPlayed,
}

fn forgotten_favorite_query(
    user_id: i64,
    min_plays: i64,
    cutoff: DateTime<Utc>,
    filter: Option<&str>,
    folder_ids: &[i64],
) -> sea_orm::Select<entity::scrobbles::Entity> {
    use entity::scrobbles::Column as Scrobble;
    use entity::songs::Column as Song;

    let mut query = entity::scrobbles::Entity::find()
        .select_only()
        .column(Scrobble::SongId)
        .expr_as(
            Expr::col((entity::scrobbles::Entity, Scrobble::PlayCount))
                .sum()
                .cast_as("BIGINT"),
            "play_count",
        )
        .expr_as(
            Expr::col((entity::scrobbles::Entity, Scrobble::PlayedAt)).max(),
            "last_played",
        )
        .join(
            JoinType::InnerJoin,
            entity::scrobbles::Relation::Songs.def(),
        )
        .join(JoinType::InnerJoin, entity::songs::Relation::Artists.def())
        .join(JoinType::LeftJoin, entity::songs::Relation::Albums.def())
        .filter(Scrobble::UserId.eq(user_id))
        .filter(Scrobble::Submission.eq(true))
        .filter(Song::MarkedForDeletionAt.is_null())
        .filter(Song::MusicFolderId.is_in(folder_ids.iter().copied()))
        .filter(sea_orm::sea_query::Expr::cust(
            crate::db::repo::podcasts::not_podcast_song_sql("songs.id"),
        ))
        .group_by(Scrobble::SongId)
        .having(
            Expr::col((entity::scrobbles::Entity, Scrobble::PlayCount))
                .sum()
                .gte(min_plays),
        )
        // Imported scrobbles intentionally have no played_at timestamp. They
        // are still forgotten favorites when the user has never played the
        // song after importing it, so NULL must qualify alongside old dates.
        .having(
            Condition::any()
                .add(
                    Expr::col((entity::scrobbles::Entity, Scrobble::PlayedAt))
                        .max()
                        .is_null(),
                )
                .add(
                    Expr::col((entity::scrobbles::Entity, Scrobble::PlayedAt))
                        .max()
                        .lte(cutoff),
                ),
        );

    if let Some(filter) = filter.filter(|value| !value.trim().is_empty()) {
        let pattern = format!("%{}%", filter.to_lowercase());
        query = query.filter(
            Condition::any()
                .add(
                    Expr::expr(sea_orm::sea_query::Func::lower(Expr::col((
                        entity::songs::Entity,
                        Song::Title,
                    ))))
                    .like(pattern.clone()),
                )
                .add(
                    Expr::expr(sea_orm::sea_query::Func::lower(Expr::col((
                        entity::artists::Entity,
                        entity::artists::Column::Name,
                    ))))
                    .like(pattern.clone()),
                )
                .add(
                    Expr::expr(sea_orm::sea_query::Func::lower(Expr::col((
                        entity::albums::Entity,
                        entity::albums::Column::Name,
                    ))))
                    .like(pattern),
                ),
        );
    }
    query
}

fn order_forgotten_favorite_query(
    database: &Database,
    mut query: sea_orm::Select<entity::scrobbles::Entity>,
    sort: &ForgottenFavoriteSort,
    descending: bool,
) -> sea_orm::Select<entity::scrobbles::Entity> {
    use entity::scrobbles::Column as Scrobble;
    use entity::songs::Column as Song;

    let order = if descending { Order::Desc } else { Order::Asc };
    query = match sort {
        ForgottenFavoriteSort::Seeded(pivot) => query.order_by(
            Expr::col((entity::scrobbles::Entity, Scrobble::SongId)).gte(pivot.clone()),
            Order::Desc,
        ),
        ForgottenFavoriteSort::Name => query.order_by(
            case_insensitive_order(database.sea_backend(), (entity::songs::Entity, Song::Title)),
            order.clone(),
        ),
        ForgottenFavoriteSort::Artist => query.order_by(
            case_insensitive_order(
                database.sea_backend(),
                (entity::artists::Entity, entity::artists::Column::Name),
            ),
            order.clone(),
        ),
        ForgottenFavoriteSort::Album => query.order_by(
            case_insensitive_order(
                database.sea_backend(),
                (entity::albums::Entity, entity::albums::Column::Name),
            ),
            order.clone(),
        ),
        ForgottenFavoriteSort::Year => query.order_by(
            Expr::col((entity::songs::Entity, Song::Year)).if_null(0),
            order.clone(),
        ),
        ForgottenFavoriteSort::Duration => query.order_by(
            Expr::col((entity::songs::Entity, Song::Duration)),
            order.clone(),
        ),
        ForgottenFavoriteSort::DateAdded => query.order_by(
            Expr::col((entity::songs::Entity, Song::CreatedAt)),
            order.clone(),
        ),
        ForgottenFavoriteSort::PlayCount => query.order_by(
            Expr::col((entity::scrobbles::Entity, Scrobble::PlayCount)).sum(),
            order.clone(),
        ),
        ForgottenFavoriteSort::LastPlayed => query.order_by(
            Expr::col((entity::scrobbles::Entity, Scrobble::PlayedAt)).max(),
            order.clone(),
        ),
    };
    let id_order = if matches!(sort, ForgottenFavoriteSort::Seeded(_)) {
        Order::Asc
    } else {
        order
    };
    query.order_by(Scrobble::SongId, id_order)
}

#[allow(clippy::too_many_arguments)]
pub async fn page_forgotten_favorite_song_summaries(
    database: &Database,
    user_id: i64,
    min_plays: i64,
    cutoff: DateTime<Utc>,
    filter: Option<&str>,
    sort: ForgottenFavoriteSort,
    descending: bool,
    offset: u64,
    limit: u64,
) -> Result<(Vec<ForgottenFavoriteSongSummary>, i64)> {
    let folder_ids = users::get_enabled_accessible_music_folder_ids(database, user_id).await?;
    if folder_ids.is_empty() {
        return Ok((Vec::new(), 0));
    }

    let base = forgotten_favorite_query(user_id, min_plays, cutoff, filter, &folder_ids);
    let total = base.clone().count(database.conn()).await? as i64;
    let rows = order_forgotten_favorite_query(database, base, &sort, descending)
        .offset(offset)
        .limit(limit)
        .into_model::<ForgottenFavoriteSongSummary>()
        .all(database.conn())
        .await?;
    Ok((rows, total))
}

fn id_backed_continue_listening_source_condition() -> Condition {
    Condition::all()
        .add(
            Expr::col((
                entity::scrobbles::Entity,
                entity::scrobbles::Column::QueueSourceType,
            ))
            .is_in(ID_BACKED_CONTINUE_LISTENING_SOURCE_TYPES),
        )
        .add(
            Expr::col((
                entity::scrobbles::Entity,
                entity::scrobbles::Column::QueueSourceId,
            ))
            .is_not_null(),
        )
}

fn singleton_continue_listening_source_condition() -> Condition {
    Condition::all().add(
        Expr::col((
            entity::scrobbles::Entity,
            entity::scrobbles::Column::QueueSourceType,
        ))
        .is_in(SINGLETON_CONTINUE_LISTENING_SOURCE_TYPES),
    )
}

/// Build a sea_query expression evaluating to the continue-listening source
/// type for a scrobble row. Playlists / smart playlists / song-radio / album-list queue
/// sources keep their original type when they have an id; stable singleton
/// sources like favorites and history become one source entry. Everything else
/// falls back to album.
fn continue_listening_source_type_expr() -> SimpleExpr {
    let queue_source_type = SimpleExpr::from(Expr::col((
        entity::scrobbles::Entity,
        entity::scrobbles::Column::QueueSourceType,
    )));

    CaseStatement::new()
        .case(
            id_backed_continue_listening_source_condition(),
            queue_source_type.clone(),
        )
        .case(
            singleton_continue_listening_source_condition(),
            queue_source_type,
        )
        .finally(Expr::value("album"))
        .into()
}

/// Build a sea_query expression evaluating to the continue-listening source id
/// for a scrobble row. Singleton sources synthesize their id from the source
/// type so rows with no natural id still group together.
fn continue_listening_source_id_expr() -> SimpleExpr {
    CaseStatement::new()
        .case(
            id_backed_continue_listening_source_condition(),
            SimpleExpr::from(Expr::col((
                entity::scrobbles::Entity,
                entity::scrobbles::Column::QueueSourceId,
            ))),
        )
        .case(
            singleton_continue_listening_source_condition(),
            SimpleExpr::from(Expr::col((
                entity::scrobbles::Entity,
                entity::scrobbles::Column::QueueSourceType,
            ))),
        )
        .finally(SimpleExpr::from(Expr::col((
            entity::songs::Entity,
            entity::songs::Column::AlbumId,
        ))))
        .into()
}

/// Base select grouping scrobbles by the CASE-derived source key for the
/// continue-listening feed. We wrap the CASE projections in a derived table so
/// the outer `GROUP BY` references simple column aliases, which both SQLite
/// and Postgres accept.
fn continue_listening_subquery(user_id: i64) -> sea_orm::sea_query::SelectStatement {
    use sea_orm::sea_query::{Alias, Query as SqQuery};

    let source_type_expr = continue_listening_source_type_expr();
    let source_id_expr = continue_listening_source_id_expr();

    let mut inner = SqQuery::select();
    inner
        .expr_as(source_type_expr, Alias::new("source_type"))
        .expr_as(source_id_expr, Alias::new("source_id"))
        .expr_as(
            Expr::col((
                entity::scrobbles::Entity,
                entity::scrobbles::Column::PlayedAt,
            )),
            Alias::new("played_at"),
        )
        .from(entity::scrobbles::Entity)
        .inner_join(
            entity::songs::Entity,
            Expr::col((entity::scrobbles::Entity, entity::scrobbles::Column::SongId))
                .equals((entity::songs::Entity, entity::songs::Column::Id)),
        )
        .inner_join(
            entity::music_folders::Entity,
            Expr::col((entity::songs::Entity, entity::songs::Column::MusicFolderId)).equals((
                entity::music_folders::Entity,
                entity::music_folders::Column::Id,
            )),
        )
        .inner_join(
            entity::user_library_access::Entity,
            Expr::col((
                entity::user_library_access::Entity,
                entity::user_library_access::Column::MusicFolderId,
            ))
            .equals((
                entity::music_folders::Entity,
                entity::music_folders::Column::Id,
            )),
        )
        .and_where(entity::scrobbles::Column::UserId.eq(user_id))
        // Continue-listening entries require a real playback timestamp. Imported
        // play-count summary rows can have `played_at = NULL`; PostgreSQL sorts
        // those first for `ORDER BY last_played DESC`, which can otherwise make
        // paginated pages contain only rows that are later dropped by the API.
        .and_where(entity::scrobbles::Column::PlayedAt.is_not_null())
        .and_where(entity::music_folders::Column::Enabled.eq(true))
        .and_where(entity::user_library_access::Column::UserId.eq(user_id))
        .and_where(
            Expr::expr(
                Expr::col((
                    entity::scrobbles::Entity,
                    entity::scrobbles::Column::QueueSourceType,
                ))
                .if_null(""),
            )
            .is_not_in(["continueListening", "search", "other"]),
        );

    let mut outer = SqQuery::select();
    outer
        .expr(Expr::col(Alias::new("source_type")))
        .expr(Expr::col(Alias::new("source_id")))
        .expr_as(
            Expr::col(Alias::new("played_at")).max(),
            Alias::new("last_played"),
        )
        .from_subquery(inner, Alias::new("src"))
        .add_group_by([
            SimpleExpr::from(Expr::col(Alias::new("source_type"))),
            SimpleExpr::from(Expr::col(Alias::new("source_id"))),
        ]);
    outer
}

/// Fetch continue-listening source rows ordered by last played descending.
pub async fn list_continue_listening_sources(
    database: &Database,
    user_id: i64,
    size: i64,
    offset: i64,
) -> Result<Vec<ContinueListeningSource>> {
    use sea_orm::sea_query::{Alias, Order as SqOrder};

    #[derive(FromQueryResult)]
    struct Row {
        source_type: String,
        source_id: Option<String>,
        last_played: Option<DateTime<FixedOffset>>,
    }

    let mut stmt = continue_listening_subquery(user_id);
    stmt.order_by(Alias::new("last_played"), SqOrder::Desc)
        .limit(size as u64)
        .offset(offset as u64);

    let backend = database.conn().get_database_backend();
    let sql = backend.build(&stmt);
    let rows = Row::find_by_statement(sql).all(database.conn()).await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let source_id = row.source_id?;
            let last_played = row.last_played?;

            Some(ContinueListeningSource {
                source_type: row.source_type,
                source_id,
                last_played: last_played.with_timezone(&Utc),
            })
        })
        .collect())
}

/// Count of distinct continue-listening sources for the user.
pub async fn count_continue_listening_sources(database: &Database, user_id: i64) -> Result<i64> {
    use sea_orm::sea_query::{Alias, Asterisk, Query as SqQuery};

    #[derive(FromQueryResult)]
    struct Row {
        count: i64,
    }

    let mut stmt = SqQuery::select();
    stmt.expr_as(Expr::col(Asterisk).count(), Alias::new("count"))
        .from_subquery(continue_listening_subquery(user_id), Alias::new("sources"))
        .and_where(Expr::col((Alias::new("sources"), Alias::new("source_id"))).is_not_null());
    let backend = database.conn().get_database_backend();
    let sql = backend.build(&stmt);
    Ok(Row::find_by_statement(sql)
        .one(database.conn())
        .await?
        .map(|row| row.count)
        .unwrap_or(0))
}

/// Fetch the minimal playlist summary (id, name, song_count, total duration)
/// for each of the requested playlist ids.
pub async fn list_playlist_summaries(
    database: &Database,
    ids: &[String],
) -> Result<Vec<PlaylistSummary>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    #[derive(FromQueryResult)]
    struct Row {
        id: String,
        name: String,
        song_count: i64,
        duration: i64,
    }

    let rows = entity::playlists::Entity::find()
        .select_only()
        .column(entity::playlists::Column::Id)
        .column(entity::playlists::Column::Name)
        .column(entity::playlists::Column::SongCount)
        .column(entity::playlists::Column::Duration)
        .filter(entity::playlists::Column::Id.is_in(ids.iter().cloned()))
        .into_model::<Row>()
        .all(database.conn())
        .await?;

    Ok(rows
        .into_iter()
        .map(|r| PlaylistSummary {
            id: r.id,
            name: r.name,
            song_count: r.song_count,
            duration: r.duration,
        })
        .collect())
}

/// Fetch minimal (id, name) rows for the requested smart playlist ids.
pub async fn list_smart_playlist_named_ids(
    database: &Database,
    ids: &[String],
) -> Result<Vec<NamedId>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let rows = entity::smart_playlists::Entity::find()
        .select_only()
        .column(entity::smart_playlists::Column::Id)
        .column(entity::smart_playlists::Column::Name)
        .filter(entity::smart_playlists::Column::Id.is_in(ids.iter().cloned()))
        .into_tuple::<(String, String)>()
        .all(database.conn())
        .await?;

    Ok(rows
        .into_iter()
        .map(|(id, name)| NamedId { id, name })
        .collect())
}
