//! Smart playlist management endpoints for the Ferrotune Admin API.
//!
//! Smart playlists are dynamic playlists that automatically include songs
//! matching specified filter rules. Songs are materialized at query time.

use crate::api::auth::FerrotuneAuthenticatedUser;
use crate::api::common::utils::format_datetime_iso_ms;
use crate::api::AppState;
use crate::db::models::SmartPlaylist;
use crate::db::repo::listening::RecentStat;
use crate::db::Database;
use crate::error::{Error, FerrotuneApiResult};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use chrono::{DateTime, Utc};
use sea_orm::Value;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use ts_rs::TS;
use uuid::Uuid;

// ============================================================================
// Request/Response Types
// ============================================================================

/// Response containing a list of smart playlists
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct SmartPlaylistsResponse {
    pub smart_playlists: Vec<SmartPlaylistInfo>,
}

/// Information about a single smart playlist
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct SmartPlaylistInfo {
    pub id: String,
    pub name: String,
    pub comment: Option<String>,
    pub is_public: bool,
    pub rules: SmartPlaylistRulesApi,
    pub sort_field: Option<String>,
    pub sort_direction: Option<String>,
    #[ts(type = "number | null")]
    pub max_songs: Option<i64>,
    /// Optional folder ID for organizing smart playlists
    pub folder_id: Option<String>,
    /// Materialized song count. List responses omit this to avoid executing
    /// every smart-playlist rule; detail responses include it.
    #[ts(type = "number | null")]
    pub song_count: Option<i64>,
    #[ts(type = "string")]
    pub created_at: DateTime<Utc>,
    #[ts(type = "string")]
    pub updated_at: DateTime<Utc>,
}

/// Filter rules for API (matches SmartPlaylistRules but with TS export)
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct SmartPlaylistRulesApi {
    pub conditions: Vec<SmartPlaylistConditionApi>,
    #[serde(default = "default_logic")]
    pub logic: String,
}

fn default_logic() -> String {
    "and".to_string()
}

/// A single filter condition for API
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct SmartPlaylistConditionApi {
    /// Field to filter on
    pub field: String,
    /// Comparison operator
    pub operator: String,
    /// Value to compare against (can be array of strings for multi-select fields like inPlaylist)
    #[ts(type = "string | number | boolean | string[]")]
    pub value: serde_json::Value,
}

/// Request to create a smart playlist
#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct CreateSmartPlaylistRequest {
    pub name: String,
    pub comment: Option<String>,
    pub is_public: Option<bool>,
    pub rules: SmartPlaylistRulesApi,
    pub sort_field: Option<String>,
    pub sort_direction: Option<String>,
    #[ts(type = "number | null")]
    pub max_songs: Option<i64>,
    /// Optional folder ID to place the smart playlist in
    pub folder_id: Option<String>,
}

/// Request to update a smart playlist
#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct UpdateSmartPlaylistRequest {
    pub name: Option<String>,
    pub comment: Option<String>,
    pub is_public: Option<bool>,
    pub rules: Option<SmartPlaylistRulesApi>,
    pub sort_field: Option<String>,
    pub sort_direction: Option<String>,
    #[ts(type = "number | null | undefined")]
    pub max_songs: Option<Option<i64>>,
    /// Optional folder ID to move the smart playlist to (use null to move to root)
    #[ts(type = "string | null | undefined")]
    pub folder_id: Option<Option<String>>,
}

/// Response after creating a smart playlist
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct CreateSmartPlaylistResponse {
    pub id: String,
    pub name: String,
}

/// Request to materialize a smart playlist into a regular playlist
#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct MaterializeSmartPlaylistRequest {
    /// Name for the new regular playlist (optional - defaults to smart playlist name)
    pub name: Option<String>,
    /// Optional comment for the new playlist
    pub comment: Option<String>,
}

/// Response after materializing a smart playlist
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct MaterializeSmartPlaylistResponse {
    /// ID of the newly created regular playlist
    pub playlist_id: String,
    /// Name of the new playlist
    pub name: String,
    /// Number of songs added to the playlist
    #[ts(type = "number")]
    pub song_count: i64,
}

/// Response for smart playlist songs with pagination info
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct SmartPlaylistSongsResponse {
    /// Playlist metadata
    pub id: String,
    pub name: String,
    /// Total matching songs (before limit)
    #[ts(type = "number")]
    pub total_count: i64,
    /// Total duration of all matching songs in seconds
    #[ts(type = "number")]
    pub total_duration: i64,
    /// Offset of the current page
    #[ts(type = "number")]
    pub offset: i64,
    /// Songs (potentially limited by max_songs and pagination)
    pub songs: Vec<crate::api::common::models::SongResponse>,
    /// Seed of the random order, set when the playlist sorts randomly. Send it
    /// back as `seed` for later pages so they continue the same order.
    #[ts(type = "number | null")]
    pub seed: Option<i64>,
}

/// Query parameters for smart playlist songs
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartPlaylistSongsParams {
    /// Offset for pagination (default: 0)
    #[serde(default)]
    pub offset: i64,
    /// Number of songs to return (default: 50)
    #[serde(default = "default_page_size")]
    pub count: i64,
    /// Size for inline cover art images
    pub inline_images: Option<String>,
    /// Filter string (searches title, artist, album)
    pub filter: Option<String>,
    /// Sort field override (if None, uses playlist's defined sort)
    /// Valid values: custom, title, artist, album, year, playCount, dateAdded, lastPlayed, duration,
    /// recentPlays, recentListeningTime
    pub sort_field: Option<String>,
    /// Sort direction override (if None, uses playlist's defined sort)
    /// Valid values: asc, desc
    pub sort_direction: Option<String>,
    /// Seed of a random order, from the first page's response (`seed`)
    pub seed: Option<i64>,
}

fn default_page_size() -> i64 {
    50
}

fn parse_smart_playlist_rules_lossy(rules_json: &str) -> SmartPlaylistRulesApi {
    serde_json::from_str(rules_json).unwrap_or_else(|_| SmartPlaylistRulesApi {
        conditions: vec![],
        logic: "and".to_string(),
    })
}

async fn list_visible_smart_playlists_for_user(
    database: &Database,
    user_id: i64,
) -> FerrotuneApiResult<Vec<SmartPlaylist>> {
    use crate::db::entity::smart_playlists;
    use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QueryOrder};

    let backend = database.sea_backend();
    Ok(smart_playlists::Entity::find()
        .filter(
            Condition::any()
                .add(smart_playlists::Column::OwnerId.eq(user_id))
                .add(smart_playlists::Column::IsPublic.eq(true)),
        )
        .order_by_asc(crate::db::ordering::case_insensitive_order(
            backend,
            (smart_playlists::Entity, smart_playlists::Column::Name),
        ))
        .order_by_asc(smart_playlists::Column::Name)
        .into_model::<SmartPlaylist>()
        .all(database.conn())
        .await?)
}

async fn get_visible_smart_playlist_for_user(
    database: &Database,
    playlist_id: &str,
    user_id: i64,
) -> FerrotuneApiResult<Option<SmartPlaylist>> {
    use crate::db::entity::smart_playlists;
    use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter};

    Ok(smart_playlists::Entity::find()
        .filter(smart_playlists::Column::Id.eq(playlist_id))
        .filter(
            Condition::any()
                .add(smart_playlists::Column::OwnerId.eq(user_id))
                .add(smart_playlists::Column::IsPublic.eq(true)),
        )
        .into_model::<SmartPlaylist>()
        .one(database.conn())
        .await?)
}

async fn get_owned_smart_playlist_for_user(
    database: &Database,
    playlist_id: &str,
    user_id: i64,
) -> FerrotuneApiResult<Option<SmartPlaylist>> {
    use crate::db::entity::smart_playlists;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    Ok(smart_playlists::Entity::find()
        .filter(smart_playlists::Column::Id.eq(playlist_id))
        .filter(smart_playlists::Column::OwnerId.eq(user_id))
        .into_model::<SmartPlaylist>()
        .one(database.conn())
        .await?)
}

// ============================================================================
// Endpoints
// ============================================================================

/// GET /api/smart-playlists - List all smart playlists for the user
pub async fn list_smart_playlists(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
) -> FerrotuneApiResult<Json<SmartPlaylistsResponse>> {
    Ok(Json(SmartPlaylistsResponse {
        smart_playlists: visible_smart_playlist_infos(&state.database, user.user_id).await?,
    }))
}

/// Every smart playlist the user can see (their own and public ones), ordered
/// by name, without materialized song counts.
pub(crate) async fn visible_smart_playlist_infos(
    database: &Database,
    user_id: i64,
) -> FerrotuneApiResult<Vec<SmartPlaylistInfo>> {
    let playlists = list_visible_smart_playlists_for_user(database, user_id).await?;
    Ok(playlists
        .into_iter()
        .map(|playlist| SmartPlaylistInfo {
            rules: parse_smart_playlist_rules_lossy(&playlist.rules_json),
            id: playlist.id,
            name: playlist.name,
            comment: playlist.comment,
            is_public: playlist.is_public,
            sort_field: playlist.sort_field,
            sort_direction: playlist.sort_direction,
            max_songs: playlist.max_songs,
            folder_id: playlist.folder_id,
            song_count: None,
            created_at: playlist.created_at,
            updated_at: playlist.updated_at,
        })
        .collect())
}

/// GET /api/smart-playlists/{id} - Get a single smart playlist
pub async fn get_smart_playlist(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> FerrotuneApiResult<Json<SmartPlaylistInfo>> {
    let playlist = get_visible_smart_playlist_for_user(&state.database, &id, user.user_id).await?;

    match playlist {
        Some(playlist) => {
            let rules = parse_smart_playlist_rules_lossy(&playlist.rules_json);

            let song_count =
                count_matching_songs(&state.database, &rules, user.user_id, playlist.max_songs)
                    .await?;

            Ok(Json(SmartPlaylistInfo {
                id: playlist.id,
                name: playlist.name,
                comment: playlist.comment,
                is_public: playlist.is_public,
                rules,
                sort_field: playlist.sort_field,
                sort_direction: playlist.sort_direction,
                max_songs: playlist.max_songs,
                folder_id: playlist.folder_id,
                song_count: Some(song_count),
                created_at: playlist.created_at,
                updated_at: playlist.updated_at,
            }))
        }
        None => Err(Error::NotFound(format!("Smart playlist {} not found", id)).into()),
    }
}

/// POST /api/smart-playlists - Create a new smart playlist
pub async fn create_smart_playlist(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateSmartPlaylistRequest>,
) -> FerrotuneApiResult<impl IntoResponse> {
    let id = Uuid::new_v4().to_string();
    let rules_json = serde_json::to_string(&request.rules)
        .map_err(|e| Error::InvalidRequest(format!("Invalid rules: {}", e)))?;

    {
        use crate::db::entity::smart_playlists;
        use sea_orm::{ActiveModelTrait, ActiveValue::Set};
        let active = smart_playlists::ActiveModel {
            id: Set(id.clone()),
            name: Set(request.name.clone()),
            comment: Set(request.comment.clone()),
            owner_id: Set(user.user_id),
            is_public: Set(request.is_public.unwrap_or(false)),
            rules_json: Set(rules_json),
            sort_field: Set(request.sort_field.clone()),
            sort_direction: Set(request.sort_direction.clone()),
            max_songs: Set(request.max_songs),
            folder_id: Set(request.folder_id.clone()),
            ..Default::default()
        };
        active.insert(state.database.conn()).await?;
    }

    Ok((
        StatusCode::CREATED,
        Json(CreateSmartPlaylistResponse {
            id,
            name: request.name,
        }),
    ))
}

/// PUT /api/smart-playlists/{id} - Update a smart playlist
pub async fn update_smart_playlist(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<UpdateSmartPlaylistRequest>,
) -> FerrotuneApiResult<impl IntoResponse> {
    if get_owned_smart_playlist_for_user(&state.database, &id, user.user_id)
        .await?
        .is_none()
    {
        return Err(Error::NotFound(format!(
            "Smart playlist {} not found or not owned by you",
            id
        ))
        .into());
    }

    // Build dynamic update via SeaORM ActiveModel
    use crate::db::entity::smart_playlists;
    use sea_orm::{ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter};

    let mut active = smart_playlists::ActiveModel {
        id: Set(id.clone()),
        ..Default::default()
    };
    let mut has_updates = false;

    if let Some(name) = &request.name {
        active.name = Set(name.clone());
        has_updates = true;
    }
    if let Some(comment) = &request.comment {
        active.comment = Set(Some(comment.clone()));
        has_updates = true;
    }
    if let Some(is_public) = request.is_public {
        active.is_public = Set(is_public);
        has_updates = true;
    }
    if let Some(rules) = &request.rules {
        let rules_json = serde_json::to_string(rules)
            .map_err(|e| Error::InvalidRequest(format!("Invalid rules: {}", e)))?;
        active.rules_json = Set(rules_json);
        has_updates = true;
    }
    if let Some(sort_field) = &request.sort_field {
        active.sort_field = Set(Some(sort_field.clone()));
        has_updates = true;
    }
    if let Some(sort_direction) = &request.sort_direction {
        active.sort_direction = Set(Some(sort_direction.clone()));
        has_updates = true;
    }
    // max_songs: Some(Some(N)) sets, Some(None) clears, None leaves unchanged
    if let Some(max_songs) = request.max_songs {
        active.max_songs = Set(max_songs);
        has_updates = true;
    }
    // folder_id: Some(Some(id)) sets, Some(None) clears to root, None leaves unchanged
    if let Some(folder_id) = &request.folder_id {
        active.folder_id = Set(folder_id.clone());
        has_updates = true;
    }

    if !has_updates {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }

    active.updated_at = Set(chrono::Utc::now().fixed_offset());
    smart_playlists::Entity::update_many()
        .set(active)
        .filter(smart_playlists::Column::Id.eq(id.clone()))
        .exec(state.database.conn())
        .await?;

    Ok(StatusCode::NO_CONTENT.into_response())
}

/// DELETE /api/smart-playlists/{id} - Delete a smart playlist
pub async fn delete_smart_playlist(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> FerrotuneApiResult<impl IntoResponse> {
    use crate::db::entity::smart_playlists;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    let res = smart_playlists::Entity::delete_many()
        .filter(smart_playlists::Column::Id.eq(id.clone()))
        .filter(smart_playlists::Column::OwnerId.eq(user.user_id))
        .exec(state.database.conn())
        .await?;

    if res.rows_affected == 0 {
        return Err(Error::NotFound(format!(
            "Smart playlist {} not found or not owned by you",
            id
        ))
        .into());
    }

    Ok(StatusCode::NO_CONTENT)
}

/// GET /api/smart-playlists/{id}/songs - Get materialized songs from a smart playlist
pub async fn get_smart_playlist_songs(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(params): Query<SmartPlaylistSongsParams>,
) -> FerrotuneApiResult<Json<SmartPlaylistSongsResponse>> {
    use crate::api::common::browse::song_to_response_with_stats;
    use crate::api::inline_thumbnails::get_song_thumbnails_base64;
    use crate::thumbnails::ThumbnailSize;

    // Fetch the smart playlist
    let playlist = get_owned_smart_playlist_for_user(&state.database, &id, user.user_id)
        .await?
        .ok_or_else(|| Error::NotFound(format!("Smart playlist {} not found", id)))?;

    // Parse rules
    let rules: SmartPlaylistRulesApi = serde_json::from_str(&playlist.rules_json)
        .map_err(|e| Error::Internal(format!("Failed to parse rules: {}", e)))?;

    // Determine sort field and direction
    // Use params if provided, else use playlist's defined sort (for "custom" sort option)
    let is_custom_sort = params.sort_field.as_deref().is_none_or(|s| s == "custom");
    let sort_field = params
        .sort_field
        .as_deref()
        .filter(|s| *s != "custom") // "custom" means use playlist's sort
        .or(playlist.sort_field.as_deref());
    // When using custom sort, also use the playlist's sort direction
    let sort_direction = if is_custom_sort {
        playlist.sort_direction.as_deref()
    } else {
        params.sort_direction.as_deref()
    };

    // Get total count (with filter applied, respecting max_songs limit)
    let total_count = count_matching_songs_filtered(
        &state.database,
        &rules,
        user.user_id,
        params.filter.as_deref(),
        playlist.max_songs,
    )
    .await?;

    // Get total duration (with filter applied, respecting max_songs limit)
    let total_duration = sum_matching_songs_duration_filtered(
        &state.database,
        &rules,
        user.user_id,
        params.filter.as_deref(),
        playlist.max_songs,
        sort_field,
        sort_direction,
    )
    .await?;

    // Random order is a seeded shuffle, so every page continues one order
    let seed = smart_playlist_sort_columns(smart_playlist_sql_dialect(&state.database), sort_field)
        .is_none()
        .then(|| params.seed.unwrap_or_else(random_seed));

    // Build and execute materialization query with pagination
    let songs = materialize_smart_playlist_songs_filtered(
        &state.database,
        &rules,
        user.user_id,
        sort_field,
        sort_direction,
        playlist.max_songs,
        Some(params.offset),
        Some(params.count),
        params.filter.as_deref(),
        seed,
    )
    .await?;

    // Get inline thumbnails if requested
    let inline_size: Option<ThumbnailSize> = match params.inline_images.as_deref() {
        Some("small") | Some("s") => Some(ThumbnailSize::Small),
        Some("medium") | Some("m") => Some(ThumbnailSize::Medium),
        _ => None,
    };

    let thumbnails = if let Some(size) = inline_size {
        let song_data: Vec<(String, Option<String>)> = songs
            .iter()
            .map(|s| (s.id.clone(), s.album_id.clone()))
            .collect();
        get_song_thumbnails_base64(&state.database, &song_data, size).await
    } else {
        std::collections::HashMap::new()
    };

    // Convert to response format
    let song_responses: Vec<_> = songs
        .into_iter()
        .map(|s| {
            let starred = s.starred_at.map(format_datetime_iso_ms);
            let cover_art_data = thumbnails.get(&s.id).cloned();
            // Construct play stats from Song model fields
            let play_stats = crate::api::common::models::SongPlayStats {
                play_count: s.play_count,
                last_played: s.last_played.map(format_datetime_iso_ms),
            };
            song_to_response_with_stats(
                s,
                None,
                starred,
                None,
                Some(play_stats),
                None,
                cover_art_data,
            )
        })
        .collect();

    Ok(Json(SmartPlaylistSongsResponse {
        id: playlist.id,
        name: playlist.name,
        total_count,
        total_duration,
        offset: params.offset,
        songs: song_responses,
        seed,
    }))
}

/// POST /api/smart-playlists/{id}/materialize - Convert smart playlist to a regular playlist
///
/// This "materializes" the current songs matching the smart playlist's rules into a regular
/// (static) playlist. The new playlist will contain a snapshot of the songs at the time
/// of creation and won't update automatically like the smart playlist.
pub async fn materialize_smart_playlist(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<MaterializeSmartPlaylistRequest>,
) -> FerrotuneApiResult<impl IntoResponse> {
    use crate::db::queries::{add_songs_to_playlist, create_playlist};

    // Fetch the smart playlist
    let playlist = get_visible_smart_playlist_for_user(&state.database, &id, user.user_id)
        .await?
        .ok_or_else(|| Error::NotFound(format!("Smart playlist {} not found", id)))?;

    // Parse rules
    let rules: SmartPlaylistRulesApi = serde_json::from_str(&playlist.rules_json)
        .map_err(|e| Error::Internal(format!("Failed to parse rules: {}", e)))?;

    // Materialize all matching songs (using the smart playlist's sort order, no pagination)
    let songs = materialize_smart_playlist_songs(
        &state.database,
        &rules,
        user.user_id,
        playlist.sort_field.as_deref(),
        playlist.sort_direction.as_deref(),
        playlist.max_songs,
        None, // No pagination offset
        None, // No pagination limit
    )
    .await?;

    let song_count = songs.len() as i64;

    // Generate new playlist ID
    let new_playlist_id = format!("pl-{}", Uuid::new_v4());

    // Use provided name or fall back to smart playlist name
    let new_name = request.name.unwrap_or_else(|| playlist.name.clone());

    // Create the regular playlist
    create_playlist(
        &state.database,
        &new_playlist_id,
        &new_name,
        user.user_id,
        request.comment.as_deref(),
        false, // Not public by default
        None,  // Materialized playlists go to root for now
    )
    .await
    .map_err(|e| Error::Internal(e.to_string()))?;

    // Add all songs to the playlist
    if !songs.is_empty() {
        let song_ids: Vec<String> = songs.into_iter().map(|s| s.id).collect();
        add_songs_to_playlist(&state.database, &new_playlist_id, &song_ids)
            .await
            .map_err(|e| Error::Internal(e.to_string()))?;
    }

    Ok((
        StatusCode::CREATED,
        Json(MaterializeSmartPlaylistResponse {
            playlist_id: new_playlist_id,
            name: new_name,
            song_count,
        }),
    ))
}

// ============================================================================
// Materialization Logic
// ============================================================================

/// Count songs matching the smart playlist rules (respecting max_songs if set)
async fn count_matching_songs(
    database: &Database,
    rules: &SmartPlaylistRulesApi,
    user_id: i64,
    max_songs: Option<i64>,
) -> FerrotuneApiResult<i64> {
    let dialect = smart_playlist_sql_dialect(database);

    let podcast_folder = crate::api::server_config::podcast_library_folder(database).await;
    let (where_clause, where_args) = build_where_clause(rules, user_id, podcast_folder)?;

    // Always filter by enabled music folders and user library access
    let enabled_filter = match dialect {
        SmartPlaylistSqlDialect::Sqlite => "mf.enabled = 1 AND ula.user_id = ?",
        SmartPlaylistSqlDialect::Postgres => "mf.enabled AND ula.user_id = ?",
    };
    let combined_where = if where_clause.is_empty() {
        format!("WHERE {}", enabled_filter)
    } else {
        format!("WHERE {} AND {}", enabled_filter, where_clause)
    };

    let query = format!(
        "SELECT COUNT(*) FROM songs s
         LEFT JOIN artists ar ON s.artist_id = ar.id
         LEFT JOIN albums al ON s.album_id = al.id
         INNER JOIN music_folders mf ON s.music_folder_id = mf.id
         INNER JOIN user_library_access ula ON ula.music_folder_id = mf.id
         LEFT JOIN (SELECT song_id, SUM(play_count) as play_count, MAX(played_at) as last_played
                    FROM scrobbles WHERE user_id = ? GROUP BY song_id) pc 
            ON s.id = pc.song_id
         LEFT JOIN (SELECT song_id, COUNT(*) as play_starts
                    FROM playback_starts WHERE user_id = ? AND explicit_start = 1 GROUP BY song_id) ps
            ON s.id = ps.song_id
         LEFT JOIN (SELECT song_id, COUNT(*) as like_count, MAX(liked_at) as last_liked
                    FROM song_likes WHERE user_id = ? GROUP BY song_id) lk
            ON s.id = lk.song_id
         LEFT JOIN starred st ON s.id = st.item_id AND st.item_type = 'song' AND st.user_id = ?
         {}",
        combined_where
    );

    let count =
        execute_smart_playlist_scalar_query(database, &query, where_args, user_id, 5).await?;

    // Apply max_songs limit if set
    let effective_count = match max_songs {
        Some(max) => count.min(max),
        None => count,
    };

    Ok(effective_count)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SmartPlaylistSqlDialect {
    Sqlite,
    Postgres,
}

fn smart_playlist_sql_dialect(database: &Database) -> SmartPlaylistSqlDialect {
    match database.sea_backend() {
        sea_orm::DbBackend::Postgres => SmartPlaylistSqlDialect::Postgres,
        _ => SmartPlaylistSqlDialect::Sqlite,
    }
}

/// Execute a scalar (single i64) SELECT, building the SQL+binds for the
/// active backend. `sqlite_query` is the SQLite flavour; on Postgres it
/// is run through [`postgresize_smart_playlist_sql`] first.
async fn execute_scalar_sql(
    database: &Database,
    sqlite_query: &str,
    binds: Vec<Value>,
) -> FerrotuneApiResult<i64> {
    use sea_orm::{ConnectionTrait, Statement, Values};

    let sql = match smart_playlist_sql_dialect(database) {
        SmartPlaylistSqlDialect::Sqlite => sqlite_query.to_string(),
        SmartPlaylistSqlDialect::Postgres => postgresize_smart_playlist_sql(sqlite_query),
    };

    let stmt = Statement::from_sql_and_values(database.sea_backend(), &sql, Values(binds.clone()));
    let row = match database.conn().query_one_raw(stmt).await {
        Ok(r) => r,
        Err(e) => {
            eprintln!("SQL Query failed:\n{}\nBinds: {:?}", sql, binds);
            return Err(e.into());
        }
    };
    let row = row.ok_or_else(|| Error::Internal("scalar query returned no rows".to_string()))?;
    let value: i64 = row.try_get_by_index(0)?;
    Ok(value)
}

/// Execute a SELECT returning `Song` rows, building SQL+binds for the
/// active backend.
async fn execute_song_sql(
    database: &Database,
    sqlite_query: &str,
    binds: Vec<Value>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    use sea_orm::{ConnectionTrait, FromQueryResult, Statement, Values};
    let sql = match smart_playlist_sql_dialect(database) {
        SmartPlaylistSqlDialect::Sqlite => sqlite_query.to_string(),
        SmartPlaylistSqlDialect::Postgres => postgresize_smart_playlist_sql(sqlite_query),
    };
    let stmt = Statement::from_sql_and_values(database.sea_backend(), &sql, Values(binds));
    let rows = database.conn().query_all_raw(stmt).await?;
    Ok(rows
        .into_iter()
        .map(|row| crate::db::models::Song::from_query_result(&row, ""))
        .collect::<Result<Vec<_>, _>>()?)
}

/// Build the common three-user-id prefix + remaining `SqlArg`s into a
/// `Vec<Value>` suitable for `Statement::from_sql_and_values`.
fn build_scalar_binds(user_id: i64, args: &[SqlArg], static_count: usize) -> Vec<Value> {
    let mut binds: Vec<Value> = Vec::with_capacity(static_count + args.len());
    for _ in 0..static_count {
        binds.push(Value::from(user_id));
    }
    for arg in args {
        match arg {
            SqlArg::Text(v) => binds.push(Value::from(v.clone())),
            SqlArg::I64(v) => binds.push(Value::from(*v)),
        }
    }
    binds
}

fn postgresize_smart_playlist_sql(sql: &str) -> String {
    let sql = sql
        .replace(" NOT LIKE ", " NOT ILIKE ")
        .replace(" LIKE ", " ILIKE ")
        .replace(" COLLATE NOCASE", "")
        .replace("mf.enabled = 1", "mf.enabled")
        .replace("explicit_start = 1", "explicit_start")
        .replace(
            "SUM(play_count) as play_count",
            "SUM(play_count)::BIGINT as play_count",
        )
        .replace(
            "COALESCE(ps.play_starts, 0) as play_starts",
            "COALESCE(ps.play_starts, 0)::BIGINT as play_starts",
        )
        .replace("LIMIT -1 OFFSET ", "OFFSET ")
        .replace("MIN(", "LEAST(");

    let mut next_placeholder = 1;
    let mut postgres_sql = String::with_capacity(sql.len() + 16);
    for ch in sql.chars() {
        if ch == '?' {
            postgres_sql.push('$');
            postgres_sql.push_str(&next_placeholder.to_string());
            next_placeholder += 1;
        } else {
            postgres_sql.push(ch);
        }
    }

    postgres_sql
}

/// Full ORDER BY expression for smart playlist songs. Deterministic sorts end
/// with `s.id` so ties (e.g. the many songs with zero plays) keep one order
/// across requests; without it, offset pages overlap and return a song twice.
fn smart_playlist_order_by(
    dialect: SmartPlaylistSqlDialect,
    sort_field: Option<&str>,
    sort_direction: Option<&str>,
) -> String {
    let Some(columns) = smart_playlist_sort_columns(dialect, sort_field) else {
        return "RANDOM()".to_string();
    };
    let direction = match sort_direction {
        Some("desc") => "DESC",
        _ => "ASC",
    };
    let columns = columns
        .iter()
        // "x IS NULL" columns keep missing values last in both directions
        .map(|column| {
            let direction = if column.ends_with(" IS NULL") {
                "ASC"
            } else {
                direction
            };
            format!("{column} {direction}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{columns}, s.id ASC")
}

/// Seconds the user spent listening to a song in the smart playlist queries.
fn smart_playlist_listening_seconds() -> String {
    crate::db::repo::listening::listening_seconds_sql("s", "ula.user_id")
}

/// Sort columns for a smart playlist sort field (text fields sort
/// case-insensitively); `None` means random order.
fn smart_playlist_sort_columns(
    dialect: SmartPlaylistSqlDialect,
    sort_field: Option<&str>,
) -> Option<Vec<String>> {
    use SmartPlaylistSqlDialect::{Postgres, Sqlite};
    let columns: &[&str] = match (dialect, sort_field?) {
        (_, "listeningTime") => return Some(vec![smart_playlist_listening_seconds()]),
        (_, field) if RecentStat::from_sort_field(field).is_some() => {
            let backend = match dialect {
                Postgres => sea_orm::DbBackend::Postgres,
                Sqlite => sea_orm::DbBackend::Sqlite,
            };
            let stat = RecentStat::from_sort_field(field)?;
            return Some(vec![stat.sql(backend, "s", "ula.user_id")]);
        }
        (Sqlite, "title" | "name") => &["s.title COLLATE NOCASE"],
        (Postgres, "title" | "name") => &["LOWER(s.title)", "s.title"],
        (Sqlite, "artist") => &["ar.name COLLATE NOCASE"],
        (Postgres, "artist") => &["LOWER(ar.name)", "ar.name"],
        (Sqlite, "album") => &["al.name COLLATE NOCASE"],
        (Postgres, "album") => &["LOWER(al.name)", "al.name"],
        (Sqlite, "genre") => &["s.genre IS NULL", "s.genre COLLATE NOCASE"],
        (Postgres, "genre") => &["s.genre IS NULL", "LOWER(s.genre)", "s.genre"],
        (_, "bitRate") => &["s.bitrate IS NULL", "s.bitrate"],
        (Sqlite, "format") => &["s.file_format COLLATE NOCASE"],
        (Postgres, "format") => &["LOWER(s.file_format)"],
        (_, "starred") => &["st.starred_at IS NULL", "st.starred_at"],
        (_, "rating") => {
            let rating = crate::db::ordering::song_rating_sql("s", "ula.user_id");
            return Some(vec![format!("{rating} IS NULL"), rating]);
        }
        (_, "year") => &["s.year"],
        (_, "playCount") => &["pc.play_count"],
        (_, "playStarts") => &["ps.play_starts"],
        (_, "likes") => &["COALESCE(lk.like_count, 0)"],
        (_, "dateAdded" | "createdAt") => &["s.created_at"],
        (_, "lastPlayed") => &["pc.last_played"],
        (_, "duration") => &["s.duration"],
        _ => return None,
    };
    Some(columns.iter().map(|column| column.to_string()).collect())
}

fn smart_playlist_limit_offset_clause(
    dialect: SmartPlaylistSqlDialect,
    effective_limit: Option<i64>,
    safe_offset: Option<i64>,
) -> String {
    match (dialect, effective_limit, safe_offset) {
        (_, Some(lim), Some(off)) => format!("LIMIT {} OFFSET {}", lim, off),
        (_, Some(lim), None) => format!("LIMIT {}", lim),
        (SmartPlaylistSqlDialect::Sqlite, None, Some(off)) => format!("LIMIT -1 OFFSET {}", off),
        (SmartPlaylistSqlDialect::Postgres, None, Some(off)) => format!("OFFSET {}", off),
        (_, None, None) => String::new(),
    }
}

async fn execute_smart_playlist_scalar_query(
    database: &Database,
    sqlite_query: &str,
    args: Vec<SqlArg>,
    user_id: i64,
    static_count: usize,
) -> FerrotuneApiResult<i64> {
    let binds = build_scalar_binds(user_id, &args, static_count);
    execute_scalar_sql(database, sqlite_query, binds).await
}

async fn execute_smart_playlist_song_query(
    database: &Database,
    sqlite_query: &str,
    args: Vec<SqlArg>,
    user_id: i64,
    static_count: usize,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    let binds = build_scalar_binds(user_id, &args, static_count);
    execute_song_sql(database, sqlite_query, binds).await
}

/// Materialize songs matching the smart playlist rules
#[allow(clippy::too_many_arguments)]
pub async fn materialize_smart_playlist_songs(
    database: &Database,
    rules: &SmartPlaylistRulesApi,
    user_id: i64,
    sort_field: Option<&str>,
    sort_direction: Option<&str>,
    max_songs: Option<i64>,
    offset: Option<i64>,
    limit: Option<i64>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    let dialect = smart_playlist_sql_dialect(database);

    let podcast_folder = crate::api::server_config::podcast_library_folder(database).await;
    let (where_clause, where_args) = build_where_clause(rules, user_id, podcast_folder)?;

    let safe_max_songs = max_songs.filter(|value| *value > 0);
    let safe_offset = offset.map(|value| value.max(0));
    let safe_limit = limit.filter(|value| *value > 0);

    // Always filter by enabled music folders and user library access
    let enabled_filter = match dialect {
        SmartPlaylistSqlDialect::Sqlite => "mf.enabled = 1 AND ula.user_id = ?",
        SmartPlaylistSqlDialect::Postgres => "mf.enabled AND ula.user_id = ?",
    };
    let combined_where = if where_clause.is_empty() {
        format!("WHERE {}", enabled_filter)
    } else {
        format!("WHERE {} AND {}", enabled_filter, where_clause)
    };

    // Build ORDER BY clause (text fields use COLLATE NOCASE for case-insensitive sorting)
    let order_by = smart_playlist_order_by(dialect, sort_field, sort_direction);

    // Build LIMIT clause - consider both max_songs and pagination limit
    // If both are set, use the smaller effective limit
    let effective_limit = match (safe_max_songs, safe_limit) {
        (Some(max), Some(lim)) => {
            // With offset, we need to ensure we don't go past max_songs
            let remaining = max - safe_offset.unwrap_or(0);
            if remaining <= 0 {
                Some(0)
            } else {
                Some(lim.min(remaining))
            }
        }
        (Some(max), None) => Some(max),
        (None, Some(lim)) => Some(lim),
        (None, None) => None,
    };

    let limit_offset_clause =
        smart_playlist_limit_offset_clause(dialect, effective_limit, safe_offset);

    let listening_seconds = smart_playlist_listening_seconds();
    let sqlite_query = format!(
        "SELECT s.*, ar.name as artist_name, al.name as album_name,
                pc.play_count, pc.last_played, COALESCE(ps.play_starts, 0) as play_starts,
                {listening_seconds} as listening_seconds,
                lk.like_count, lk.last_liked, st.starred_at
         FROM songs s
         LEFT JOIN artists ar ON s.artist_id = ar.id
         LEFT JOIN albums al ON s.album_id = al.id
         INNER JOIN music_folders mf ON s.music_folder_id = mf.id
         INNER JOIN user_library_access ula ON ula.music_folder_id = mf.id
         LEFT JOIN (SELECT song_id, SUM(play_count) as play_count, MAX(played_at) as last_played
                    FROM scrobbles WHERE user_id = ? GROUP BY song_id) pc 
            ON s.id = pc.song_id
         LEFT JOIN (SELECT song_id, COUNT(*) as play_starts
                    FROM playback_starts WHERE user_id = ? AND explicit_start = 1 GROUP BY song_id) ps
            ON s.id = ps.song_id
         LEFT JOIN (SELECT song_id, COUNT(*) as like_count, MAX(liked_at) as last_liked
                    FROM song_likes WHERE user_id = ? GROUP BY song_id) lk
            ON s.id = lk.song_id
         LEFT JOIN starred st ON s.id = st.item_id AND st.item_type = 'song' AND st.user_id = ?
         {}
         ORDER BY {}
         {}",
        combined_where, order_by, limit_offset_clause
    );

    execute_smart_playlist_song_query(database, &sqlite_query, where_args, user_id, 5).await
}

/// Count songs matching the smart playlist rules with optional text filter (respecting max_songs if set)
async fn count_matching_songs_filtered(
    database: &Database,
    rules: &SmartPlaylistRulesApi,
    user_id: i64,
    filter: Option<&str>,
    max_songs: Option<i64>,
) -> FerrotuneApiResult<i64> {
    let dialect = smart_playlist_sql_dialect(database);

    let podcast_folder = crate::api::server_config::podcast_library_folder(database).await;
    let (where_clause, mut where_args) = build_where_clause(rules, user_id, podcast_folder)?;

    let (filter_clause, mut filter_args) = build_filter_clause(filter);

    // Always filter by enabled music folders and user library access
    let enabled_filter = match dialect {
        SmartPlaylistSqlDialect::Sqlite => "mf.enabled = 1 AND ula.user_id = ?",
        SmartPlaylistSqlDialect::Postgres => "mf.enabled AND ula.user_id = ?",
    };
    let combined_where = if where_clause.is_empty() {
        format!("WHERE {}{}", enabled_filter, filter_clause)
    } else {
        format!(
            "WHERE {} AND {}{}",
            enabled_filter, where_clause, filter_clause
        )
    };

    let query = format!(
        "SELECT COUNT(*) FROM songs s
         LEFT JOIN artists ar ON s.artist_id = ar.id
         LEFT JOIN albums al ON s.album_id = al.id
         INNER JOIN music_folders mf ON s.music_folder_id = mf.id
         INNER JOIN user_library_access ula ON ula.music_folder_id = mf.id
         LEFT JOIN (SELECT song_id, SUM(play_count) as play_count, MAX(played_at) as last_played
                    FROM scrobbles WHERE user_id = ? GROUP BY song_id) pc 
            ON s.id = pc.song_id
         LEFT JOIN (SELECT song_id, COUNT(*) as play_starts
                    FROM playback_starts WHERE user_id = ? AND explicit_start = 1 GROUP BY song_id) ps
            ON s.id = ps.song_id
         LEFT JOIN (SELECT song_id, COUNT(*) as like_count, MAX(liked_at) as last_liked
                    FROM song_likes WHERE user_id = ? GROUP BY song_id) lk
            ON s.id = lk.song_id
         LEFT JOIN starred st ON s.id = st.item_id AND st.item_type = 'song' AND st.user_id = ?
         {}",
        combined_where
    );

    where_args.append(&mut filter_args);

    let count =
        execute_smart_playlist_scalar_query(database, &query, where_args, user_id, 5).await?;

    // Apply max_songs limit if set
    let effective_count = match max_songs {
        Some(max) => count.min(max),
        None => count,
    };

    Ok(effective_count)
}

/// Sum total duration of songs matching the smart playlist rules with optional text filter (respecting max_songs if set)
async fn sum_matching_songs_duration_filtered(
    database: &Database,
    rules: &SmartPlaylistRulesApi,
    user_id: i64,
    filter: Option<&str>,
    max_songs: Option<i64>,
    sort_field: Option<&str>,
    sort_direction: Option<&str>,
) -> FerrotuneApiResult<i64> {
    let dialect = smart_playlist_sql_dialect(database);

    let podcast_folder = crate::api::server_config::podcast_library_folder(database).await;
    let (where_clause, mut where_args) = build_where_clause(rules, user_id, podcast_folder)?;

    let (filter_clause, mut filter_args) = build_filter_clause(filter);

    // Always filter by enabled music folders and user library access
    let enabled_filter = match dialect {
        SmartPlaylistSqlDialect::Sqlite => "mf.enabled = 1 AND ula.user_id = ?",
        SmartPlaylistSqlDialect::Postgres => "mf.enabled AND ula.user_id = ?",
    };
    let combined_where = if where_clause.is_empty() {
        format!("WHERE {}{}", enabled_filter, filter_clause)
    } else {
        format!(
            "WHERE {} AND {}{}",
            enabled_filter, where_clause, filter_clause
        )
    };

    // If max_songs is set, we need to use a subquery to respect the limit
    // The duration sum should only include the songs that would actually be shown
    let safe_max_songs = max_songs.filter(|value| *value > 0);

    let query = if let Some(max) = safe_max_songs {
        let order_by = smart_playlist_order_by(dialect, sort_field, sort_direction);

        format!(
            "SELECT CAST(COALESCE(SUM(duration), 0) AS BIGINT) FROM (
                SELECT s.duration FROM songs s
                LEFT JOIN artists ar ON s.artist_id = ar.id
                LEFT JOIN albums al ON s.album_id = al.id
                INNER JOIN music_folders mf ON s.music_folder_id = mf.id
                INNER JOIN user_library_access ula ON ula.music_folder_id = mf.id
                LEFT JOIN (SELECT song_id, SUM(play_count) as play_count, MAX(played_at) as last_played
                           FROM scrobbles WHERE user_id = ? GROUP BY song_id) pc 
                   ON s.id = pc.song_id
                LEFT JOIN (SELECT song_id, COUNT(*) as play_starts
                           FROM playback_starts WHERE user_id = ? AND explicit_start = 1 GROUP BY song_id) ps
                   ON s.id = ps.song_id
                LEFT JOIN (SELECT song_id, COUNT(*) as like_count, MAX(liked_at) as last_liked
                           FROM song_likes WHERE user_id = ? GROUP BY song_id) lk
                   ON s.id = lk.song_id
                LEFT JOIN starred st ON s.id = st.item_id AND st.item_type = 'song' AND st.user_id = ?
                {}
                ORDER BY {}
                LIMIT {}
            ) limited_songs",
            combined_where, order_by, max
        )
    } else {
        format!(
            "SELECT CAST(COALESCE(SUM(s.duration), 0) AS BIGINT) FROM songs s
             LEFT JOIN artists ar ON s.artist_id = ar.id
             LEFT JOIN albums al ON s.album_id = al.id
             INNER JOIN music_folders mf ON s.music_folder_id = mf.id
             INNER JOIN user_library_access ula ON ula.music_folder_id = mf.id
             LEFT JOIN (SELECT song_id, SUM(play_count) as play_count, MAX(played_at) as last_played
                        FROM scrobbles WHERE user_id = ? GROUP BY song_id) pc 
                ON s.id = pc.song_id
             LEFT JOIN (SELECT song_id, COUNT(*) as play_starts
                        FROM playback_starts WHERE user_id = ? AND explicit_start = 1 GROUP BY song_id) ps
                ON s.id = ps.song_id
             LEFT JOIN (SELECT song_id, COUNT(*) as like_count, MAX(liked_at) as last_liked
                        FROM song_likes WHERE user_id = ? GROUP BY song_id) lk
                ON s.id = lk.song_id
             LEFT JOIN starred st ON s.id = st.item_id AND st.item_type = 'song' AND st.user_id = ?
             {}",
            combined_where
        )
    };

    where_args.append(&mut filter_args);

    execute_smart_playlist_scalar_query(database, &query, where_args, user_id, 5).await
}

/// Joins behind every smart playlist song query; binds five user ids (the
/// four joins plus `ula.user_id = ?` in the WHERE clause).
const SMART_PLAYLIST_SONG_SOURCES: &str = "FROM songs s
         LEFT JOIN artists ar ON s.artist_id = ar.id
         LEFT JOIN albums al ON s.album_id = al.id
         INNER JOIN music_folders mf ON s.music_folder_id = mf.id
         INNER JOIN user_library_access ula ON ula.music_folder_id = mf.id
         LEFT JOIN (SELECT song_id, SUM(play_count) as play_count, MAX(played_at) as last_played
                    FROM scrobbles WHERE user_id = ? GROUP BY song_id) pc
            ON s.id = pc.song_id
         LEFT JOIN (SELECT song_id, COUNT(*) as play_starts
                    FROM playback_starts WHERE user_id = ? AND explicit_start = 1 GROUP BY song_id) ps
            ON s.id = ps.song_id
         LEFT JOIN (SELECT song_id, COUNT(*) as like_count, MAX(liked_at) as last_liked
                    FROM song_likes WHERE user_id = ? GROUP BY song_id) lk
            ON s.id = lk.song_id
         LEFT JOIN starred st ON s.id = st.item_id AND st.item_type = 'song' AND st.user_id = ?";

/// A random seed that survives a JSON round trip through JavaScript numbers.
fn random_seed() -> i64 {
    use rand::RngExt;
    rand::rng().random_range(0..=9_007_199_254_740_991i64)
}

/// The matching ids in seeded random order: shuffled, cut to `max_songs`,
/// then paged. SQL `RANDOM()` reshuffles on every request, so offset pages
/// of it overlap and repeat songs.
fn seeded_random_page(
    mut ids: Vec<String>,
    seed: i64,
    max_songs: Option<i64>,
    offset: i64,
    limit: Option<i64>,
) -> Vec<String> {
    use rand::rngs::StdRng;
    use rand::seq::SliceRandom;
    use rand::SeedableRng;

    ids.sort_unstable();
    ids.shuffle(&mut StdRng::seed_from_u64(seed as u64));
    if let Some(max) = max_songs {
        ids.truncate(max.max(0) as usize);
    }
    let start = (offset.max(0) as usize).min(ids.len());
    let end = limit.map_or(ids.len(), |limit| {
        start.saturating_add(limit.max(0) as usize).min(ids.len())
    });
    ids.drain(start..end).collect()
}

#[allow(clippy::too_many_arguments)]
async fn seeded_random_songs(
    database: &Database,
    user_id: i64,
    combined_where: &str,
    where_args: Vec<SqlArg>,
    seed: i64,
    max_songs: Option<i64>,
    offset: i64,
    limit: Option<i64>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    use sea_orm::{ConnectionTrait, Statement, Values};

    let id_query = format!("SELECT s.id {SMART_PLAYLIST_SONG_SOURCES} {combined_where}");
    let sql = match smart_playlist_sql_dialect(database) {
        SmartPlaylistSqlDialect::Sqlite => id_query,
        SmartPlaylistSqlDialect::Postgres => postgresize_smart_playlist_sql(&id_query),
    };
    let binds = build_scalar_binds(user_id, &where_args, 5);
    let rows = database
        .conn()
        .query_all_raw(Statement::from_sql_and_values(
            database.sea_backend(),
            &sql,
            Values(binds),
        ))
        .await?;
    let ids = rows
        .iter()
        .map(|row| row.try_get_by_index::<String>(0))
        .collect::<Result<Vec<_>, _>>()?;

    let page = seeded_random_page(ids, seed, max_songs, offset, limit);
    if page.is_empty() {
        return Ok(Vec::new());
    }

    let placeholders = vec!["?"; page.len()].join(", ");
    let listening_seconds = smart_playlist_listening_seconds();
    let song_query = format!(
        "SELECT s.*, ar.name as artist_name, al.name as album_name,
                pc.play_count, pc.last_played, COALESCE(ps.play_starts, 0) as play_starts,
                {listening_seconds} as listening_seconds,
                lk.like_count, lk.last_liked, st.starred_at
         {SMART_PLAYLIST_SONG_SOURCES}
         WHERE ula.user_id = ? AND s.id IN ({placeholders})"
    );
    let id_args = page.iter().cloned().map(SqlArg::Text).collect::<Vec<_>>();
    let songs =
        execute_smart_playlist_song_query(database, &song_query, id_args, user_id, 5).await?;

    let mut by_id: std::collections::HashMap<String, crate::db::models::Song> = songs
        .into_iter()
        .map(|song| (song.id.clone(), song))
        .collect();
    Ok(page.iter().filter_map(|id| by_id.remove(id)).collect())
}

/// Materialize songs matching the smart playlist rules with optional text filter
#[allow(clippy::too_many_arguments)]
async fn materialize_smart_playlist_songs_filtered(
    database: &Database,
    rules: &SmartPlaylistRulesApi,
    user_id: i64,
    sort_field: Option<&str>,
    sort_direction: Option<&str>,
    max_songs: Option<i64>,
    offset: Option<i64>,
    limit: Option<i64>,
    filter: Option<&str>,
    seed: Option<i64>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    let dialect = smart_playlist_sql_dialect(database);

    let podcast_folder = crate::api::server_config::podcast_library_folder(database).await;
    let (where_clause, mut where_args) = build_where_clause(rules, user_id, podcast_folder)?;

    let (filter_clause, mut filter_args) = build_filter_clause(filter);

    let safe_max_songs = max_songs.filter(|value| *value > 0);
    let safe_offset = offset.map(|value| value.max(0));
    let safe_limit = limit.filter(|value| *value > 0);

    // Always filter by enabled music folders and user library access
    let enabled_filter = match dialect {
        SmartPlaylistSqlDialect::Sqlite => "mf.enabled = 1 AND ula.user_id = ?",
        SmartPlaylistSqlDialect::Postgres => "mf.enabled AND ula.user_id = ?",
    };
    let combined_where = if where_clause.is_empty() {
        format!("WHERE {}{}", enabled_filter, filter_clause)
    } else {
        format!(
            "WHERE {} AND {}{}",
            enabled_filter, where_clause, filter_clause
        )
    };

    if let (None, Some(seed)) = (smart_playlist_sort_columns(dialect, sort_field), seed) {
        where_args.append(&mut filter_args);
        return seeded_random_songs(
            database,
            user_id,
            &combined_where,
            where_args,
            seed,
            safe_max_songs,
            safe_offset.unwrap_or(0),
            safe_limit,
        )
        .await;
    }

    // Build ORDER BY clause (text fields use COLLATE NOCASE for case-insensitive sorting)
    let order_by = smart_playlist_order_by(dialect, sort_field, sort_direction);

    // Build LIMIT clause - consider both max_songs and pagination limit
    let effective_limit = match (safe_max_songs, safe_limit) {
        (Some(max), Some(lim)) => {
            let remaining = max - safe_offset.unwrap_or(0);
            if remaining <= 0 {
                Some(0)
            } else {
                Some(lim.min(remaining))
            }
        }
        (Some(max), None) => Some(max),
        (None, Some(lim)) => Some(lim),
        (None, None) => None,
    };

    let limit_offset_clause =
        smart_playlist_limit_offset_clause(dialect, effective_limit, safe_offset);

    let listening_seconds = smart_playlist_listening_seconds();
    let query = format!(
        "SELECT s.*, ar.name as artist_name, al.name as album_name,
                pc.play_count, pc.last_played, COALESCE(ps.play_starts, 0) as play_starts,
                {listening_seconds} as listening_seconds,
                lk.like_count, lk.last_liked, st.starred_at
         FROM songs s
         LEFT JOIN artists ar ON s.artist_id = ar.id
         LEFT JOIN albums al ON s.album_id = al.id
         INNER JOIN music_folders mf ON s.music_folder_id = mf.id
         INNER JOIN user_library_access ula ON ula.music_folder_id = mf.id
         LEFT JOIN (SELECT song_id, SUM(play_count) as play_count, MAX(played_at) as last_played
                    FROM scrobbles WHERE user_id = ? GROUP BY song_id) pc 
            ON s.id = pc.song_id
         LEFT JOIN (SELECT song_id, COUNT(*) as play_starts
                    FROM playback_starts WHERE user_id = ? AND explicit_start = 1 GROUP BY song_id) ps
            ON s.id = ps.song_id
         LEFT JOIN (SELECT song_id, COUNT(*) as like_count, MAX(liked_at) as last_liked
                    FROM song_likes WHERE user_id = ? GROUP BY song_id) lk
            ON s.id = lk.song_id
         LEFT JOIN starred st ON s.id = st.item_id AND st.item_type = 'song' AND st.user_id = ?
         {}
         ORDER BY {}
         {}",
        combined_where, order_by, limit_offset_clause
    );

    where_args.append(&mut filter_args);

    execute_smart_playlist_song_query(database, &query, where_args, user_id, 5).await
}

/// Public helper to get songs from a smart playlist by ID.
/// Used by queue materialization to support smartPlaylist source type.
/// Accepts optional sort_field_override and sort_direction_override to allow
/// the client to override the playlist's default sort when playing. The
/// optional filter applies the same title/artist/album search used by the
/// paged smart playlist endpoint.
pub async fn get_smart_playlist_songs_by_id(
    database: &Database,
    playlist_id: &str,
    user_id: i64,
    sort_field_override: Option<&str>,
    sort_direction_override: Option<&str>,
    filter: Option<&str>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    let playlist: SmartPlaylist = get_owned_smart_playlist_for_user(database, playlist_id, user_id)
        .await?
        .ok_or_else(|| Error::NotFound(format!("Smart playlist {} not found", playlist_id)))?;

    // Parse rules
    let rules: SmartPlaylistRulesApi = serde_json::from_str(&playlist.rules_json)
        .map_err(|e| Error::Internal(format!("Failed to parse rules: {}", e)))?;

    // Use client overrides if provided, otherwise fall back to playlist defaults
    let sort_field = sort_field_override.or(playlist.sort_field.as_deref());
    let sort_direction = sort_direction_override.or(playlist.sort_direction.as_deref());

    // Materialize songs (no pagination - get all for queue)
    materialize_smart_playlist_songs_filtered(
        database,
        &rules,
        user_id,
        sort_field,
        sort_direction,
        playlist.max_songs,
        None, // No pagination offset
        None, // No pagination limit
        filter,
        None,
    )
    .await
}

#[derive(Debug, Clone)]
enum SqlArg {
    Text(String),
    I64(i64),
}

/// Escapes `%`, `_` and `\` for a LIKE pattern with `ESCAPE '\\'`.
pub(crate) fn escape_like_pattern(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn build_filter_clause(filter: Option<&str>) -> (String, Vec<SqlArg>) {
    if let Some(raw) = filter {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let pattern = format!("%{}%", escape_like_pattern(trimmed));
            return (
                " AND (s.title LIKE ? ESCAPE '\\' COLLATE NOCASE OR ar.name LIKE ? ESCAPE '\\' COLLATE NOCASE OR al.name LIKE ? ESCAPE '\\' COLLATE NOCASE)".to_string(),
                vec![
                    SqlArg::Text(pattern.clone()),
                    SqlArg::Text(pattern.clone()),
                    SqlArg::Text(pattern),
                ],
            );
        }
    }

    (String::new(), vec![])
}

/// Build WHERE clause from filter rules
fn build_where_clause(
    rules: &SmartPlaylistRulesApi,
    user_id: i64,
    podcast_folder: Option<i64>,
) -> FerrotuneApiResult<(String, Vec<SqlArg>)> {
    // Podcast Library songs stay out unless a rule names the Podcast Library, and
    // then only the ones the user Wants. The gate is always returned.
    let names_podcast_library = podcast_folder.is_some_and(|folder_id| {
        rules
            .conditions
            .iter()
            .any(|cond| names_music_folder(cond, folder_id))
    });
    let gate = if names_podcast_library {
        crate::db::repo::podcasts::podcast_song_visible_sql("s.id", user_id)
    } else {
        crate::db::repo::podcasts::not_podcast_song_sql("s.id")
    };

    let mut conditions: Vec<String> = Vec::new();
    let mut args: Vec<SqlArg> = Vec::new();

    for cond in &rules.conditions {
        if let Some((sql, mut cond_args)) = build_condition(cond, user_id) {
            conditions.push(sql);
            args.append(&mut cond_args);
        }
    }

    if conditions.is_empty() {
        return Ok((gate, vec![]));
    }

    // Parenthesized: callers AND this with library access and the text filter
    let joiner = if rules.logic == "or" { " OR " } else { " AND " };
    Ok((format!("({}) AND {gate}", conditions.join(joiner)), args))
}

/// Whether a condition picks the music folder `folder_id` (`musicFolder` or `library`, `eq`).
fn names_music_folder(cond: &SmartPlaylistConditionApi, folder_id: i64) -> bool {
    matches!(cond.field.as_str(), "musicFolder" | "library")
        && cond.operator == "eq"
        && (cond
            .value
            .as_i64()
            .or_else(|| cond.value.as_str()?.parse().ok())
            == Some(folder_id))
}

/// Build a single SQL condition from a filter condition
fn build_condition(
    cond: &SmartPlaylistConditionApi,
    user_id: i64,
) -> Option<(String, Vec<SqlArg>)> {
    let field = &cond.field;
    let op = &cond.operator;
    let value = &cond.value;

    // Handle special boolean fields that need custom SQL
    match field.as_str() {
        "starred" => {
            return match op.as_str() {
                "eq" => {
                    if value.as_bool().unwrap_or(false) {
                        Some(("st.starred_at IS NOT NULL".to_string(), vec![]))
                    } else {
                        Some(("st.starred_at IS NULL".to_string(), vec![]))
                    }
                }
                "neq" => {
                    if value.as_bool().unwrap_or(false) {
                        Some(("st.starred_at IS NULL".to_string(), vec![]))
                    } else {
                        Some(("st.starred_at IS NOT NULL".to_string(), vec![]))
                    }
                }
                _ => None,
            };
        }
        "coverArt" => {
            // coverArt uses enum values: "any", "embedded", "album"
            // - "any": song has any cover art (either embedded or from album)
            // - "embedded": song has its own embedded cover art
            // - "album": song's album has cover art
            let val_str = value.as_str().unwrap_or("");
            let (has_condition, not_has_condition) = match val_str {
                "any" => (
                    "(s.cover_art_hash IS NOT NULL OR al.cover_art_hash IS NOT NULL)",
                    "(s.cover_art_hash IS NULL AND (al.cover_art_hash IS NULL OR s.album_id IS NULL))",
                ),
                "embedded" => (
                    "s.cover_art_hash IS NOT NULL",
                    "s.cover_art_hash IS NULL",
                ),
                "album" => (
                    "(s.album_id IS NOT NULL AND al.cover_art_hash IS NOT NULL)",
                    "(s.album_id IS NULL OR al.cover_art_hash IS NULL)",
                ),
                _ => return None,
            };
            return match op.as_str() {
                "eq" => Some((has_condition.to_string(), vec![])),
                "neq" => Some((not_has_condition.to_string(), vec![])),
                _ => None,
            };
        }
        "shuffleExcluded" => {
            // shuffleExcluded checks if song is in the shuffle_excludes table
            return match op.as_str() {
                "eq" => {
                    if value.as_bool().unwrap_or(false) {
                        Some((format!(
                            "EXISTS (SELECT 1 FROM shuffle_excludes se WHERE se.song_id = s.id AND se.user_id = {})",
                            user_id
                        ), vec![]))
                    } else {
                        Some((format!(
                            "NOT EXISTS (SELECT 1 FROM shuffle_excludes se WHERE se.song_id = s.id AND se.user_id = {})",
                            user_id
                        ), vec![]))
                    }
                }
                "neq" => {
                    if value.as_bool().unwrap_or(false) {
                        Some((format!(
                            "NOT EXISTS (SELECT 1 FROM shuffle_excludes se WHERE se.song_id = s.id AND se.user_id = {})",
                            user_id
                        ), vec![]))
                    } else {
                        Some((format!(
                            "EXISTS (SELECT 1 FROM shuffle_excludes se WHERE se.song_id = s.id AND se.user_id = {})",
                            user_id
                        ), vec![]))
                    }
                }
                _ => None,
            };
        }
        "disabled" => {
            // disabled checks if song is in the disabled_songs table
            return match op.as_str() {
                "eq" => {
                    if value.as_bool().unwrap_or(false) {
                        Some((format!(
                            "EXISTS (SELECT 1 FROM disabled_songs ds WHERE ds.song_id = s.id AND ds.user_id = {})",
                            user_id
                        ), vec![]))
                    } else {
                        Some((format!(
                            "NOT EXISTS (SELECT 1 FROM disabled_songs ds WHERE ds.song_id = s.id AND ds.user_id = {})",
                            user_id
                        ), vec![]))
                    }
                }
                "neq" => {
                    if value.as_bool().unwrap_or(false) {
                        Some((format!(
                            "NOT EXISTS (SELECT 1 FROM disabled_songs ds WHERE ds.song_id = s.id AND ds.user_id = {})",
                            user_id
                        ), vec![]))
                    } else {
                        Some((format!(
                            "EXISTS (SELECT 1 FROM disabled_songs ds WHERE ds.song_id = s.id AND ds.user_id = {})",
                            user_id
                        ), vec![]))
                    }
                }
                _ => None,
            };
        }
        "inPlaylist" => {
            // Filter by membership in existing playlist(s)
            // Supports both single string value and array of strings for multi-select
            let playlist_ids: Vec<String> = if let Some(arr) = value.as_array() {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            } else {
                let id = value.as_str()?;
                vec![id.to_string()]
            };

            if playlist_ids.is_empty() {
                return None;
            }

            let placeholders = playlist_ids
                .iter()
                .map(|_| "?")
                .collect::<Vec<_>>()
                .join(", ");
            let args: Vec<SqlArg> = playlist_ids.into_iter().map(SqlArg::Text).collect();

            return match op.as_str() {
                "eq" => Some((
                    format!(
                        "EXISTS (SELECT 1 FROM playlist_songs pls WHERE pls.song_id = s.id AND pls.playlist_id IN ({placeholders}))"
                    ),
                    args,
                )),
                "neq" => Some((
                    format!(
                        "NOT EXISTS (SELECT 1 FROM playlist_songs pls WHERE pls.song_id = s.id AND pls.playlist_id IN ({placeholders}))"
                    ),
                    args,
                )),
                _ => None,
            };
        }
        "inPlaylistFolder" => {
            // Filter by membership in any playlist within a folder (recursively including sub-folders)
            let folder_id = value.as_str()?;
            let args = vec![SqlArg::Text(folder_id.to_string())];

            return match op.as_str() {
                "eq" => Some((
                    concat!(
                        "EXISTS (WITH RECURSIVE subfolder(id) AS (",
                        "SELECT id FROM playlist_folders WHERE id = ? ",
                        "UNION ALL ",
                        "SELECT pf.id FROM playlist_folders pf ",
                        "JOIN subfolder sf ON pf.parent_id = sf.id",
                        ") SELECT 1 FROM playlist_songs pls ",
                        "JOIN playlists p ON pls.playlist_id = p.id ",
                        "JOIN subfolder ON p.folder_id = subfolder.id ",
                        "WHERE pls.song_id = s.id",
                        ")"
                    )
                    .to_string(),
                    args,
                )),
                "neq" => Some((
                    concat!(
                        "NOT EXISTS (WITH RECURSIVE subfolder(id) AS (",
                        "SELECT id FROM playlist_folders WHERE id = ? ",
                        "UNION ALL ",
                        "SELECT pf.id FROM playlist_folders pf ",
                        "JOIN subfolder sf ON pf.parent_id = sf.id",
                        ") SELECT 1 FROM playlist_songs pls ",
                        "JOIN playlists p ON pls.playlist_id = p.id ",
                        "JOIN subfolder ON p.folder_id = subfolder.id ",
                        "WHERE pls.song_id = s.id",
                        ")"
                    )
                    .to_string(),
                    args,
                )),
                _ => None,
            };
        }
        "musicFolder" | "library" => {
            // Filter by music folder ID - the value should be the music folder ID
            let folder_id = value
                .as_i64()
                .or_else(|| value.as_str().and_then(|s| s.parse::<i64>().ok()))?;

            return match op.as_str() {
                "eq" => Some(("mf.id = ?".to_string(), vec![SqlArg::I64(folder_id)])),
                "neq" => Some(("mf.id != ?".to_string(), vec![SqlArg::I64(folder_id)])),
                _ => None,
            };
        }
        "coverArtResolution" => {
            // Filter by cover art resolution (the smaller of width/height)
            // Uses MIN(cover_art_width, cover_art_height) for comparison
            // Falls back to album cover art if song doesn't have embedded cover
            return match op.as_str() {
                "eq" => value.as_i64().map(|n| {
                    (
                        "COALESCE(MIN(s.cover_art_width, s.cover_art_height), MIN(al.cover_art_width, al.cover_art_height)) = ?".to_string(),
                        vec![SqlArg::I64(n)],
                    )
                }),
                "neq" => value.as_i64().map(|n| {
                    (
                        "COALESCE(MIN(s.cover_art_width, s.cover_art_height), MIN(al.cover_art_width, al.cover_art_height)) != ?".to_string(),
                        vec![SqlArg::I64(n)],
                    )
                }),
                "gt" => value.as_i64().map(|n| {
                    (
                        "COALESCE(MIN(s.cover_art_width, s.cover_art_height), MIN(al.cover_art_width, al.cover_art_height)) > ?".to_string(),
                        vec![SqlArg::I64(n)],
                    )
                }),
                "gte" => value.as_i64().map(|n| {
                    (
                        "COALESCE(MIN(s.cover_art_width, s.cover_art_height), MIN(al.cover_art_width, al.cover_art_height)) >= ?".to_string(),
                        vec![SqlArg::I64(n)],
                    )
                }),
                "lt" => value.as_i64().map(|n| {
                    (
                        "COALESCE(MIN(s.cover_art_width, s.cover_art_height), MIN(al.cover_art_width, al.cover_art_height)) < ?".to_string(),
                        vec![SqlArg::I64(n)],
                    )
                }),
                "lte" => value.as_i64().map(|n| {
                    (
                        "COALESCE(MIN(s.cover_art_width, s.cover_art_height), MIN(al.cover_art_width, al.cover_art_height)) <= ?".to_string(),
                        vec![SqlArg::I64(n)],
                    )
                }),
                "empty" => Some(
                    (
                        "(s.cover_art_width IS NULL AND s.cover_art_height IS NULL AND al.cover_art_width IS NULL AND al.cover_art_height IS NULL)".to_string(),
                        vec![],
                    )
                ),
                "notEmpty" => Some(
                    (
                        "(s.cover_art_width IS NOT NULL OR al.cover_art_width IS NOT NULL)".to_string(),
                        vec![],
                    )
                ),
                _ => None,
            };
        }
        _ => {}
    }

    // Map field names to SQL expressions and field-specific bound args.
    let (sql_field, field_args) = match field.as_str() {
        "year" => ("s.year".to_string(), vec![]),
        "genre" => ("s.genre".to_string(), vec![]),
        "artist" | "artistName" => ("ar.name".to_string(), vec![]),
        "album" | "albumName" => ("al.name".to_string(), vec![]),
        "title" => ("s.title".to_string(), vec![]),
        "duration" => ("s.duration".to_string(), vec![]),
        "bitrate" => ("COALESCE(s.bitrate, 0)".to_string(), vec![]),
        "playCount" => ("COALESCE(pc.play_count, 0)".to_string(), vec![]),
        "playStarts" => ("COALESCE(ps.play_starts, 0)".to_string(), vec![]),
        "likes" => ("COALESCE(lk.like_count, 0)".to_string(), vec![]),
        "rating" => (
            "COALESCE((SELECT r.rating FROM ratings r WHERE r.item_id = s.id AND r.item_type = 'song' AND r.user_id = ?), 0)".to_string(),
            vec![SqlArg::I64(user_id)],
        ),
        "lastPlayed" => ("pc.last_played".to_string(), vec![]),
        "dateAdded" | "createdAt" => ("s.created_at".to_string(), vec![]),
        "fileFormat" => ("LOWER(s.file_format)".to_string(), vec![]),
        "albumartist" => ("ar.name".to_string(), vec![]), // Same as artist for now (album artist not stored separately)
        "composer" => return None, // Composer field not in database schema
        "comment" => return None,  // Comment field not in database schema for songs
        _ => return None, // Unknown field
    };

    let with_field_args = |mut op_args: Vec<SqlArg>| {
        let mut args = field_args.clone();
        args.append(&mut op_args);
        args
    };

    // Build the comparison based on operator
    match op.as_str() {
        "eq" => value
            .as_str()
            .map(|s| {
                if field == "fileFormat" {
                    (
                        format!("{} = ?", sql_field),
                        with_field_args(vec![SqlArg::Text(s.to_lowercase())]),
                    )
                } else {
                    (
                        format!("{} = ?", sql_field),
                        with_field_args(vec![SqlArg::Text(s.to_string())]),
                    )
                }
            })
            .or_else(|| {
                value.as_i64().map(|n| {
                    (
                        format!("{} = ?", sql_field),
                        with_field_args(vec![SqlArg::I64(n)]),
                    )
                })
            }),
        "neq" => value
            .as_str()
            .map(|s| {
                if field == "fileFormat" {
                    (
                        format!("{} != ?", sql_field),
                        with_field_args(vec![SqlArg::Text(s.to_lowercase())]),
                    )
                } else {
                    (
                        format!("{} != ?", sql_field),
                        with_field_args(vec![SqlArg::Text(s.to_string())]),
                    )
                }
            })
            .or_else(|| {
                value.as_i64().map(|n| {
                    (
                        format!("{} != ?", sql_field),
                        with_field_args(vec![SqlArg::I64(n)]),
                    )
                })
            }),
        "gt" => value
            .as_i64()
            .map(|n| {
                (
                    format!("{} > ?", sql_field),
                    with_field_args(vec![SqlArg::I64(n)]),
                )
            })
            .or_else(|| {
                value.as_str().map(|s| {
                    (
                        format!("date({}) > ?", sql_field),
                        with_field_args(vec![SqlArg::Text(s.to_string())]),
                    )
                })
            }),
        "gte" => value.as_i64().map(|n| {
            (
                format!("{} >= ?", sql_field),
                with_field_args(vec![SqlArg::I64(n)]),
            )
        }),
        "lt" => value
            .as_i64()
            .map(|n| {
                (
                    format!("{} < ?", sql_field),
                    with_field_args(vec![SqlArg::I64(n)]),
                )
            })
            .or_else(|| {
                value.as_str().map(|s| {
                    (
                        format!("date({}) < ?", sql_field),
                        with_field_args(vec![SqlArg::Text(s.to_string())]),
                    )
                })
            }),
        "lte" => value.as_i64().map(|n| {
            (
                format!("{} <= ?", sql_field),
                with_field_args(vec![SqlArg::I64(n)]),
            )
        }),
        "contains" => value.as_str().map(|s| {
            (
                format!("{} LIKE ? ESCAPE '\\' COLLATE NOCASE", sql_field),
                with_field_args(vec![SqlArg::Text(format!("%{}%", escape_like_pattern(s)))]),
            )
        }),
        "notContains" => value.as_str().map(|s| {
            (
                format!("{} NOT LIKE ? ESCAPE '\\' COLLATE NOCASE", sql_field),
                with_field_args(vec![SqlArg::Text(format!("%{}%", escape_like_pattern(s)))]),
            )
        }),
        "startsWith" => value.as_str().map(|s| {
            (
                format!("{} LIKE ? ESCAPE '\\' COLLATE NOCASE", sql_field),
                with_field_args(vec![SqlArg::Text(format!("{}%", escape_like_pattern(s)))]),
            )
        }),
        "endsWith" => value.as_str().map(|s| {
            (
                format!("{} LIKE ? ESCAPE '\\' COLLATE NOCASE", sql_field),
                with_field_args(vec![SqlArg::Text(format!("%{}", escape_like_pattern(s)))]),
            )
        }),
        "empty" => Some((
            format!("({} IS NULL OR {} = '')", sql_field, sql_field),
            field_args.clone(),
        )),
        "notEmpty" => Some((
            format!("({} IS NOT NULL AND {} != '')", sql_field, sql_field),
            field_args.clone(),
        )),
        "within" => {
            // Time-based "within" operator, e.g., "30d" for last 30 days
            value.as_str().and_then(|s| {
                let duration = parse_duration(s)?;
                Some((
                    format!("{} >= datetime('now', '-{} seconds')", sql_field, duration),
                    vec![],
                ))
            })
        }
        _ => None,
    }
}

/// Parse a duration string like "30d", "1w", "6m" into seconds
fn parse_duration(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }

    let (num_str, unit) = s.split_at(s.len() - 1);
    let num: i64 = num_str.parse().ok()?;

    let seconds = match unit.to_lowercase().as_str() {
        "s" => num,
        "m" => num * 60,
        "h" => num * 3600,
        "d" => num * 86400,
        "w" => num * 7 * 86400,
        _ => {
            // Maybe it's months
            if s.ends_with("mo") || s.ends_with("M") {
                let num_str = s.trim_end_matches("mo").trim_end_matches('M');
                let num: i64 = num_str.parse().ok()?;
                num * 30 * 86400
            } else if s.ends_with("y") {
                let num_str = s.trim_end_matches('y');
                let num: i64 = num_str.parse().ok()?;
                num * 365 * 86400
            } else {
                return None;
            }
        }
    };

    Some(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_seeded_random_pages_continue_one_order() {
        let ids: Vec<String> = (0..120).map(|i| format!("so-{i:03}")).collect();
        let whole = seeded_random_page(ids.clone(), 42, None, 0, None);
        assert_ne!(whole, ids, "the order should be shuffled");

        let mut paged = Vec::new();
        for offset in (0..120).step_by(50) {
            paged.extend(seeded_random_page(ids.clone(), 42, None, offset, Some(50)));
        }
        assert_eq!(paged, whole);

        // Input order doesn't matter, and max_songs keeps the same prefix.
        let mut reversed = ids.clone();
        reversed.reverse();
        let limited = seeded_random_page(reversed, 42, Some(30), 20, Some(50));
        assert_eq!(limited, whole[20..30]);
    }

    #[test]
    fn test_order_by_breaks_ties_by_song_id() {
        assert_eq!(
            smart_playlist_order_by(
                SmartPlaylistSqlDialect::Sqlite,
                Some("playStarts"),
                Some("asc")
            ),
            "ps.play_starts ASC, s.id ASC"
        );
        assert_eq!(
            smart_playlist_order_by(
                SmartPlaylistSqlDialect::Postgres,
                Some("title"),
                Some("desc")
            ),
            "LOWER(s.title) DESC, s.title DESC, s.id ASC"
        );
        assert_eq!(
            smart_playlist_order_by(SmartPlaylistSqlDialect::Sqlite, Some("likes"), Some("desc")),
            "COALESCE(lk.like_count, 0) DESC, s.id ASC"
        );
        assert_eq!(
            smart_playlist_order_by(
                SmartPlaylistSqlDialect::Postgres,
                Some("listeningTime"),
                Some("desc")
            ),
            format!("{} DESC, s.id ASC", smart_playlist_listening_seconds())
        );
        assert_eq!(
            smart_playlist_order_by(SmartPlaylistSqlDialect::Sqlite, None, None),
            "RANDOM()"
        );
    }

    #[test]
    fn test_parse_duration() {
        assert_eq!(parse_duration("30d"), Some(30 * 86400));
        assert_eq!(parse_duration("7d"), Some(7 * 86400));
        assert_eq!(parse_duration("1w"), Some(7 * 86400));
        assert_eq!(parse_duration("24h"), Some(24 * 3600));
        assert_eq!(parse_duration(""), None);
    }

    #[test]
    fn test_build_condition_uses_placeholders_for_contains() {
        let condition = SmartPlaylistConditionApi {
            field: "title".to_string(),
            operator: "contains".to_string(),
            value: serde_json::json!("a'b%_c"),
        };

        let (sql, args) = build_condition(&condition, 1).expect("condition should be built");

        assert!(sql.contains("LIKE ?"));
        assert!(sql.contains("ESCAPE '\\'"));
        assert!(!sql.contains("a'b%_c"));
        assert_eq!(args.len(), 1);

        match &args[0] {
            SqlArg::Text(pattern) => {
                assert!(pattern.starts_with('%'));
                assert!(pattern.ends_with('%'));
                assert!(pattern.contains("\\%"));
                assert!(pattern.contains("\\_"));
            }
            SqlArg::I64(_) => panic!("expected text SQL arg"),
        }
    }

    #[test]
    fn test_build_filter_clause_uses_bound_patterns() {
        let (sql, args) = build_filter_clause(Some("rock_%"));

        assert!(sql.contains("s.title LIKE ?"));
        assert!(sql.contains("ar.name LIKE ?"));
        assert!(sql.contains("al.name LIKE ?"));
        assert_eq!(args.len(), 3);

        for arg in args {
            match arg {
                SqlArg::Text(pattern) => {
                    assert!(pattern.starts_with('%'));
                    assert!(pattern.ends_with('%'));
                    assert!(pattern.contains("\\_"));
                    assert!(pattern.contains("\\%"));
                }
                SqlArg::I64(_) => panic!("expected text SQL arg"),
            }
        }
    }

    #[test]
    fn test_build_condition_rating_binds_user_id() {
        let condition = SmartPlaylistConditionApi {
            field: "rating".to_string(),
            operator: "eq".to_string(),
            value: serde_json::json!(5),
        };

        let (sql, args) = build_condition(&condition, 42).expect("condition should be built");

        assert!(sql.contains("r.user_id = ?"));
        assert!(!sql.contains("42"));
        assert_eq!(args.len(), 2);

        match (&args[0], &args[1]) {
            (SqlArg::I64(user_id), SqlArg::I64(rating)) => {
                assert_eq!(*user_id, 42);
                assert_eq!(*rating, 5);
            }
            _ => panic!("expected integer SQL args"),
        }
    }

    #[test]
    fn test_build_condition_play_starts() {
        let condition = SmartPlaylistConditionApi {
            field: "playStarts".to_string(),
            operator: "gte".to_string(),
            value: serde_json::json!(5),
        };

        let (sql, args) = build_condition(&condition, 42).expect("condition should be built");

        assert!(sql.contains("COALESCE(ps.play_starts, 0) >= ?"));
        assert_eq!(args.len(), 1);

        match &args[0] {
            SqlArg::I64(value) => {
                assert_eq!(*value, 5);
            }
            _ => panic!("expected integer SQL arg"),
        }
    }
}
