//! Listening-session queries for the Ferrotune admin API basic flows.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sea_orm::sea_query::Expr;
use sea_orm::ExprTrait;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, FromQueryResult, PaginatorTrait,
    QueryFilter, QuerySelect,
};

use crate::db::entity;
use crate::db::models::Song;
use crate::db::Database;
use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy)]
pub struct ListeningStatsSummary {
    pub total_seconds: i64,
    pub session_count: i64,
    pub unique_songs: i64,
    pub skip_count: i64,
    pub scrobble_count: i64,
}

#[derive(Debug, FromQueryResult)]
struct CountRow {
    count: i64,
}

#[derive(Debug, FromQueryResult)]
struct SumRow {
    total: Option<i64>,
}

fn duration_seconds_to_i32(duration_seconds: i64) -> Result<i32> {
    i32::try_from(duration_seconds)
        .map_err(|_| Error::InvalidRequest("duration_seconds is out of range".to_string()))
}

fn listening_sessions_for_period(
    user_id: i64,
    start: Option<DateTime<Utc>>,
) -> sea_orm::Select<entity::listening_sessions::Entity> {
    let mut query = entity::listening_sessions::Entity::find()
        .filter(entity::listening_sessions::Column::UserId.eq(user_id))
        .filter(sea_orm::sea_query::Expr::cust(
            crate::db::repo::podcasts::not_podcast_song_sql("listening_sessions.song_id"),
        ));

    if let Some(start) = start {
        query =
            query.filter(entity::listening_sessions::Column::ListenedAt.gte(start.fixed_offset()));
    }

    query
}

fn scrobbles_for_period(
    user_id: i64,
    start: Option<DateTime<Utc>>,
) -> sea_orm::Select<entity::scrobbles::Entity> {
    let mut query = entity::scrobbles::Entity::find()
        .filter(entity::scrobbles::Column::UserId.eq(user_id))
        .filter(entity::scrobbles::Column::Submission.eq(true))
        .filter(sea_orm::sea_query::Expr::cust(
            crate::db::repo::podcasts::not_podcast_song_sql("scrobbles.song_id"),
        ));

    if let Some(start) = start {
        query = query.filter(entity::scrobbles::Column::PlayedAt.gte(start.fixed_offset()));
    }

    query
}

/// SQL for the seconds a user spent listening to a song: `song` is the alias of
/// the `songs` row, `user` an expression for the user id.
///
/// One session counts for at most twice the song's length. Clients used to keep
/// counting while a tab slept or a stream hung, and a few such sessions (hours
/// on a three-minute song) would otherwise outrank everything.
pub fn listening_seconds_sql(song: &str, user: &str) -> String {
    format!(
        "CAST((SELECT COALESCE(SUM(CASE WHEN {song}.duration > 0 \
         AND ls.duration_seconds > 2 * {song}.duration \
         THEN 2 * {song}.duration ELSE ls.duration_seconds END), 0) \
         FROM listening_sessions ls \
         WHERE ls.song_id = {song}.id AND ls.user_id = {user}) AS BIGINT)"
    )
}

/// Days the "recent plays" and "recent listening time" sorts look back.
pub const RECENT_STATS_DAYS: i64 = 30;

/// SQL condition: the timestamp `column` lies within the last
/// [`RECENT_STATS_DAYS`] days.
fn recent_cutoff_sql(backend: sea_orm::DbBackend, column: &str) -> String {
    match backend {
        sea_orm::DbBackend::Postgres => {
            format!("{column} >= NOW() - INTERVAL '{RECENT_STATS_DAYS} days'")
        }
        _ => format!("julianday({column}) >= julianday('now', '-{RECENT_STATS_DAYS} days')"),
    }
}

/// SQL for a user's plays (submitted scrobbles) of a song within the last
/// [`RECENT_STATS_DAYS`] days; arguments as in [`listening_seconds_sql`].
pub fn recent_play_count_sql(backend: sea_orm::DbBackend, song: &str, user: &str) -> String {
    format!(
        "CAST((SELECT COALESCE(SUM(sc.play_count), 0) FROM scrobbles sc \
         WHERE sc.song_id = {song}.id AND sc.user_id = {user} \
         AND sc.submission = TRUE AND {}) AS BIGINT)",
        recent_cutoff_sql(backend, "sc.played_at")
    )
}

/// SQL for the seconds a user listened to a song within the last
/// [`RECENT_STATS_DAYS`] days, capped per session like
/// [`listening_seconds_sql`].
pub fn recent_listening_seconds_sql(backend: sea_orm::DbBackend, song: &str, user: &str) -> String {
    format!(
        "CAST((SELECT COALESCE(SUM(CASE WHEN {song}.duration > 0 \
         AND ls.duration_seconds > 2 * {song}.duration \
         THEN 2 * {song}.duration ELSE ls.duration_seconds END), 0) \
         FROM listening_sessions ls \
         WHERE ls.song_id = {song}.id AND ls.user_id = {user} AND {}) AS BIGINT)",
        recent_cutoff_sql(backend, "ls.listened_at")
    )
}

/// Which recent statistic [`recent_stats_map`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecentStat {
    Plays,
    ListeningSeconds,
}

impl RecentStat {
    /// The sort field name clients send for this statistic.
    pub fn from_sort_field(field: &str) -> Option<Self> {
        match field {
            "recentPlays" => Some(Self::Plays),
            "recentListeningTime" => Some(Self::ListeningSeconds),
            _ => None,
        }
    }

    pub fn sql(self, backend: sea_orm::DbBackend, song: &str, user: &str) -> String {
        match self {
            Self::Plays => recent_play_count_sql(backend, song, user),
            Self::ListeningSeconds => recent_listening_seconds_sql(backend, song, user),
        }
    }
}

/// A recent statistic per song id, for in-memory sorts (e.g. playlist queues).
pub async fn recent_stats_map(
    database: &Database,
    user_id: i64,
    song_ids: &[String],
    stat: RecentStat,
) -> Result<HashMap<String, i64>> {
    if song_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut map = HashMap::new();
    for chunk in song_ids.chunks(500) {
        let rows = entity::songs::Entity::find()
            .select_only()
            .column(entity::songs::Column::Id)
            .column_as(
                Expr::cust(stat.sql(database.sea_backend(), "songs", &user_id.to_string())),
                "value",
            )
            .filter(entity::songs::Column::Id.is_in(chunk.iter().cloned()))
            .into_tuple::<(String, i64)>()
            .all(database.conn())
            .await?;
        map.extend(rows);
    }
    Ok(map)
}

/// Listening seconds per song, for the songs `user_id` has listened to.
pub async fn song_listening_seconds_map(
    database: &Database,
    user_id: i64,
    song_ids: &[String],
) -> Result<HashMap<String, i64>> {
    if song_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let rows = entity::songs::Entity::find()
        .select_only()
        .column(entity::songs::Column::Id)
        .column_as(
            Expr::cust(listening_seconds_sql("songs", &user_id.to_string())),
            "listening_seconds",
        )
        .filter(entity::songs::Column::Id.is_in(song_ids.iter().cloned()))
        .into_tuple::<(String, i64)>()
        .all(database.conn())
        .await?;

    Ok(rows
        .into_iter()
        .filter(|(_, seconds)| *seconds > 0)
        .collect())
}

/// Fills `listening_seconds` on `songs` for `user_id`.
pub async fn attach_song_listening_time(
    database: &Database,
    user_id: i64,
    songs: &mut [Song],
) -> Result<()> {
    let song_ids = songs.iter().map(|song| song.id.clone()).collect::<Vec<_>>();
    let seconds = song_listening_seconds_map(database, user_id, &song_ids).await?;
    for song in songs {
        song.listening_seconds = seconds.get(&song.id).copied();
    }
    Ok(())
}

pub async fn song_exists(database: &Database, song_id: &str) -> Result<bool> {
    Ok(entity::songs::Entity::find_by_id(song_id.to_string())
        .select_only()
        .column(entity::songs::Column::Id)
        .into_tuple::<String>()
        .one(database.conn())
        .await?
        .is_some())
}

pub async fn update_listening_session(
    database: &Database,
    session_id: i64,
    user_id: i64,
    song_id: &str,
    duration_seconds: i64,
    skipped: bool,
) -> Result<bool> {
    let duration_seconds = duration_seconds_to_i32(duration_seconds)?;

    let result = entity::listening_sessions::Entity::update_many()
        .col_expr(
            entity::listening_sessions::Column::DurationSeconds,
            Expr::value(duration_seconds),
        )
        .col_expr(
            entity::listening_sessions::Column::Skipped,
            Expr::value(skipped),
        )
        .filter(entity::listening_sessions::Column::Id.eq(session_id))
        .filter(entity::listening_sessions::Column::UserId.eq(user_id))
        .filter(entity::listening_sessions::Column::SongId.eq(song_id))
        .exec(database.conn())
        .await?;

    Ok(result.rows_affected > 0)
}

/// The session `user_id` logged for a play of `song_id` that began at `started_at`.
pub async fn find_listening_session(
    database: &Database,
    user_id: i64,
    song_id: &str,
    started_at: DateTime<Utc>,
) -> Result<Option<i64>> {
    Ok(entity::listening_sessions::Entity::find()
        .select_only()
        .column(entity::listening_sessions::Column::Id)
        .filter(entity::listening_sessions::Column::UserId.eq(user_id))
        .filter(entity::listening_sessions::Column::SongId.eq(song_id))
        .filter(entity::listening_sessions::Column::ListenedAt.eq(started_at.fixed_offset()))
        .into_tuple::<i64>()
        .one(database.conn())
        .await?)
}

pub async fn create_listening_session(
    database: &Database,
    user_id: i64,
    song_id: &str,
    duration_seconds: i64,
    skipped: bool,
    listened_at: DateTime<Utc>,
) -> Result<i64> {
    let duration_seconds = duration_seconds_to_i32(duration_seconds)?;

    let inserted = entity::listening_sessions::ActiveModel {
        user_id: Set(user_id),
        song_id: Set(song_id.to_string()),
        duration_seconds: Set(duration_seconds),
        skipped: Set(skipped),
        listened_at: Set(listened_at.fixed_offset()),
        ..Default::default()
    }
    .insert(database.conn())
    .await?;

    Ok(inserted.id)
}

pub async fn get_listening_stats_for_period(
    database: &Database,
    user_id: i64,
    start: Option<DateTime<Utc>>,
) -> Result<ListeningStatsSummary> {
    let session_count = listening_sessions_for_period(user_id, start)
        .count(database.conn())
        .await? as i64;

    let unique_songs = listening_sessions_for_period(user_id, start)
        .select_only()
        .column_as(
            Expr::col(entity::listening_sessions::Column::SongId).count_distinct(),
            "count",
        )
        .into_model::<CountRow>()
        .one(database.conn())
        .await?
        .map(|row| row.count)
        .unwrap_or(0);

    let skip_count = listening_sessions_for_period(user_id, start)
        .filter(entity::listening_sessions::Column::Skipped.eq(true))
        .count(database.conn())
        .await? as i64;

    let total_seconds = listening_sessions_for_period(user_id, start)
        .select_only()
        .column_as(
            Expr::col(entity::listening_sessions::Column::DurationSeconds)
                .sum()
                .cast_as("BIGINT"),
            "total",
        )
        .into_model::<SumRow>()
        .one(database.conn())
        .await?
        .and_then(|row| row.total)
        .unwrap_or(0);

    let scrobble_count = scrobbles_for_period(user_id, start)
        .select_only()
        .column_as(
            Expr::col(entity::scrobbles::Column::PlayCount)
                .sum()
                .cast_as("BIGINT"),
            "total",
        )
        .into_model::<SumRow>()
        .one(database.conn())
        .await?
        .and_then(|row| row.total)
        .unwrap_or(0);

    Ok(ListeningStatsSummary {
        total_seconds,
        session_count,
        unique_songs,
        skip_count,
        scrobble_count,
    })
}

pub async fn fetch_song_play_starts_rows(
    database: &Database,
    user_id: Option<i64>,
    song_ids: &[String],
) -> Result<Vec<(String, i64)>> {
    if song_ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut query = entity::playback_starts::Entity::find()
        .select_only()
        .column(entity::playback_starts::Column::SongId)
        .column_as(
            Expr::col(entity::playback_starts::Column::Id)
                .count()
                .cast_as("BIGINT"),
            "play_starts",
        )
        .filter(entity::playback_starts::Column::SongId.is_in(song_ids.iter().cloned()));

    if let Some(user_id) = user_id {
        query = query.filter(entity::playback_starts::Column::UserId.eq(user_id));
    }

    let rows = query
        .group_by(entity::playback_starts::Column::SongId)
        .into_tuple::<(String, i64)>()
        .all(database.conn())
        .await?;

    Ok(rows)
}

#[allow(clippy::too_many_arguments)]
pub async fn create_playback_start(
    database: &Database,
    user_id: i64,
    song_id: &str,
    session_id: Option<&str>,
    source_type: Option<&str>,
    source_id: Option<&str>,
    client_name: Option<&str>,
    trigger_type: Option<&str>,
    explicit_start: bool,
) -> Result<i64> {
    let inserted = entity::playback_starts::ActiveModel {
        user_id: Set(user_id),
        song_id: Set(song_id.to_string()),
        session_id: Set(session_id.map(|s| s.to_string())),
        source_type: Set(source_type.map(|s| s.to_string())),
        source_id: Set(source_id.map(|s| s.to_string())),
        client_name: Set(client_name.map(|s| s.to_string())),
        trigger_type: Set(trigger_type.map(|s| s.to_string())),
        started_at: Set(Utc::now().fixed_offset()),
        explicit_start: Set(explicit_start),
        ..Default::default()
    }
    .insert(database.conn())
    .await?;

    Ok(inserted.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::repo::browse::{page_artist_songs_for_user, CollectionSongSort};
    use chrono::TimeZone;

    async fn setup_database() -> Database {
        let database = Database::new_sqlite_in_memory()
            .await
            .expect("create sqlite memory db");
        for user_id in [1, 2] {
            entity::users::ActiveModel {
                id: Set(user_id),
                username: Set(format!("listener-{user_id}")),
                password_hash: Set("x".to_string()),
                is_admin: Set(false),
                ..Default::default()
            }
            .insert(database.conn())
            .await
            .expect("insert user");
        }
        let folder = entity::music_folders::ActiveModel {
            name: Set("Music".to_string()),
            path: Set("/music".to_string()),
            enabled: Set(true),
            ..Default::default()
        }
        .insert(database.conn())
        .await
        .expect("insert folder");
        entity::user_library_access::ActiveModel {
            user_id: Set(1),
            music_folder_id: Set(folder.id),
            ..Default::default()
        }
        .insert(database.conn())
        .await
        .expect("grant access");
        entity::artists::ActiveModel {
            id: Set("artist-1".to_string()),
            name: Set("Test Artist".to_string()),
            ..Default::default()
        }
        .insert(database.conn())
        .await
        .expect("insert artist");
        for song_id in ["looped", "played", "unheard"] {
            entity::songs::ActiveModel {
                id: Set(song_id.to_string()),
                title: Set(song_id.to_string()),
                artist_id: Set("artist-1".to_string()),
                music_folder_id: Set(Some(folder.id)),
                duration: Set(200),
                file_path: Set(format!("{song_id}.mp3")),
                file_size: Set(0),
                file_format: Set("mp3".to_string()),
                ..Default::default()
            }
            .insert(database.conn())
            .await
            .expect("insert song");
        }
        database
    }

    #[tokio::test]
    async fn songs_sort_by_listening_time_with_runaway_sessions_capped() {
        let database = setup_database().await;
        let start = Utc.with_ymd_and_hms(2026, 5, 1, 12, 0, 0).unwrap();
        // A session that kept counting for hours is worth two full plays.
        create_listening_session(&database, 1, "looped", 50_000, false, start)
            .await
            .unwrap();
        for play in 0..3 {
            create_listening_session(
                &database,
                1,
                "played",
                180,
                false,
                start + chrono::Duration::minutes(10 * play),
            )
            .await
            .unwrap();
        }
        // Another user's listening doesn't count.
        create_listening_session(&database, 2, "unheard", 200, false, start)
            .await
            .unwrap();

        let page = page_artist_songs_for_user(
            &database,
            "artist-1",
            1,
            None,
            CollectionSongSort::ListeningTime,
            true,
            0,
            10,
        )
        .await
        .unwrap();
        assert_eq!(
            page.songs
                .iter()
                .map(|song| (song.id.as_str(), song.listening_seconds))
                .collect::<Vec<_>>(),
            [
                ("played", Some(540)),
                ("looped", Some(400)),
                ("unheard", None)
            ]
        );
    }
}
