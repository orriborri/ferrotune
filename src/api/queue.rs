//! Server-side playback queue management for Ferrotune Admin API.
//!
//! This module provides endpoints for managing play queues server-side:
//! - Queue creation from various sources (album, artist, playlist, library, etc.)
//! - Paginated queue fetching for virtualized rendering
//! - Queue modifications (add, remove, move)
//! - Shuffle toggle with server-side shuffle state
//! - Repeat mode management
//!
//! The queue is fully server-authoritative - the client sends play intents and
//! the server materializes and stores the queue. Shuffle indices are generated
//! and stored server-side for consistent behavior across sessions.

use crate::api::auth::FerrotuneAuthenticatedUser;
use crate::api::common::browse::song_to_response_with_stats;
use crate::api::common::models::SongResponse;
use crate::api::common::search::{search_songs_for_queue, SearchParams};
use crate::api::common::sorting;
use crate::api::common::starring::{get_ratings_map, get_starred_map};
use crate::api::inline_thumbnails::{get_song_thumbnails_base64, InlineImagesParam};
use crate::api::queue_live::{shuffle_order, LiveEntry, LiveSource};
use crate::api::smart_playlists::get_smart_playlist_songs_by_id;
use crate::api::{AppState, SessionEvent};
use crate::db::models::{
    ItemType, PlayQueue, PlayQueueUpNext, QueueEntryWithSong, QueueSourceType, RepeatMode, Song,
};
use crate::db::queries;
use crate::db::repo;
use crate::error::{Error, FerrotuneApiError, FerrotuneApiResult};
use axum::{
    extract::{Path, Query, State},
    Json,
};
use rand::{rngs::StdRng, seq::SliceRandom, SeedableRng};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use ts_rs::TS;

// ============================================================================
// Request/Response Types
// ============================================================================

/// Request to start a new queue from a source
#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct StartQueueRequest {
    /// Playback session ID (required for multi-session support)
    pub session_id: Option<String>,
    /// Type of source (library, album, artist, playlist, genre, favorites, etc.)
    pub source_type: String,
    /// ID of the source (album ID, artist ID, playlist ID, genre name, etc.)
    pub source_id: Option<String>,
    /// Display name of the source
    pub source_name: Option<String>,
    /// Index of the song to start playing (0-based, in the original order)
    #[serde(default)]
    #[ts(type = "number")]
    pub start_index: usize,
    /// ID of the song the client intends to play (for verification against index)
    /// If the song at start_index doesn't match this ID, the server will find the
    /// correct index for this song in the materialized queue. This handles cases
    /// where songs are duplicated (e.g., in playlists) or the list changed.
    pub start_song_id: Option<String>,
    /// Whether to enable shuffle when starting
    #[serde(default)]
    pub shuffle: bool,
    /// Repeat mode (off, all, one)
    #[serde(default)]
    pub repeat_mode: Option<String>,
    /// Optional filters to apply (JSON object)
    #[ts(type = "Record<string, unknown> | null")]
    pub filters: Option<serde_json::Value>,
    /// Optional sort criteria (JSON object)
    #[ts(type = "Record<string, unknown> | null")]
    pub sort: Option<serde_json::Value>,
    /// Optional explicit song IDs (for search results, history, or custom queues)
    /// When provided, these songs are used instead of materializing from source_type
    pub song_ids: Option<Vec<String>>,
    /// Multiple sources to concatenate. The first occurrence of each song wins.
    #[serde(default)]
    pub sources: Vec<QueueSourceRequest>,
    /// Whether to include inline cover art thumbnails (small or medium)
    pub inline_images: Option<String>,
    /// Client ID of the requesting client (used for auto-claiming ownership)
    pub client_id: Option<String>,
    /// Client name of the requesting client (used for auto-claiming ownership)
    pub client_name: Option<String>,
    /// When true, the server broadcasts QueueUpdated instead of QueueChanged,
    /// so other clients update their queue UI without restarting playback.
    /// Used when the queue is swapped but the current song should keep playing
    /// (e.g., starting song radio for the currently playing song).
    #[serde(default)]
    pub keep_playing: bool,
}

/// A queue source used by batch collection actions.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct QueueSourceRequest {
    pub source_type: String,
    pub source_id: Option<String>,
    /// Filters to apply when materializing this source, like a queue start's
    /// `filters` (e.g. a view's text filter).
    #[serde(default)]
    #[ts(optional, type = "Record<string, unknown>")]
    pub filters: Option<serde_json::Value>,
    /// Sort to apply when materializing this source.
    #[serde(default)]
    #[ts(optional, type = "Record<string, unknown>")]
    pub sort: Option<serde_json::Value>,
}

/// Response after starting a queue
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct StartQueueResponse {
    /// Total number of songs in the queue (source list + up next)
    pub total_count: usize,
    /// Current index in the queue (display order, shuffle-aware)
    pub current_index: usize,
    /// Number of upcoming "up next" songs
    pub up_next_count: usize,
    /// Whether shuffle is enabled
    pub is_shuffled: bool,
    /// Repeat mode
    pub repeat_mode: String,
    /// Queue source information
    pub source: QueueSourceInfo,
    /// Initial window of songs around the current position
    pub window: QueueWindow,
}

/// A window of songs in the queue
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct QueueWindow {
    /// Offset of this window in the queue
    pub offset: usize,
    /// Songs in this window
    pub songs: Vec<QueueSongEntry>,
}

/// A song entry in the queue with its position info
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct QueueSongEntry {
    /// Unique identifier for this queue entry (allows same song multiple times)
    pub entry_id: String,
    /// Original playlist entry_id when queue was materialized from a playlist
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_entry_id: Option<String>,
    /// Position in the queue (display order, accounts for shuffle)
    pub position: usize,
    /// `upNext` for songs in up next (queued by the user, not played yet),
    /// `source` for rows of the source list. Up-next songs that start playing
    /// become `source` rows.
    pub origin: String,
    /// The song data
    #[ts(type = "import('../types').Song")]
    pub song: SongResponse,
}

/// Response for getting the queue state
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct GetQueueResponse {
    /// Total number of songs in the queue (source list + up next)
    pub total_count: usize,
    /// Number of upcoming "up next" songs
    pub up_next_count: usize,
    /// Current index in the queue (display order, shuffle-aware)
    pub current_index: usize,
    /// Where this play-through started: entries from here up to
    /// `current_index` were played, the ones before it never were (a playlist
    /// started halfway). Shuffling starts a new play-through.
    pub history_start: usize,
    /// Current playback position in milliseconds
    #[ts(type = "number")]
    pub position_ms: i64,
    /// Whether shuffle is enabled
    pub is_shuffled: bool,
    /// Repeat mode
    pub repeat_mode: String,
    /// Queue source info
    pub source: QueueSourceInfo,
    /// Requested window of songs
    pub window: QueueWindow,
    /// Optimistic concurrency version — incremented on each queue mutation.
    /// Used by native clients to skip redundant invalidations when both SSE
    /// and explicit invalidation arrive for the same version.
    #[ts(type = "number")]
    pub version: i64,
}

/// Queue source information
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct QueueSourceInfo {
    /// Type of source
    #[serde(rename = "type")]
    pub source_type: String,
    /// Source ID
    pub id: Option<String>,
    /// Source display name
    pub name: Option<String>,
    /// Filters applied when the queue was created (JSON object)
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(type = "Record<string, unknown> | null")]
    pub filters: Option<serde_json::Value>,
    /// Sort configuration applied when the queue was created (JSON object with field/direction)
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(type = "{ field: string; direction: string } | null")]
    pub sort: Option<serde_json::Value>,
    /// Unique identifier for this queue instance (UUID, generated on each queue start)
    pub instance_id: String,
}

impl QueueSourceInfo {
    fn from_queue(queue: &PlayQueue) -> Self {
        Self {
            source_type: queue.source_type.clone(),
            id: queue.source_id.clone(),
            name: queue.source_name.clone(),
            filters: queue
                .filters_json
                .as_ref()
                .and_then(|s| serde_json::from_str(s).ok()),
            sort: queue
                .sort_json
                .as_ref()
                .and_then(|s| serde_json::from_str(s).ok()),
            instance_id: queue.instance_id.clone().unwrap_or_default(),
        }
    }

    fn empty() -> Self {
        Self {
            source_type: "other".to_string(),
            id: None,
            name: None,
            filters: None,
            sort: None,
            instance_id: String::new(),
        }
    }
}

/// Query parameters for paginated queue fetch
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuePaginationParams {
    /// Playback session ID
    pub session_id: Option<String>,
    /// Offset into the queue (0-based)
    #[serde(default)]
    pub offset: Option<usize>,
    /// Maximum number of songs to return
    #[serde(default)]
    pub limit: Option<usize>,
    /// Size of inline thumbnails: "small", "medium", or empty (no inline images)
    #[serde(default, flatten)]
    pub inline_images: InlineImagesParam,
}

/// Query parameters for current window fetch
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentWindowParams {
    /// Playback session ID
    pub session_id: Option<String>,
    /// Number of songs to fetch before and after current position
    #[serde(default)]
    pub radius: Option<usize>,
    /// Size of inline thumbnails: "small", "medium", or empty (no inline images)
    #[serde(default, flatten)]
    pub inline_images: InlineImagesParam,
}

/// Request to add songs to the queue
#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct AddToQueueRequest {
    /// Playback session ID
    pub session_id: Option<String>,
    /// Song IDs to add (either this OR sourceType+sourceId)
    #[serde(default)]
    pub song_ids: Vec<String>,
    /// Position in display order: "next" (after current), "end", or a number
    #[ts(type = "\"next\" | \"end\" | number")]
    pub position: AddPosition,
    /// Legacy client-provided current index. Kept for wire compatibility;
    /// up-next insertion no longer needs it.
    #[allow(dead_code)]
    pub current_index: Option<usize>,
    /// Source type for server-side materialization (e.g., "directory")
    pub source_type: Option<String>,
    /// Source ID for materialization (e.g., directory ID)
    pub source_id: Option<String>,
    /// Multiple sources to concatenate. The first occurrence of each song wins.
    #[serde(default)]
    pub sources: Vec<QueueSourceRequest>,
}

/// Position for adding songs
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum AddPosition {
    Named(String),
    Index(usize),
}

/// Request to move a song in the queue
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveInQueueRequest {
    /// Playback session ID
    pub session_id: Option<String>,
    /// Position to move from
    pub from_position: usize,
    /// Position to move to
    pub to_position: usize,
}

/// Request to toggle shuffle
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShuffleRequest {
    /// Playback session ID
    pub session_id: Option<String>,
    /// Whether to enable shuffle
    pub enabled: bool,
}

/// Request to update current position
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePositionRequest {
    /// Playback session ID
    pub session_id: Option<String>,
    /// Client ID of the audio owner applying this position update
    pub client_id: Option<String>,
    /// New current index
    pub current_index: usize,
    /// Playback position in milliseconds
    #[serde(default)]
    pub position_ms: i64,
    /// When true, generate new shuffle indices (used for repeat-all wrap-around)
    #[serde(default)]
    pub reshuffle: bool,
}

/// Request to update repeat mode
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepeatModeRequest {
    /// Playback session ID
    pub session_id: Option<String>,
    /// Repeat mode (off, all, one)
    pub mode: String,
}

/// Generic success response
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct QueueSuccessResponse {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_count: Option<usize>,
    /// Number of songs added (only for add operations)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_count: Option<usize>,
    /// Number of upcoming "up next" songs after the operation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up_next_count: Option<usize>,
}

/// Query parameters for endpoints that need session_id but don't have a request body
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionParams {
    pub session_id: Option<String>,
}

// ============================================================================
// Session-ID requirement helper
// ============================================================================

/// Maximum number of songs allowed in a single queue.
const MAX_QUEUE_SIZE: usize = 50_000;
/// Songs in a song radio: the seed and its 99 nearest neighbours, like the
/// radio pages list (which send the ids they show, since picks are random).
#[cfg_attr(not(feature = "bliss"), allow(dead_code))]
const SONG_RADIO_SIZE: usize = 100;

/// All queue endpoints require a session_id.
/// Returns 400 Bad Request if missing.
fn require_session_id(session_id: Option<&str>) -> FerrotuneApiResult<&str> {
    Ok(session_id.ok_or_else(|| Error::InvalidRequest("session_id is required".to_string()))?)
}

fn shifted_current_index_after_remove(
    current_display_index: usize,
    removed_display_position: usize,
    new_len: usize,
) -> usize {
    if new_len == 0 {
        return 0;
    }

    if removed_display_position < current_display_index {
        current_display_index - 1
    } else {
        current_display_index.min(new_len - 1)
    }
}

// ============================================================================
// Up-next queue layout
// ============================================================================

/// Cap on the explicitly queued "up next" list. It is separate from the
/// source list, so it can stay small while the source list is huge.
const MAX_UP_NEXT_SIZE: usize = 10_000;

/// One item in the queue as clients see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueDisplayItem {
    /// A row of the source list (the snapshot `queue/start` made of the
    /// album, playlist, library, …) at this source index (shuffled space).
    Source(usize),
    /// A song in up next at this index.
    UpNext(usize),
}

/// The up-next list and the display-position math around it.
///
/// Display order is `S[0..=current], U[0..n], S[current + 1..]`: up next
/// always sits right after the current track and holds only songs that
/// haven't played. When one starts playing it moves into the source list
/// (see `update_position`), so history is plain source rows and the current
/// track is always a source row: its display index equals `current_index`.
#[derive(Debug, Default, Clone)]
struct UpNextLayout {
    rows: Vec<PlayQueueUpNext>,
}

impl UpNextLayout {
    fn new(rows: Vec<PlayQueueUpNext>) -> Self {
        Self { rows }
    }

    fn len(&self) -> usize {
        self.rows.len()
    }

    fn total(&self, source_total: usize) -> usize {
        source_total + self.rows.len()
    }

    fn display_item_at(
        &self,
        display_index: usize,
        source_total: usize,
        current_index: usize,
    ) -> Option<QueueDisplayItem> {
        if source_total == 0 || display_index >= self.total(source_total) {
            return None;
        }
        Some(display_item(display_index, current_index, self.len()))
    }

    fn row(&self, index: usize) -> Option<&PlayQueueUpNext> {
        self.rows.get(index)
    }

    fn entry_ids(&self) -> Vec<String> {
        self.rows.iter().map(|row| row.entry_id.clone()).collect()
    }
}

/// Maps a display index to a source row or an up-next row.
fn display_item(
    display_index: usize,
    current_index: usize,
    up_next_len: usize,
) -> QueueDisplayItem {
    if display_index <= current_index {
        QueueDisplayItem::Source(display_index)
    } else if display_index <= current_index + up_next_len {
        QueueDisplayItem::UpNext(display_index - current_index - 1)
    } else {
        QueueDisplayItem::Source(display_index - up_next_len)
    }
}

/// Where a moved row lands. `final_index` is the row's display index after
/// the move; `current_index` and `up_next_len` describe the queue with the
/// row taken out. Landing anywhere from right after the current track to
/// right after the last up-next song puts the row in up next, so dropping a
/// song just below the current track (or below up next) queues it. Anywhere
/// else it becomes a source row. Returns the insertion index in that list.
fn drop_target(final_index: usize, current_index: usize, up_next_len: usize) -> QueueDisplayItem {
    if final_index <= current_index {
        QueueDisplayItem::Source(final_index)
    } else if final_index <= current_index + 1 + up_next_len {
        QueueDisplayItem::UpNext(final_index - current_index - 1)
    } else {
        QueueDisplayItem::Source(final_index - up_next_len)
    }
}

/// Removes the row at `source_index` from a shuffle order and returns its
/// stored position; stored positions after it shift down.
fn shuffle_remove(indices: &mut Vec<usize>, source_index: usize) -> Option<usize> {
    if source_index >= indices.len() {
        return None;
    }
    let stored = indices.remove(source_index);
    for index in indices.iter_mut() {
        if *index > stored {
            *index -= 1;
        }
    }
    Some(stored)
}

/// Makes room for `count` rows inserted at `source_index` in shuffled order
/// and returns their first stored position. They are stored right after the
/// row they follow, so turning shuffle off keeps them in the same place.
fn shuffle_insert(indices: &mut Vec<usize>, source_index: usize, count: usize) -> usize {
    let source_index = source_index.min(indices.len());
    let stored = if source_index == 0 {
        0
    } else {
        indices[source_index - 1] + 1
    };
    for index in indices.iter_mut() {
        if *index >= stored {
            *index += count;
        }
    }
    for offset in 0..count {
        indices.insert(source_index + offset, stored + offset);
    }
    stored
}

fn shuffle_json(indices: &[usize]) -> FerrotuneApiResult<String> {
    serde_json::to_string(indices)
        .map_err(|e| FerrotuneApiError(Error::Internal(format!("Failed to serialize JSON: {e}"))))
}

/// A live queue's source list as one request sees it (see `queue_live`).
struct LiveList {
    source: LiveSource,
    total: usize,
    /// The whole list in play order (shuffled when the queue is), loaded
    /// when a request needs it: shuffled windows and entry lookups.
    ordered: Option<Vec<LiveEntry>>,
}

impl LiveList {
    async fn load(
        database: &crate::db::Database,
        queue: &PlayQueue,
        user_id: i64,
    ) -> FerrotuneApiResult<Self> {
        let source = LiveSource::for_queue(queue, user_id)?;
        let total = source.count(database, user_id).await?;
        Ok(Self {
            source,
            total,
            ordered: None,
        })
    }

    /// The whole list in play order.
    async fn ordered(
        &mut self,
        database: &crate::db::Database,
        queue: &PlayQueue,
        user_id: i64,
    ) -> FerrotuneApiResult<&[LiveEntry]> {
        if self.ordered.is_none() {
            let entries = self.source.entries(database, user_id, 0, None).await?;
            let entries = if queue.is_shuffled {
                shuffle_order(
                    entries,
                    queue.shuffle_seed.unwrap_or_default(),
                    queue.shuffle_anchor_key.as_deref(),
                )
            } else {
                entries
            };
            self.total = entries.len();
            self.ordered = Some(entries);
        }
        Ok(self.ordered.as_deref().unwrap_or_default())
    }

    /// `count` entries from play-order index `start`.
    async fn range(
        &mut self,
        database: &crate::db::Database,
        queue: &PlayQueue,
        user_id: i64,
        start: usize,
        count: usize,
    ) -> FerrotuneApiResult<Vec<LiveEntry>> {
        if queue.is_shuffled || self.ordered.is_some() {
            let ordered = self.ordered(database, queue, user_id).await?;
            let start = start.min(ordered.len());
            let end = (start + count).min(ordered.len());
            return Ok(ordered[start..end].to_vec());
        }
        Ok(self
            .source
            .entries(database, user_id, start, Some(count))
            .await?)
    }

    async fn at(
        &mut self,
        database: &crate::db::Database,
        queue: &PlayQueue,
        user_id: i64,
        index: usize,
    ) -> FerrotuneApiResult<Option<LiveEntry>> {
        Ok(self
            .range(database, queue, user_id, index, 1)
            .await?
            .into_iter()
            .next())
    }
}

/// A queue as of this request: its source-list length and, for a live
/// queue, the list.
struct ResolvedQueue {
    queue: PlayQueue,
    source_total: usize,
    live: Option<LiveList>,
}

/// Load the session's queue. A live queue's cursor follows its playing
/// entry: when the list shifted (songs added or removed before it, or it was
/// moved), `current_index` is moved to where the entry is now.
async fn resolve_queue(
    database: &crate::db::Database,
    user_id: i64,
    session_id: &str,
    mut queue: PlayQueue,
) -> FerrotuneApiResult<ResolvedQueue> {
    if !queue.is_lazy {
        let source_total =
            queries::get_queue_length_by_session(database, session_id).await? as usize;
        return Ok(ResolvedQueue {
            queue,
            source_total,
            live: None,
        });
    }

    let mut live = LiveList::load(database, &queue, user_id).await?;
    if let Some(key) = queue.current_entry_key.clone() {
        let index = queue.current_index.max(0) as usize;
        let at_cursor = live.at(database, &queue, user_id, index).await?;
        if at_cursor.map(|entry| entry.key) != Some(key.clone()) {
            let found = live
                .ordered(database, &queue, user_id)
                .await?
                .iter()
                .position(|entry| entry.key == key);
            if let Some(found) = found {
                queries::update_live_queue_cursor(
                    database,
                    session_id,
                    found as i64,
                    Some(&key),
                    None,
                    None,
                )
                .await?;
                queue.current_index = found as i64;
                queue.version += 1;
            }
        }
    }
    let source_total = live.total;
    Ok(ResolvedQueue {
        queue,
        source_total,
        live: Some(live),
    })
}

/// Load the session's queue, or 404.
async fn require_queue(
    database: &crate::db::Database,
    user_id: i64,
    session_id: &str,
) -> FerrotuneApiResult<ResolvedQueue> {
    let queue = queries::get_play_queue_by_session(database, session_id, user_id)
        .await?
        .ok_or_else(|| Error::NotFound("No queue found".to_string()))?;
    resolve_queue(database, user_id, session_id, queue).await
}

/// Live queues read their list on demand and have no stored rows, so
/// anything that edits the source list stores it first (as ids, in one
/// statement). Returns the queue as it is afterwards.
async fn ensure_materialized(
    state: &AppState,
    user_id: i64,
    session_id: &str,
    queue: PlayQueue,
    live: Option<LiveList>,
) -> FerrotuneApiResult<PlayQueue> {
    if !queue.is_lazy {
        return Ok(queue);
    }
    let live = match live {
        Some(live) => live,
        None => LiveList::load(&state.database, &queue, user_id).await?,
    };
    let entries = live
        .source
        .entries(&state.database, user_id, 0, None)
        .await?;
    if entries.len() > MAX_QUEUE_SIZE {
        return Err(FerrotuneApiError(Error::InvalidRequest(format!(
            "This queue has {} songs; queues of more than {} songs can't be edited",
            entries.len(),
            MAX_QUEUE_SIZE
        ))));
    }
    let shuffle = if queue.is_shuffled {
        let positions: std::collections::HashMap<&str, usize> = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.key.as_str(), index))
            .collect();
        let indices: Vec<usize> = shuffle_order(
            entries.clone(),
            queue.shuffle_seed.unwrap_or_default(),
            queue.shuffle_anchor_key.as_deref(),
        )
        .iter()
        .map(|entry| positions[entry.key.as_str()])
        .collect();
        Some(shuffle_json(&indices)?)
    } else {
        None
    };
    let rows: Vec<(String, Option<String>)> = entries
        .into_iter()
        .map(|entry| (entry.song_id, entry.source_entry_id))
        .collect();
    queries::materialize_live_queue_entries(
        &state.database,
        user_id,
        session_id,
        &rows,
        shuffle.as_deref(),
    )
    .await?;
    invalidate_shuffle_cache(state, user_id).await;
    Ok(
        queries::get_play_queue_by_session(&state.database, session_id, user_id)
            .await?
            .ok_or_else(|| Error::NotFound("No queue found".to_string()))?,
    )
}

/// The stored shuffle order of a shuffled queue.
fn queue_shuffle_indices(queue: &PlayQueue, source_total: usize) -> Vec<usize> {
    queue
        .shuffle_indices()
        .unwrap_or_else(|| (0..source_total).collect())
}

/// A source-list row loaded for one queue window.
struct SourceWindowItem {
    source_index: usize,
    entry_id: String,
    source_entry_id: Option<String>,
    song: Song,
}

fn song_from_queue_entry(entry: &QueueEntryWithSong) -> Song {
    Song {
        id: entry.id.clone(),
        title: entry.title.clone(),
        album_id: entry.album_id.clone(),
        album_name: entry.album_name.clone(),
        artist_id: entry.artist_id.clone(),
        artist_name: entry.artist_name.clone(),
        track_number: entry.track_number,
        disc_number: entry.disc_number,
        year: entry.year,
        genre: entry.genre.clone(),
        duration: entry.duration,
        bitrate: entry.bitrate,
        file_path: entry.file_path.clone(),
        file_size: entry.file_size,
        file_format: entry.file_format.clone(),
        created_at: entry.created_at,
        updated_at: entry.updated_at,
        play_count: entry.play_count,
        last_played: entry.last_played,
        starred_at: entry.starred_at,
        cover_art_hash: entry.cover_art_hash.clone(),
        cover_art_width: entry.cover_art_width,
        cover_art_height: entry.cover_art_height,
        original_replaygain_track_gain: entry.original_replaygain_track_gain,
        original_replaygain_track_peak: entry.original_replaygain_track_peak,
        computed_replaygain_track_gain: entry.computed_replaygain_track_gain,
        computed_replaygain_track_peak: entry.computed_replaygain_track_peak,
        play_starts: None,
        listening_seconds: None,
        like_count: None,
        last_liked: None,
    }
}

fn source_item_from_entry(entry: QueueEntryWithSong) -> SourceWindowItem {
    let source_index = entry.queue_position.max(0) as usize;
    SourceWindowItem {
        source_index,
        entry_id: entry.entry_id.clone(),
        source_entry_id: entry.source_entry_id.clone(),
        song: song_from_queue_entry(&entry),
    }
}

/// Load source rows for a contiguous source-index range.
#[allow(clippy::too_many_arguments)]
async fn load_source_items(
    database: &crate::db::Database,
    state: &AppState,
    user_id: i64,
    session_id: &str,
    queue: &PlayQueue,
    live: Option<&mut LiveList>,
    source_total: usize,
    start: usize,
    count: usize,
) -> FerrotuneApiResult<Vec<SourceWindowItem>> {
    let end = (start + count).min(source_total);
    if start >= end {
        return Ok(vec![]);
    }

    if queue.is_lazy {
        let live = live.ok_or_else(|| Error::Internal("live queue without its list".into()))?;
        let entries = live
            .range(database, queue, user_id, start, end - start)
            .await?;
        let song_ids: Vec<String> = entries.iter().map(|entry| entry.song_id.clone()).collect();
        let songs: std::collections::HashMap<String, Song> =
            repo::browse::get_songs_by_ids_for_user(database, &song_ids, user_id)
                .await?
                .into_iter()
                .map(|song| (song.id.clone(), song))
                .collect();
        return Ok(entries
            .into_iter()
            .enumerate()
            .filter_map(|(offset, entry)| {
                let song = songs.get(&entry.song_id)?.clone();
                Some(SourceWindowItem {
                    source_index: start + offset,
                    // Keyed by the entry, so it stays when the list shifts.
                    entry_id: format!("live-{}", entry.key),
                    source_entry_id: entry.source_entry_id,
                    song,
                })
            })
            .collect());
    }

    if queue.is_shuffled {
        let indices = get_shuffle_indices(
            state,
            user_id,
            queue.shuffle_seed,
            queue.shuffle_indices_json.as_deref(),
            source_total,
        )
        .await;

        let mapping: Vec<(usize, usize)> = (start..end)
            .filter_map(|source_index| {
                indices
                    .get(source_index)
                    .map(|&original| (source_index, original))
            })
            .collect();
        let original_positions: Vec<usize> =
            mapping.iter().map(|(_, original)| *original).collect();

        let entries = queries::get_queue_entries_at_positions_by_session(
            database,
            session_id,
            &original_positions,
        )
        .await?;
        let mut by_position: std::collections::HashMap<i64, QueueEntryWithSong> = entries
            .into_iter()
            .map(|entry| (entry.queue_position, entry))
            .collect();

        let mut items = Vec::with_capacity(mapping.len());
        for (source_index, original) in mapping {
            if let Some(entry) = by_position.remove(&(original as i64)) {
                let mut item = source_item_from_entry(entry);
                item.source_index = source_index;
                items.push(item);
            }
        }
        Ok(items)
    } else {
        let entries =
            queries::get_queue_entries_range_by_session(database, session_id, start, end - start)
                .await?;
        Ok(entries.into_iter().map(source_item_from_entry).collect())
    }
}

/// Build a window of the queue as clients see it (source list + up next).
#[allow(clippy::too_many_arguments)]
async fn build_queue_window(
    database: &crate::db::Database,
    state: &AppState,
    user_id: i64,
    session_id: &str,
    queue: &PlayQueue,
    live: Option<&mut LiveList>,
    layout: &UpNextLayout,
    source_total: usize,
    offset: usize,
    limit: usize,
    inline_size: Option<crate::thumbnails::ThumbnailSize>,
) -> FerrotuneApiResult<QueueWindow> {
    let total = layout.total(source_total);
    let end = (offset + limit).min(total);
    if offset >= end {
        return Ok(QueueWindow {
            offset,
            songs: vec![],
        });
    }

    let current_index = queue.current_index.max(0) as usize;
    let display_items: Vec<(usize, QueueDisplayItem)> = (offset..end)
        .filter_map(|display_index| {
            layout
                .display_item_at(display_index, source_total, current_index)
                .map(|item| (display_index, item))
        })
        .collect();

    let mut min_source = usize::MAX;
    let mut max_source = 0usize;
    for (_, item) in &display_items {
        if let QueueDisplayItem::Source(source_index) = item {
            min_source = min_source.min(*source_index);
            max_source = max_source.max(*source_index);
        }
    }

    let source_items = if min_source == usize::MAX {
        vec![]
    } else {
        load_source_items(
            database,
            state,
            user_id,
            session_id,
            queue,
            live,
            source_total,
            min_source,
            max_source - min_source + 1,
        )
        .await?
    };
    let source_by_index: std::collections::HashMap<usize, SourceWindowItem> = source_items
        .into_iter()
        .map(|item| (item.source_index, item))
        .collect();

    let up_next_song_ids: Vec<String> = display_items
        .iter()
        .filter_map(|(_, item)| match item {
            QueueDisplayItem::UpNext(index) => layout.row(*index).map(|row| row.song_id.clone()),
            QueueDisplayItem::Source(_) => None,
        })
        .collect();
    let up_next_songs = if up_next_song_ids.is_empty() {
        vec![]
    } else {
        repo::browse::get_songs_by_ids_for_user(database, &up_next_song_ids, user_id).await?
    };
    let up_next_song_map: std::collections::HashMap<String, Song> = up_next_songs
        .into_iter()
        .map(|song| (song.id.clone(), song))
        .collect();

    let mut items: Vec<(usize, String, Option<String>, &'static str, Song)> =
        Vec::with_capacity(display_items.len());
    for (display_index, item) in display_items {
        match item {
            QueueDisplayItem::Source(source_index) => {
                if let Some(source) = source_by_index.get(&source_index) {
                    items.push((
                        display_index,
                        source.entry_id.clone(),
                        source.source_entry_id.clone(),
                        "source",
                        source.song.clone(),
                    ));
                }
            }
            QueueDisplayItem::UpNext(index) => {
                if let Some(row) = layout.row(index) {
                    if let Some(song) = up_next_song_map.get(&row.song_id) {
                        items.push((
                            display_index,
                            row.entry_id.clone(),
                            None,
                            "upNext",
                            song.clone(),
                        ));
                    }
                }
            }
        }
    }

    build_window_from_items(database, user_id, &items, offset, inline_size).await
}

/// Build a `QueueWindow` from display items.
async fn build_window_from_items(
    database: &crate::db::Database,
    user_id: i64,
    items: &[(usize, String, Option<String>, &'static str, Song)],
    offset: usize,
    inline_size: Option<crate::thumbnails::ThumbnailSize>,
) -> FerrotuneApiResult<QueueWindow> {
    if items.is_empty() {
        return Ok(QueueWindow {
            offset,
            songs: vec![],
        });
    }

    let song_ids: Vec<String> = items
        .iter()
        .map(|(_, _, _, _, song)| song.id.clone())
        .collect();
    let starred_map = get_starred_map(database, user_id, ItemType::Song, &song_ids).await?;
    let ratings_map = get_ratings_map(database, user_id, ItemType::Song, &song_ids).await?;
    let likes_map =
        crate::db::repo::song_likes::song_like_map(database, user_id, &song_ids).await?;

    let thumbnails = if let Some(size) = inline_size {
        let song_thumbnail_data: Vec<(String, Option<String>)> = items
            .iter()
            .map(|(_, _, _, _, song)| (song.id.clone(), song.album_id.clone()))
            .collect();
        get_song_thumbnails_base64(database, &song_thumbnail_data, size).await
    } else {
        std::collections::HashMap::new()
    };

    let songs = items
        .iter()
        .map(|(display_index, entry_id, source_entry_id, origin, song)| {
            let song_id = song.id.clone();
            let mut owned = song.clone();
            if let Some(likes) = likes_map.get(&song_id) {
                owned.like_count = Some(likes.like_count);
                owned.last_liked = likes.last_liked;
            }
            let song_response = song_to_response_with_stats(
                owned,
                None,
                starred_map.get(&song_id).cloned(),
                ratings_map.get(&song_id).copied(),
                None,
                None,
                thumbnails.get(&song_id).cloned(),
            );
            QueueSongEntry {
                entry_id: entry_id.clone(),
                source_entry_id: source_entry_id.clone(),
                position: *display_index,
                origin: origin.to_string(),
                song: song_response,
            }
        })
        .collect();

    Ok(QueueWindow { offset, songs })
}

/// Broadcast a QueueChanged event to all SSE subscribers of a session
async fn broadcast_queue_changed(state: &AppState, session_id: &str) {
    state
        .session_manager
        .broadcast(session_id, SessionEvent::QueueChanged)
        .await;
}

/// Broadcast a queue-updated event (metadata change only, no playback restart).
async fn broadcast_queue_updated(state: &AppState, session_id: &str) {
    state
        .session_manager
        .broadcast(
            session_id,
            SessionEvent::QueueUpdated {
                source_client_id: None,
            },
        )
        .await;
}

/// Broadcast that a client moved the queue position. Naming the client lets
/// it skip refetching the queue it just moved.
/// Tell sessions whose live queue plays this playlist to refetch it, after
/// the playlist's songs changed. Best effort: a client that misses it sees
/// the change on its next queue read.
pub(crate) async fn notify_live_playlist_queues(state: &AppState, playlist_id: &str) {
    match queries::live_queue_sessions_for_source(
        &state.database,
        QueueSourceType::Playlist.as_str(),
        playlist_id,
    )
    .await
    {
        Ok(sessions) => {
            for session_id in sessions {
                broadcast_queue_updated(state, &session_id).await;
            }
        }
        Err(e) => tracing::warn!("Failed to find live queues of playlist {playlist_id}: {e}"),
    }
}

async fn broadcast_position_updated(state: &AppState, session_id: &str, client_id: &str) {
    state
        .session_manager
        .broadcast(
            session_id,
            SessionEvent::QueueUpdated {
                source_client_id: Some(client_id.to_string()),
            },
        )
        .await;
}

// ============================================================================
// Endpoints
// ============================================================================

/// POST /api/queue/start - Start a new queue from a source
///
/// A playlist's songs (`(position, entry_id, song)` in playlist order) in the
/// order and with the text filter of the playlist page, which the page query
/// decides: queues started from a sorted or filtered playlist view match it.
async fn playlist_view_order(
    database: &crate::db::Database,
    playlist_id: &str,
    user_id: i64,
    songs_with_positions: Vec<(i64, String, crate::db::models::Song)>,
    sort_field: Option<&str>,
    sort_dir: Option<&str>,
    text_filter: Option<&str>,
) -> FerrotuneApiResult<Vec<(String, crate::db::models::Song)>> {
    use crate::db::repo::playlists::{PlaylistEntryPageOptions, PlaylistEntryTypeFilter};

    let options = PlaylistEntryPageOptions {
        offset: 0,
        limit: i64::MAX as u64,
        sort: crate::api::playlists::playlist_entry_sort(sort_field, user_id)?,
        descending: sort_dir == Some("desc"),
        search_tokens: text_filter
            .map(crate::api::common::search::parse_search_tokens)
            .unwrap_or_default(),
        entry_type: PlaylistEntryTypeFilter::Song,
    };
    let page =
        crate::db::repo::playlists::page_playlist_entries(database, playlist_id, &options).await?;
    let mut by_position: std::collections::HashMap<i64, (String, crate::db::models::Song)> =
        songs_with_positions
            .into_iter()
            .map(|(position, entry_id, song)| (position, (entry_id, song)))
            .collect();
    Ok(page
        .entries
        .iter()
        .filter_map(|entry| by_position.remove(&entry.position))
        .collect())
}

/// Materializes a queue from the specified source (album, artist, playlist, etc.),
/// optionally applying shuffle and storing the result server-side.
///
/// If `song_ids` is provided, those songs are used directly instead of
/// materializing from the source. This is useful for history or custom queues
/// where the client has an explicit list of songs.
///
/// For library/search sources, the server will use `filters` and `sort` to
/// reproduce the song list. The `source_id` field is used as the search query
/// for search-type sources.
///
/// Playlists, the library, searches, genres and folders start live queues
/// (see `queue_live`): only a count and the first window are read.
pub async fn start_queue(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Json(request): Json<StartQueueRequest>,
) -> FerrotuneApiResult<Json<StartQueueResponse>> {
    let source_type: QueueSourceType = request.source_type.parse().map_err(|_| {
        Error::InvalidRequest(format!("Invalid source type: {}", request.source_type))
    })?;

    let session_id = require_session_id(request.session_id.as_deref())?;
    let repeat_mode = request.repeat_mode.as_deref().unwrap_or("off").to_string();
    let filters_json = request.filters.as_ref().map(|f| f.to_string());
    let sort_json = request.sort.as_ref().map(|s| s.to_string());
    let settings = QueueSettings {
        session_id,
        source_type,
        repeat_mode: &repeat_mode,
        filters_json: filters_json.as_deref(),
        sort_json: sort_json.as_deref(),
    };

    // Parse inline_images option
    let inline_size = match request.inline_images.as_deref() {
        Some("small") => Some(crate::thumbnails::ThumbnailSize::Small),
        Some("medium") => Some(crate::thumbnails::ThumbnailSize::Medium),
        _ => None,
    };

    let live_source = if request.song_ids.is_none() && request.sources.is_empty() {
        LiveSource::for_source(
            user.user_id,
            source_type,
            request.source_id.as_deref(),
            request.filters.as_ref(),
            request.sort.as_ref(),
        )?
    } else {
        None
    };
    let live_started = match live_source {
        Some(source) => start_live_queue(&state, user.user_id, &request, &settings, source).await?,
        None => None,
    };
    let started = match live_started {
        Some(started) => started,
        None => start_stored_queue(&state, user.user_id, &request, &settings).await?,
    };
    let StartedQueue {
        total_count,
        current_index,
        is_shuffled,
        starting_song_id,
        mut live,
    } = started;

    // Invalidate shuffle cache since queue changed
    invalidate_shuffle_cache(&state, user.user_id).await;

    // Update last_played_at for playlist/smart playlist sources
    if let Some(ref source_id) = request.source_id {
        match source_type {
            QueueSourceType::Playlist => {
                crate::db::repo::playlists::touch_playlist_last_played(&state.database, source_id)
                    .await?;
            }
            QueueSourceType::SmartPlaylist => {
                crate::db::repo::playlists::touch_smart_playlist_last_played(
                    &state.database,
                    source_id,
                )
                .await?;
            }
            _ => {}
        }
    }

    // Fetch the queue to get the created_at timestamp
    let queue = queries::get_play_queue_by_session(&state.database, session_id, user.user_id)
        .await?
        .ok_or_else(|| Error::NotFound("Queue not found after creation".to_string()))?;

    // A fresh queue never carries over the previous queue's up-next entries.
    let layout = UpNextLayout::default();
    let window_start = current_index.saturating_sub(50);
    let window_end = (current_index + 51).min(total_count);
    let window = build_queue_window(
        &state.database,
        &state,
        user.user_id,
        session_id,
        &queue,
        live.as_mut(),
        &layout,
        total_count,
        window_start,
        window_end - window_start,
        inline_size,
    )
    .await?;

    // Explicit playback may claim ownership when there is no live owner. The
    // OwnerChanged event must be sent before QueueChanged so clients know who
    // the owner is when processing the queue.
    if let Some(ref client_id) = request.client_id {
        let session = queries::get_session(&state.database, session_id, user.user_id)
            .await?
            .ok_or_else(|| Error::NotFound("Session not found".to_string()))?;
        let owner_is_disconnected = match session.owner_client_id.as_deref() {
            Some(owner_id) => {
                !state
                    .session_manager
                    .is_client_connected(session_id, owner_id)
                    .await
            }
            None => true,
        };

        if owner_is_disconnected {
            let client_name = request
                .client_name
                .as_deref()
                .unwrap_or("ferrotune-web")
                .to_string();
            queries::update_session_owner(
                &state.database,
                session_id,
                Some(client_id),
                &client_name,
            )
            .await?;
            state
                .session_manager
                .broadcast(
                    session_id,
                    SessionEvent::OwnerChanged {
                        owner_client_id: Some(client_id.clone()),
                        owner_client_name: Some(client_name),
                        resume_playback: None,
                        position_ms: None,
                    },
                )
                .await;
        }
    }

    // Update last_playing_at since playback is about to start — this resets the
    // inactivity timer so the background task doesn't immediately disown us.
    queries::touch_session_last_playing_at(&state.database, session_id).await?;

    // Broadcast to SSE subscribers: QueueUpdated (no playback restart) when
    // keep_playing is set, QueueChanged (full restart) otherwise.
    if request.keep_playing {
        broadcast_queue_updated(&state, session_id).await;
    } else {
        broadcast_queue_changed(&state, session_id).await;
    }

    // Record explicit playback start event
    if let Some(song_id) = starting_song_id {
        let trigger_type = if request.shuffle { "shuffle" } else { "direct" };
        let explicit_start = request.start_song_id.is_some();
        if let Err(e) = crate::db::repo::listening::create_playback_start(
            &state.database,
            user.user_id,
            &song_id,
            Some(session_id),
            Some(&request.source_type),
            request.source_id.as_deref(),
            request.client_name.as_deref(),
            Some(trigger_type),
            explicit_start,
        )
        .await
        {
            tracing::warn!("Failed to log playback start for song {}: {:?}", song_id, e);
        }
    }

    Ok(Json(StartQueueResponse {
        total_count,
        current_index,
        up_next_count: 0,
        is_shuffled,
        repeat_mode,
        source: QueueSourceInfo::from_queue(&queue),
        window,
    }))
}

/// What starting a queue produced, for the shared tail of `start_queue`.
struct StartedQueue {
    total_count: usize,
    current_index: usize,
    is_shuffled: bool,
    starting_song_id: Option<String>,
    live: Option<LiveList>,
}

/// Settings a new queue takes from the start request.
struct QueueSettings<'a> {
    session_id: &'a str,
    source_type: QueueSourceType,
    repeat_mode: &'a str,
    filters_json: Option<&'a str>,
    sort_json: Option<&'a str>,
}

impl<'a> QueueSettings<'a> {
    fn new_queue(
        &self,
        request: &'a StartQueueRequest,
        current_index: usize,
        shuffle_seed: Option<i64>,
        shuffle_indices_json: Option<&'a str>,
    ) -> queries::NewQueue<'a> {
        queries::NewQueue {
            source_type: self.source_type.as_str(),
            source_id: request.source_id.as_deref(),
            source_name: request.source_name.as_deref(),
            current_index: current_index as i64,
            is_shuffled: shuffle_seed.is_some(),
            shuffle_seed,
            shuffle_indices_json,
            repeat_mode: self.repeat_mode,
            filters_json: self.filters_json,
            sort_json: self.sort_json,
            changed_by: "ferrotune",
        }
    }
}

/// A text search with fewer matches than this is padded with fuzzy matches
/// (`search_songs_for_queue`), so it is stored rather than read live.
const FUZZY_SUPPLEMENT_LIMIT: usize = 50;

/// Start a live queue: count the list, find the start entry and store only
/// the cursor. `None` when the request needs a stored queue instead: it
/// starts on a song the user disabled (which a live list leaves out), or it
/// is a text search small enough to get fuzzy matches.
async fn start_live_queue(
    state: &AppState,
    user_id: i64,
    request: &StartQueueRequest,
    settings: &QueueSettings<'_>,
    source: LiveSource,
) -> FerrotuneApiResult<Option<StartedQueue>> {
    let database = &state.database;
    if let Some(start_song_id) = request.start_song_id.as_ref() {
        if get_disabled_song_ids(database, user_id)
            .await?
            .contains(start_song_id)
        {
            return Ok(None);
        }
    }
    let total = source.count(database, user_id).await?;
    if source.is_text_search() && total < FUZZY_SUPPLEMENT_LIMIT {
        return Ok(None);
    }
    if total == 0 {
        return Err(FerrotuneApiError(Error::NotFound(
            "No songs found for this source".to_string(),
        )));
    }

    // The client's index counts the rows it showed, which may include
    // disabled songs; the start song's id settles which row was meant (the
    // nearest one when a playlist repeats it).
    let requested = request.start_index.min(total - 1);
    let at_requested = source
        .entries(database, user_id, requested, Some(1))
        .await?
        .into_iter()
        .next();
    let (start_index, start_entry) = match (&request.start_song_id, at_requested) {
        (Some(song_id), Some(entry)) if &entry.song_id == song_id => (requested, entry),
        (Some(song_id), at_requested) => {
            let all = source.entries(database, user_id, 0, None).await?;
            match all
                .iter()
                .enumerate()
                .filter(|(_, entry)| &entry.song_id == song_id)
                .min_by_key(|(index, _)| index.abs_diff(requested))
            {
                Some((index, entry)) => (index, entry.clone()),
                None => match at_requested {
                    Some(entry) => (requested, entry),
                    None => return Ok(None),
                },
            }
        }
        (None, Some(entry)) => (requested, entry),
        (None, None) => return Ok(None),
    };

    let (current_index, current_entry, shuffle) = if request.shuffle {
        // Shuffle without a chosen song starts anywhere.
        let anchor = if request.start_song_id.is_none() && request.start_index == 0 {
            use rand::RngExt;
            let index = rand::rng().random_range(0..total);
            source
                .entries(database, user_id, index, Some(1))
                .await?
                .into_iter()
                .next()
                .unwrap_or(start_entry)
        } else {
            start_entry
        };
        (0, anchor, Some(rand::random::<u64>() as i64))
    } else {
        (start_index, start_entry, None)
    };

    queries::create_queue_for_session(
        database,
        user_id,
        settings.session_id,
        settings.new_queue(request, current_index, shuffle, None),
        queries::NewQueueSource::Live {
            current_entry_key: &current_entry.key,
            shuffle_anchor_key: shuffle.map(|_| current_entry.key.as_str()),
        },
    )
    .await?;

    Ok(Some(StartedQueue {
        total_count: total,
        current_index,
        is_shuffled: shuffle.is_some(),
        starting_song_id: Some(current_entry.song_id),
        live: Some(LiveList {
            source,
            total,
            ordered: None,
        }),
    }))
}

/// Start a queue that stores its source list as rows.
async fn start_stored_queue(
    state: &AppState,
    user_id: i64,
    request: &StartQueueRequest,
    settings: &QueueSettings<'_>,
) -> FerrotuneApiResult<StartedQueue> {
    let source_type = settings.source_type;
    // For playlists with missing entries, we need to track position mappings
    // to correctly translate the client's start_index (based on full playlist positions)
    // to the actual index in the materialized songs array
    let mut position_to_index_map: Option<std::collections::HashMap<i64, usize>> = None;

    // Track playlist entry_ids alongside songs for "now playing" indicator stability
    // These are kept in sync with the songs vec through all transformations
    let mut playlist_entry_ids: Option<Vec<String>> = None;

    // Get songs either from explicit IDs or by materializing from source
    let songs = if let Some(ref song_ids) = request.song_ids {
        // Use explicit song IDs provided by client
        if song_ids.is_empty() {
            return Err(FerrotuneApiError(Error::NotFound(
                "No songs provided".to_string(),
            )));
        }
        repo::browse::get_songs_by_ids_for_user(&state.database, song_ids, user_id).await?
    } else if !request.sources.is_empty() {
        materialize_queue_sources(&state.database, user_id, &request.sources).await?
    } else if source_type == QueueSourceType::Playlist {
        // For playlists, use the position-aware function to handle missing entries
        let playlist_id = request
            .source_id
            .as_deref()
            .ok_or_else(|| Error::InvalidRequest("Playlist ID required".to_string()))?;
        let songs_with_positions =
            queries::get_playlist_songs_with_positions(&state.database, playlist_id, user_id)
                .await?;

        // Extract text filter from filters JSON
        let text_filter = request
            .filters
            .as_ref()
            .and_then(|f| f.get("filter"))
            .and_then(|v| v.as_str());

        // Check if custom sorting or filtering is requested
        let has_custom_sort = request
            .sort
            .as_ref()
            .and_then(|s| s.get("field"))
            .and_then(|v| v.as_str())
            .is_some();
        let has_filter = text_filter.is_some();

        // Build position-to-index mapping for start_index translation
        // Only useful when using playlist's natural order (no custom sort or filter)
        if !has_custom_sort && !has_filter {
            let mut mapping = std::collections::HashMap::new();
            for (idx, (position, _, _)) in songs_with_positions.iter().enumerate() {
                mapping.insert(*position, idx);
            }
            position_to_index_map = Some(mapping);
        }

        // A sorted or filtered view takes its order from the playlist page's
        // query, so the queue matches the list the user saw
        let sort_field = request
            .sort
            .as_ref()
            .and_then(|s| s.get("field"))
            .and_then(|v| v.as_str());
        let sort_dir = request
            .sort
            .as_ref()
            .and_then(|s| s.get("direction"))
            .and_then(|v| v.as_str());
        let paired: Vec<(String, crate::db::models::Song)> = if has_custom_sort || has_filter {
            playlist_view_order(
                &state.database,
                playlist_id,
                user_id,
                songs_with_positions,
                sort_field,
                sort_dir,
                text_filter,
            )
            .await?
        } else {
            songs_with_positions
                .into_iter()
                .map(|(_, entry_id, song)| (entry_id, song))
                .collect()
        };

        // Split into separate vecs
        let (entry_ids, songs): (Vec<String>, Vec<crate::db::models::Song>) =
            paired.into_iter().unzip();
        playlist_entry_ids = Some(entry_ids);

        songs
    } else {
        // Materialize songs from the source
        materialize_queue_songs(
            &state.database,
            user_id,
            source_type,
            request.source_id.as_deref(),
            request.filters.as_ref(),
            request.sort.as_ref(),
        )
        .await?
    };

    // Filter out disabled songs UNLESS:
    // 1. The user provided explicit song IDs with only 1 song (direct playback)
    // 2. The start_song_id matches a disabled song (playing a specific disabled track)
    let should_filter_disabled = {
        // Direct single-song playback should NOT filter
        let is_direct_single_playback = request
            .song_ids
            .as_ref()
            .map(|ids| ids.len() == 1)
            .unwrap_or(false);

        !is_direct_single_playback
    };

    let songs = if should_filter_disabled {
        // Get disabled song IDs for this user
        let disabled_ids = get_disabled_song_ids(&state.database, user_id).await?;

        if disabled_ids.is_empty() {
            songs
        } else {
            // Filter out disabled songs, but keep the start_song if it was explicitly requested
            let keep_song_id = request.start_song_id.as_ref();

            // If we have playlist entry_ids, filter them in sync with songs
            if let Some(ref mut entry_ids) = playlist_entry_ids {
                let mut filtered_songs = Vec::new();
                let mut filtered_entry_ids = Vec::new();
                for (song, eid) in songs.into_iter().zip(entry_ids.drain(..)) {
                    if !disabled_ids.contains(&song.id) || Some(&song.id) == keep_song_id {
                        filtered_songs.push(song);
                        filtered_entry_ids.push(eid);
                    }
                }
                *entry_ids = filtered_entry_ids;
                filtered_songs
            } else {
                songs
                    .into_iter()
                    .filter(|s| !disabled_ids.contains(&s.id) || Some(&s.id) == keep_song_id)
                    .collect()
            }
        }
    } else {
        songs
    };

    if songs.is_empty() {
        return Err(FerrotuneApiError(Error::NotFound(
            "No songs found for this source".to_string(),
        )));
    }

    let total_count = songs.len();

    if total_count > MAX_QUEUE_SIZE {
        return Err(FerrotuneApiError(Error::InvalidRequest(format!(
            "Queue size {} exceeds maximum of {}",
            total_count, MAX_QUEUE_SIZE
        ))));
    }

    let song_ids: Vec<String> = songs.iter().map(|s| s.id.clone()).collect();

    // Translate start_index for playlists with missing entries
    // The client sends the position in the full playlist (including gaps),
    // but we need the index in our materialized songs array
    let mut start_index = if let Some(ref mapping) = position_to_index_map {
        // Try to find exact position match first
        if let Some(&idx) = mapping.get(&(request.start_index as i64)) {
            idx
        } else {
            // Position not found (might be a missing entry position)
            // Find the nearest valid position that's <= the requested position
            let requested_pos = request.start_index as i64;
            mapping
                .iter()
                .filter(|(&pos, _)| pos <= requested_pos)
                .max_by_key(|(&pos, _)| pos)
                .map(|(_, &idx)| idx)
                .unwrap_or(0)
        }
    } else {
        request.start_index.min(total_count.saturating_sub(1))
    };

    // Verify start_song_id matches the song at start_index
    // If not, find the correct index for the intended song
    // This handles cases where:
    // - Songs were deleted/changed between client view and server materialization
    // - Duplicates exist in playlists and client clicked on a different instance
    if let Some(ref intended_song_id) = request.start_song_id {
        let song_at_index = song_ids.get(start_index);
        if song_at_index != Some(intended_song_id) {
            // Song at index doesn't match - find the correct index
            if let Some(correct_index) = song_ids.iter().position(|id| id == intended_song_id) {
                start_index = correct_index;
            }
            // If the song isn't found at all, keep the original start_index
            // (the song may have been deleted)
        }
    }

    let mut chosen_start_index = start_index;

    // Handle shuffle - when starting shuffled playback without a specific song selected,
    // pick a random starting position for a true shuffle experience
    let (is_shuffled, shuffle_seed, shuffle_indices, current_index) = if request.shuffle {
        let seed = rand::random::<u64>() as i64;

        // If no specific song was requested (start_song_id is None) and start_index is 0,
        // the user pressed "Shuffle" to start from a random position
        let effective_start =
            if request.start_song_id.is_none() && start_index == 0 && total_count > 0 {
                use rand::RngExt;
                rand::rng().random_range(0..total_count)
            } else {
                start_index
            };
        chosen_start_index = effective_start;

        let indices = generate_shuffle_indices(total_count, effective_start, seed as u64);
        let indices_json = serde_json::to_string(&indices)
            .map_err(|e| Error::Internal(format!("Failed to serialize JSON: {e}")))?;
        // The current song is at position 0 in the shuffled indices
        (true, Some(seed), Some(indices_json), 0i64)
    } else {
        (false, None, None, start_index as i64)
    };

    let starting_song_id = song_ids.get(chosen_start_index).cloned();

    let entries: Vec<(String, Option<String>)> = song_ids
        .into_iter()
        .enumerate()
        .map(|(index, song_id)| {
            let source_entry_id = playlist_entry_ids
                .as_ref()
                .and_then(|ids| ids.get(index))
                .cloned();
            (song_id, source_entry_id)
        })
        .collect();
    queries::create_queue_for_session(
        &state.database,
        user_id,
        settings.session_id,
        settings.new_queue(
            request,
            current_index as usize,
            shuffle_seed,
            shuffle_indices.as_deref(),
        ),
        queries::NewQueueSource::Stored(&entries),
    )
    .await?;

    Ok(StartedQueue {
        total_count,
        current_index: current_index as usize,
        is_shuffled,
        starting_song_id,
        live: None,
    })
}

/// GET /api/queue - Get the current queue with pagination
pub async fn get_queue(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Query(params): Query<QueuePaginationParams>,
) -> FerrotuneApiResult<Json<GetQueueResponse>> {
    let session_id = require_session_id(params.session_id.as_deref())?;
    let queue = match queries::get_play_queue_by_session(&state.database, session_id, user.user_id)
        .await?
    {
        Some(q) => q,
        None => {
            return Ok(Json(GetQueueResponse {
                total_count: 0,
                up_next_count: 0,
                current_index: 0,
                history_start: 0,
                position_ms: 0,
                is_shuffled: false,
                repeat_mode: "off".to_string(),
                source: QueueSourceInfo::empty(),
                window: QueueWindow {
                    offset: 0,
                    songs: vec![],
                },
                version: 0,
            }));
        }
    };

    let offset = params.offset.unwrap_or(0);
    let limit = params.limit.unwrap_or(50).min(200);
    let inline_size = params.inline_images.get_size();

    let ResolvedQueue {
        queue,
        source_total,
        mut live,
    } = resolve_queue(&state.database, user.user_id, session_id, queue).await?;
    let layout =
        UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);
    let total_count = layout.total(source_total);
    let current_index = queue.current_index.max(0) as usize;
    let window = build_queue_window(
        &state.database,
        &state,
        user.user_id,
        session_id,
        &queue,
        live.as_mut(),
        &layout,
        source_total,
        offset,
        limit,
        inline_size,
    )
    .await?;

    Ok(Json(GetQueueResponse {
        total_count,
        up_next_count: layout.len(),
        current_index,
        history_start: queue.history_start(),
        position_ms: queue.position_ms,
        is_shuffled: queue.is_shuffled,
        repeat_mode: queue.repeat_mode.clone(),
        source: QueueSourceInfo::from_queue(&queue),
        window,
        version: queue.version,
    }))
}

/// GET /api/queue/current-window - Get songs around current position
pub async fn get_current_window(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Query(params): Query<CurrentWindowParams>,
) -> FerrotuneApiResult<Json<GetQueueResponse>> {
    let session_id = require_session_id(params.session_id.as_deref())?;
    let queue = match queries::get_play_queue_by_session(&state.database, session_id, user.user_id)
        .await?
    {
        Some(q) => q,
        None => {
            return Ok(Json(GetQueueResponse {
                total_count: 0,
                up_next_count: 0,
                current_index: 0,
                history_start: 0,
                position_ms: 0,
                is_shuffled: false,
                repeat_mode: "off".to_string(),
                source: QueueSourceInfo::empty(),
                window: QueueWindow {
                    offset: 0,
                    songs: vec![],
                },
                version: 0,
            }));
        }
    };

    let radius = params.radius.unwrap_or(20);
    let inline_size = params.inline_images.get_size();

    let ResolvedQueue {
        queue,
        source_total,
        mut live,
    } = resolve_queue(&state.database, user.user_id, session_id, queue).await?;
    let layout =
        UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);
    let total_count = layout.total(source_total);
    let current_index = queue.current_index.max(0) as usize;

    let start = current_index.saturating_sub(radius);
    let end = (current_index + radius + 1).min(total_count);
    let window = build_queue_window(
        &state.database,
        &state,
        user.user_id,
        session_id,
        &queue,
        live.as_mut(),
        &layout,
        source_total,
        start,
        end - start,
        inline_size,
    )
    .await?;

    Ok(Json(GetQueueResponse {
        total_count,
        up_next_count: layout.len(),
        current_index,
        history_start: queue.history_start(),
        position_ms: queue.position_ms,
        is_shuffled: queue.is_shuffled,
        repeat_mode: queue.repeat_mode.clone(),
        source: QueueSourceInfo::from_queue(&queue),
        window,
        version: queue.version,
    }))
}

/// POST /api/queue/add - Add songs to the up-next queue
///
/// `next` prepends the batch to the up-next list, `end` appends it. The
/// source list is never touched, so a live queue stays live.
pub async fn add_to_queue(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Json(request): Json<AddToQueueRequest>,
) -> FerrotuneApiResult<Json<QueueSuccessResponse>> {
    let session_id = require_session_id(request.session_id.as_deref())?;
    let ResolvedQueue {
        queue,
        source_total,
        ..
    } = require_queue(&state.database, user.user_id, session_id).await?;
    let manual_total =
        queries::count_up_next_by_session(&state.database, session_id).await? as usize;

    // Up next is a snapshot of the songs as they are now.
    let song_ids: Vec<String> = if !request.song_ids.is_empty() {
        // Only songs the caller can see; hidden Podcast Library songs are skipped.
        repo::browse::get_songs_by_ids_for_user(&state.database, &request.song_ids, user.user_id)
            .await?
            .into_iter()
            .map(|song| song.id)
            .collect()
    } else if !request.sources.is_empty() {
        materialize_queue_source_ids(&state.database, user.user_id, &request.sources).await?
    } else if let (Some(source_type), Some(source_id)) = (request.source_type, request.source_id) {
        let source = QueueSourceRequest {
            source_type,
            source_id: Some(source_id),
            filters: None,
            sort: None,
        };
        materialize_queue_source_ids(&state.database, user.user_id, &[source]).await?
    } else {
        return Err(FerrotuneApiError(Error::InvalidRequest(
            "Either songIds or sourceType+sourceId required".to_string(),
        )));
    };

    if song_ids.is_empty() {
        let layout =
            UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);
        return Ok(Json(QueueSuccessResponse {
            success: true,
            new_index: Some(queue.current_index.max(0) as usize),
            total_count: Some(layout.total(source_total)),
            added_count: Some(0),
            up_next_count: Some(layout.len()),
        }));
    }

    if manual_total + song_ids.len() > MAX_UP_NEXT_SIZE {
        return Err(FerrotuneApiError(Error::InvalidRequest(format!(
            "Adding {} songs would exceed the maximum up-next size of {}",
            song_ids.len(),
            MAX_UP_NEXT_SIZE
        ))));
    }
    // A live source list isn't stored, so only stored ones count here.
    if !queue.is_lazy && source_total + manual_total + song_ids.len() > MAX_QUEUE_SIZE {
        return Err(FerrotuneApiError(Error::InvalidRequest(format!(
            "Adding {} songs would exceed maximum queue size of {}",
            song_ids.len(),
            MAX_QUEUE_SIZE
        ))));
    }

    let added_count = song_ids.len();
    let mut rows: Vec<(String, String, i64)> = Vec::with_capacity(added_count);
    let mut entry_ids: Vec<String> = Vec::with_capacity(added_count);
    for song_id in song_ids {
        let entry_id = uuid::Uuid::new_v4().to_string();
        entry_ids.push(entry_id.clone());
        rows.push((entry_id, song_id, 0));
    }

    match &request.position {
        AddPosition::Named(name) if name == "next" => {
            // Prepend the batch, preserving the selection order.
            let min = queries::min_up_next_sequence(&state.database, session_id)
                .await?
                .unwrap_or(0);
            let base = min - added_count as i64;
            for (offset, row) in rows.iter_mut().enumerate() {
                row.2 = base + offset as i64;
            }
            queries::insert_up_next_entries(&state.database, user.user_id, session_id, &rows)
                .await?;
        }
        AddPosition::Named(name) if name == "end" => {
            let max = queries::max_up_next_sequence(&state.database, session_id)
                .await?
                .unwrap_or(0);
            let base = max + 1;
            for (offset, row) in rows.iter_mut().enumerate() {
                row.2 = base + offset as i64;
            }
            queries::insert_up_next_entries(&state.database, user.user_id, session_id, &rows)
                .await?;
        }
        AddPosition::Index(index) => {
            let existing = queries::list_up_next_by_session(&state.database, session_id).await?;
            let mut upcoming: Vec<(String, String, i64)> = existing
                .into_iter()
                .map(|row| (row.entry_id, row.song_id, row.sequence))
                .collect();
            let insert_at = (*index).min(upcoming.len());
            upcoming.splice(insert_at..insert_at, rows.iter().cloned());
            let sequence_rows: Vec<(String, i64)> = upcoming
                .iter()
                .enumerate()
                .map(|(offset, (entry_id, _, _))| (entry_id.clone(), offset as i64))
                .collect();
            queries::insert_up_next_entries(&state.database, user.user_id, session_id, &rows)
                .await?;
            queries::update_up_next_sequences(&state.database, session_id, &sequence_rows).await?;
        }
        AddPosition::Named(_) => {
            // Unknown named positions behave like "end".
            let max = queries::max_up_next_sequence(&state.database, session_id)
                .await?
                .unwrap_or(0);
            let base = max + 1;
            for (offset, row) in rows.iter_mut().enumerate() {
                row.2 = base + offset as i64;
            }
            queries::insert_up_next_entries(&state.database, user.user_id, session_id, &rows)
                .await?;
        }
    }

    let layout =
        UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);
    let total_count = layout.total(source_total);
    let new_current_index = queue.current_index.max(0) as usize;

    broadcast_queue_updated(&state, session_id).await;

    Ok(Json(QueueSuccessResponse {
        success: true,
        new_index: Some(new_current_index),
        total_count: Some(total_count),
        added_count: Some(added_count),
        up_next_count: Some(layout.len()),
    }))
}

/// DELETE /api/queue/{position} - Remove a song from the queue
pub async fn remove_from_queue(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(position): Path<usize>,
    Query(params): Query<SessionParams>,
) -> FerrotuneApiResult<Json<QueueSuccessResponse>> {
    let session_id = require_session_id(params.session_id.as_deref())?;
    let ResolvedQueue {
        queue,
        source_total,
        mut live,
    } = require_queue(&state.database, user.user_id, session_id).await?;
    let layout =
        UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);
    let current_source_index = queue.current_index.max(0) as usize;
    let item = layout
        .display_item_at(position, source_total, current_source_index)
        .ok_or_else(|| Error::NotFound("Position not found in queue".to_string()))?;

    let mut new_source_total = source_total;
    let mut new_source_index = current_source_index;

    match item {
        QueueDisplayItem::Source(source_index) => {
            let queue =
                ensure_materialized(&state, user.user_id, session_id, queue, live.take()).await?;
            let (stored, shuffle) = if queue.is_shuffled {
                let mut indices = queue_shuffle_indices(&queue, source_total);
                let stored = shuffle_remove(&mut indices, source_index).ok_or_else(|| {
                    FerrotuneApiError(Error::NotFound("Position not found in queue".to_string()))
                })?;
                (stored, Some(shuffle_json(&indices)?))
            } else {
                (source_index, None)
            };

            new_source_total = source_total.saturating_sub(1);
            new_source_index = shifted_current_index_after_remove(
                current_source_index,
                source_index,
                new_source_total,
            );
            // Removing a played song shortens the history.
            let played_count = (queue.history_start()..current_source_index)
                .contains(&source_index)
                .then(|| queue.played_count - 1);

            queries::apply_queue_edit(
                &state.database,
                user.user_id,
                session_id,
                queries::QueueEdit {
                    remove_entry_at: Some(stored as i64),
                    current_index: new_source_index as i64,
                    shuffle_indices_json: shuffle,
                    played_count,
                    ..Default::default()
                },
            )
            .await?;
            if queue.is_shuffled {
                invalidate_shuffle_cache(&state, user.user_id).await;
            }
        }
        QueueDisplayItem::UpNext(index) => {
            let entry_id = layout
                .row(index)
                .map(|row| row.entry_id.clone())
                .ok_or_else(|| Error::NotFound("Position not found in queue".to_string()))?;
            queries::delete_up_next_entry_by_session(&state.database, session_id, &entry_id)
                .await?;
        }
    }

    let layout =
        UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);

    broadcast_queue_updated(&state, session_id).await;

    Ok(Json(QueueSuccessResponse {
        success: true,
        new_index: Some(new_source_index),
        total_count: Some(layout.total(new_source_total)),
        added_count: None,
        up_next_count: Some(layout.len()),
    }))
}

/// POST /api/queue/move - Move a song to a new position
pub async fn move_in_queue(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Json(request): Json<MoveInQueueRequest>,
) -> FerrotuneApiResult<Json<QueueSuccessResponse>> {
    let session_id = require_session_id(request.session_id.as_deref())?;
    let ResolvedQueue {
        queue,
        source_total,
        mut live,
    } = require_queue(&state.database, user.user_id, session_id).await?;
    let layout =
        UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);
    let current_index = queue.current_index.max(0) as usize;
    let display_total = layout.total(source_total);
    let from_item = layout
        .display_item_at(request.from_position, source_total, current_index)
        .ok_or_else(|| Error::InvalidRequest("From position out of range".to_string()))?;
    if request.to_position >= display_total {
        return Err(FerrotuneApiError(Error::InvalidRequest(
            "To position out of range".to_string(),
        )));
    }

    let unchanged = |new_index| {
        Ok(Json(QueueSuccessResponse {
            success: true,
            new_index: Some(new_index),
            total_count: Some(display_total),
            added_count: None,
            up_next_count: Some(layout.len()),
        }))
    };
    if request.from_position == request.to_position {
        return unchanged(current_index);
    }

    // Describe the queue without the moved row, then place it by where it
    // lands (`to_position` is its display index after the move). The playing
    // track moves within the source list and up next stays right after it.
    let (current_without, target) = if request.from_position == current_index {
        let to = if request.to_position <= current_index {
            request.to_position
        } else {
            request
                .to_position
                .saturating_sub(layout.len())
                .max(current_index)
        };
        if to == current_index {
            return unchanged(current_index);
        }
        (current_index, QueueDisplayItem::Source(to))
    } else {
        let current_without = current_index - usize::from(request.from_position < current_index);
        let up_next_without =
            layout.len() - usize::from(matches!(from_item, QueueDisplayItem::UpNext(_)));
        (
            current_without,
            drop_target(request.to_position, current_without, up_next_without),
        )
    };
    let moving_current = request.from_position == current_index;

    let new_current_index = match (from_item, target) {
        (QueueDisplayItem::UpNext(from), QueueDisplayItem::UpNext(to)) => {
            let mut order = layout.entry_ids();
            let moved = order.remove(from);
            order.insert(to.min(order.len()), moved);
            let sequence_rows: Vec<(String, i64)> = order
                .into_iter()
                .enumerate()
                .map(|(sequence, entry_id)| (entry_id, sequence as i64))
                .collect();
            queries::update_up_next_sequences(&state.database, session_id, &sequence_rows).await?;
            current_index
        }
        (QueueDisplayItem::Source(from), QueueDisplayItem::Source(to)) => {
            let queue =
                ensure_materialized(&state, user.user_id, session_id, queue, live.take()).await?;
            let new_current = if moving_current {
                to
            } else {
                current_without + usize::from(to <= current_without)
            };
            if queue.is_shuffled {
                let mut indices = queue_shuffle_indices(&queue, source_total);
                if from >= indices.len() {
                    return Err(FerrotuneApiError(Error::InvalidRequest(
                        "Position out of range".to_string(),
                    )));
                }
                let moved = indices.remove(from);
                indices.insert(to.min(indices.len()), moved);
                queries::apply_queue_edit(
                    &state.database,
                    user.user_id,
                    session_id,
                    queries::QueueEdit {
                        current_index: new_current as i64,
                        shuffle_indices_json: Some(shuffle_json(&indices)?),
                        ..Default::default()
                    },
                )
                .await?;
                invalidate_shuffle_cache(&state, user.user_id).await;
            } else {
                let moved = queries::move_in_queue_by_session(
                    &state.database,
                    session_id,
                    from as i64,
                    to as i64,
                )
                .await?;
                if !moved {
                    return Err(FerrotuneApiError(Error::NotFound(
                        "Position not found in queue".to_string(),
                    )));
                }
                queries::update_queue_cursor_by_session(
                    &state.database,
                    session_id,
                    new_current as i64,
                    queue.position_ms,
                    None,
                )
                .await?;
            }
            new_current
        }
        (QueueDisplayItem::Source(from), QueueDisplayItem::UpNext(to)) => {
            let queue =
                ensure_materialized(&state, user.user_id, session_id, queue, live.take()).await?;
            let (stored, shuffle) = if queue.is_shuffled {
                let mut indices = queue_shuffle_indices(&queue, source_total);
                let stored = shuffle_remove(&mut indices, from).ok_or_else(|| {
                    FerrotuneApiError(Error::NotFound("Position not found in queue".to_string()))
                })?;
                (stored, Some(shuffle_json(&indices)?))
            } else {
                (from, None)
            };
            let entry = queries::get_queue_entries_at_positions_by_session(
                &state.database,
                session_id,
                &[stored],
            )
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| {
                FerrotuneApiError(Error::NotFound("Position not found in queue".to_string()))
            })?;

            let mut order = layout.entry_ids();
            order.insert(to.min(order.len()), entry.entry_id.clone());
            queries::apply_queue_edit(
                &state.database,
                user.user_id,
                session_id,
                queries::QueueEdit {
                    remove_entry_at: Some(stored as i64),
                    insert_up_next: vec![(entry.entry_id.clone(), entry.id.clone())],
                    up_next_order: Some(order),
                    current_index: current_without as i64,
                    shuffle_indices_json: shuffle,
                    ..Default::default()
                },
            )
            .await?;
            if queue.is_shuffled {
                invalidate_shuffle_cache(&state, user.user_id).await;
            }
            current_without
        }
        (QueueDisplayItem::UpNext(from), QueueDisplayItem::Source(to)) => {
            let queue =
                ensure_materialized(&state, user.user_id, session_id, queue, live.take()).await?;
            let row = layout
                .row(from)
                .ok_or_else(|| FerrotuneApiError(Error::NotFound("Row not found".to_string())))?
                .clone();
            let (stored, shuffle) = if queue.is_shuffled {
                let mut indices = queue_shuffle_indices(&queue, source_total);
                let stored = shuffle_insert(&mut indices, to, 1);
                (stored, Some(shuffle_json(&indices)?))
            } else {
                (to, None)
            };
            let new_current = current_without + usize::from(to <= current_without);
            queries::apply_queue_edit(
                &state.database,
                user.user_id,
                session_id,
                queries::QueueEdit {
                    remove_up_next: vec![row.entry_id.clone()],
                    insert_entries: Some((stored as i64, vec![(row.entry_id, row.song_id)])),
                    current_index: new_current as i64,
                    shuffle_indices_json: shuffle,
                    ..Default::default()
                },
            )
            .await?;
            if queue.is_shuffled {
                invalidate_shuffle_cache(&state, user.user_id).await;
            }
            new_current
        }
    };

    let layout =
        UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);

    broadcast_queue_updated(&state, session_id).await;

    Ok(Json(QueueSuccessResponse {
        success: true,
        new_index: Some(new_current_index),
        total_count: Some(layout.total(source_total)),
        added_count: None,
        up_next_count: Some(layout.len()),
    }))
}

/// POST /api/queue/shuffle - Toggle shuffle mode
pub async fn toggle_shuffle(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Json(request): Json<ShuffleRequest>,
) -> FerrotuneApiResult<Json<QueueSuccessResponse>> {
    let session_id = require_session_id(request.session_id.as_deref())?;
    let ResolvedQueue {
        queue,
        source_total: total_count,
        live,
    } = require_queue(&state.database, user.user_id, session_id).await?;
    let current_index = queue.current_index as usize;

    if let Some(mut live) = live {
        let database = &state.database;
        let current = live
            .at(database, &queue, user.user_id, current_index)
            .await?;
        let current_key = current
            .as_ref()
            .map(|entry| entry.key.clone())
            .or_else(|| queue.current_entry_key.clone());
        let (shuffle, new_index) = if request.enabled {
            // The playing entry starts the new shuffle.
            let shuffle = queries::LiveShuffle {
                is_shuffled: true,
                seed: Some(rand::random::<u64>() as i64),
                anchor_key: current_key.as_deref(),
                current_index: 0,
                current_entry_key: current_key.as_deref(),
                position_ms: queue.position_ms,
            };
            (shuffle, 0)
        } else {
            let source_order = live.source.entries(database, user.user_id, 0, None).await?;
            let index = current_key
                .as_deref()
                .and_then(|key| source_order.iter().position(|entry| entry.key == key))
                .unwrap_or(current_index.min(total_count.saturating_sub(1)));
            let shuffle = queries::LiveShuffle {
                is_shuffled: false,
                seed: None,
                anchor_key: None,
                current_index: index as i64,
                current_entry_key: current_key.as_deref(),
                position_ms: queue.position_ms,
            };
            (shuffle, index)
        };
        if !queries::update_live_queue_shuffle(database, session_id, shuffle, Some(queue.version))
            .await?
        {
            return Err(FerrotuneApiError(Error::InvalidRequest(
                "Queue was modified concurrently, please retry".to_string(),
            )));
        }
        let layout =
            UpNextLayout::new(queries::list_up_next_by_session(database, session_id).await?);
        broadcast_queue_updated(&state, session_id).await;
        return Ok(Json(QueueSuccessResponse {
            success: true,
            new_index: Some(new_index),
            total_count: Some(layout.total(total_count)),
            added_count: None,
            up_next_count: Some(layout.len()),
        }));
    }

    if request.enabled {
        // Enable shuffle - current song goes to position 0, all others shuffled after it
        let seed = rand::random::<u64>() as i64;

        // In shuffled mode, current_index is in the shuffled space.
        // We need to find which original index is currently playing.
        // For a non-shuffled queue, current_index IS the original index.
        let original_index = if queue.is_shuffled {
            // Already shuffled — look up the original index from existing shuffle indices
            let indices = get_shuffle_indices(
                &state,
                user.user_id,
                queue.shuffle_seed,
                queue.shuffle_indices_json.as_deref(),
                total_count,
            )
            .await;
            indices.get(current_index).copied().unwrap_or(current_index)
        } else {
            current_index
        };

        let indices = generate_shuffle_indices(total_count, original_index, seed as u64);
        let indices_json = serde_json::to_string(&indices)
            .map_err(|e| Error::Internal(format!("Failed to serialize JSON: {e}")))?;

        // Current song is now at shuffled position 0
        let updated = queries::update_queue_shuffle_by_session(
            &state.database,
            session_id,
            true,
            Some(seed),
            Some(&indices_json),
            0, // Current song is at position 0 in shuffled order
            queue.position_ms,
            Some(queue.version),
        )
        .await?;

        if !updated {
            return Err(FerrotuneApiError(Error::InvalidRequest(
                "Queue was modified concurrently, please retry".to_string(),
            )));
        }

        // Invalidate old cache and prime the new one
        invalidate_shuffle_cache(&state, user.user_id).await;

        let layout =
            UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);

        broadcast_queue_updated(&state, session_id).await;

        Ok(Json(QueueSuccessResponse {
            success: true,
            new_index: Some(0),
            total_count: Some(layout.total(total_count)),
            added_count: None,
            up_next_count: Some(layout.len()),
        }))
    } else {
        // Disable shuffle - restore original order
        // Look up the original index of the currently-playing song from shuffle indices
        let indices = get_shuffle_indices(
            &state,
            user.user_id,
            queue.shuffle_seed,
            queue.shuffle_indices_json.as_deref(),
            total_count,
        )
        .await;
        let original_index = indices.get(current_index).copied().unwrap_or(current_index);

        let updated = queries::update_queue_shuffle_by_session(
            &state.database,
            session_id,
            false,
            None,
            None,
            original_index as i64,
            queue.position_ms,
            Some(queue.version),
        )
        .await?;

        if !updated {
            return Err(FerrotuneApiError(Error::InvalidRequest(
                "Queue was modified concurrently, please retry".to_string(),
            )));
        }

        // Invalidate shuffle cache
        invalidate_shuffle_cache(&state, user.user_id).await;

        let layout =
            UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);

        broadcast_queue_updated(&state, session_id).await;

        Ok(Json(QueueSuccessResponse {
            success: true,
            new_index: Some(original_index),
            total_count: Some(layout.total(total_count)),
            added_count: None,
            up_next_count: Some(layout.len()),
        }))
    }
}

/// POST /api/queue/position - Update current position
pub async fn update_position(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Json(request): Json<UpdatePositionRequest>,
) -> FerrotuneApiResult<Json<QueueSuccessResponse>> {
    let session_id = require_session_id(request.session_id.as_deref())?;
    let request_client_id = request
        .client_id
        .as_deref()
        .filter(|client_id| !client_id.is_empty())
        .ok_or_else(|| {
            FerrotuneApiError(Error::InvalidRequest(
                "clientId is required to update queue position".to_string(),
            ))
        })?;

    let session = queries::get_session(&state.database, session_id, user.user_id)
        .await?
        .ok_or_else(|| Error::NotFound("Session not found".to_string()))?;

    if session.owner_client_id.as_deref() != Some(request_client_id) {
        let owner_is_disconnected = match session.owner_client_id.as_deref() {
            Some(owner_id) => {
                !state
                    .session_manager
                    .is_client_connected(session_id, owner_id)
                    .await
            }
            None => true,
        };

        let request_client_name = state
            .session_manager
            .get_client_name(session_id, request_client_id)
            .await;

        if owner_is_disconnected {
            let Some(client_name) = request_client_name else {
                return Err(FerrotuneApiError(Error::Forbidden(
                    "Only the session owner can update queue position".to_string(),
                )));
            };
            queries::update_session_owner(
                &state.database,
                session_id,
                Some(request_client_id),
                &client_name,
            )
            .await?;
            state
                .session_manager
                .broadcast(
                    session_id,
                    SessionEvent::OwnerChanged {
                        owner_client_id: Some(request_client_id.to_string()),
                        owner_client_name: Some(client_name),
                        resume_playback: None,
                        position_ms: None,
                    },
                )
                .await;
        } else {
            return Err(FerrotuneApiError(Error::Forbidden(
                "Only the session owner can update queue position".to_string(),
            )));
        }
    }

    let ResolvedQueue {
        queue,
        source_total,
        mut live,
    } = require_queue(&state.database, user.user_id, session_id).await?;
    let layout =
        UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);
    let display_total = layout.total(source_total);
    let current_source_index = queue.current_index.max(0) as usize;

    if request.current_index >= display_total {
        return Err(FerrotuneApiError(Error::InvalidRequest(
            "Position out of range".to_string(),
        )));
    }

    // Handle reshuffle (e.g., repeat-all wrap-around in shuffle mode)
    if request.reshuffle && queue.is_shuffled {
        let seed = rand::random::<u64>() as i64;
        use rand::RngExt;
        let start = rand::rng().random_range(0..source_total);
        if let Some(live) = live.as_mut() {
            // A new seed, starting from a random entry.
            let anchor = live
                .source
                .entries(&state.database, user.user_id, start, Some(1))
                .await?
                .into_iter()
                .next()
                .map(|entry| entry.key);
            queries::update_live_queue_shuffle(
                &state.database,
                session_id,
                queries::LiveShuffle {
                    is_shuffled: true,
                    seed: Some(seed),
                    anchor_key: anchor.as_deref(),
                    current_index: 0,
                    current_entry_key: anchor.as_deref(),
                    position_ms: 0,
                },
                None,
            )
            .await?;
        } else {
            let indices = generate_shuffle_indices(source_total, start, seed as u64);
            let indices_json = serde_json::to_string(&indices)
                .map_err(|e| Error::Internal(format!("Failed to serialize JSON: {e}")))?;

            queries::update_queue_shuffle_by_session(
                &state.database,
                session_id,
                true,
                Some(seed),
                Some(&indices_json),
                0,
                0,
                None,
            )
            .await?;
        }

        invalidate_shuffle_cache(&state, user.user_id).await;

        let layout =
            UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);

        broadcast_queue_changed(&state, session_id).await;

        return Ok(Json(QueueSuccessResponse {
            success: true,
            new_index: Some(0),
            total_count: Some(layout.total(source_total)),
            added_count: None,
            up_next_count: Some(layout.len()),
        }));
    }

    let item = layout
        .display_item_at(request.current_index, source_total, current_source_index)
        .ok_or_else(|| {
            FerrotuneApiError(Error::InvalidRequest("Position out of range".to_string()))
        })?;

    let (new_index, display_total) = match item {
        QueueDisplayItem::Source(source_index) => {
            if let Some(live) = live.as_mut() {
                let entry = live
                    .at(&state.database, &queue, user.user_id, source_index)
                    .await?;
                queries::update_live_queue_cursor(
                    &state.database,
                    session_id,
                    source_index as i64,
                    entry.as_ref().map(|entry| entry.key.as_str()),
                    Some(request.position_ms),
                    Some(queue.played_count_at(source_index)),
                )
                .await?;
            } else {
                queries::update_queue_cursor_by_session(
                    &state.database,
                    session_id,
                    source_index as i64,
                    request.position_ms,
                    Some(queue.played_count_at(source_index)),
                )
                .await?;
            }
            (source_index, display_total)
        }
        QueueDisplayItem::UpNext(index) => {
            // The up-next song starts playing: it and any up-next songs
            // jumped over move into the source list right after the current
            // track, in order. They are ordinary history from now on. Display
            // positions don't change.
            let queue =
                ensure_materialized(&state, user.user_id, session_id, queue, live.take()).await?;
            let played: Vec<(String, String)> = layout.rows[..=index]
                .iter()
                .map(|row| (row.entry_id.clone(), row.song_id.clone()))
                .collect();
            let insert_at = current_source_index + 1;
            let (stored, shuffle) = if queue.is_shuffled {
                let mut indices = queue_shuffle_indices(&queue, source_total);
                let stored = shuffle_insert(&mut indices, insert_at, played.len());
                (stored, Some(shuffle_json(&indices)?))
            } else {
                (insert_at, None)
            };
            let new_index = current_source_index + played.len();
            queries::apply_queue_edit(
                &state.database,
                user.user_id,
                session_id,
                queries::QueueEdit {
                    remove_up_next: played
                        .iter()
                        .map(|(entry_id, _)| entry_id.clone())
                        .collect(),
                    insert_entries: Some((stored as i64, played)),
                    current_index: new_index as i64,
                    shuffle_indices_json: shuffle,
                    position_ms: Some(request.position_ms),
                    played_count: Some(queue.played_count_at(new_index)),
                    ..Default::default()
                },
            )
            .await?;
            if queue.is_shuffled {
                invalidate_shuffle_cache(&state, user.user_id).await;
            }
            (new_index, display_total)
        }
    };

    let up_next_count =
        queries::count_up_next_by_session(&state.database, session_id).await? as usize;

    broadcast_position_updated(&state, session_id, request_client_id).await;

    Ok(Json(QueueSuccessResponse {
        success: true,
        new_index: Some(new_index),
        total_count: Some(display_total),
        added_count: None,
        up_next_count: Some(up_next_count),
    }))
}

/// POST /api/queue/repeat - Update repeat mode
pub async fn update_repeat_mode(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Json(request): Json<RepeatModeRequest>,
) -> FerrotuneApiResult<Json<QueueSuccessResponse>> {
    let session_id = require_session_id(request.session_id.as_deref())?;
    // Verify session belongs to user
    queries::get_session(&state.database, session_id, user.user_id)
        .await?
        .ok_or_else(|| Error::NotFound("Session not found".to_string()))?;
    // Validate repeat mode
    let mode: RepeatMode = request
        .mode
        .parse()
        .map_err(|_| Error::InvalidRequest(format!("Invalid repeat mode: {}", request.mode)))?;

    queries::update_queue_repeat_mode_by_session(&state.database, session_id, mode.as_str())
        .await?;

    broadcast_queue_updated(&state, session_id).await;

    Ok(Json(QueueSuccessResponse {
        success: true,
        new_index: None,
        total_count: None,
        added_count: None,
        up_next_count: None,
    }))
}

/// DELETE /api/queue - Clear the entire queue
pub async fn clear_queue(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Query(params): Query<SessionParams>,
) -> FerrotuneApiResult<Json<QueueSuccessResponse>> {
    let session_id = require_session_id(params.session_id.as_deref())?;
    // Verify session belongs to user
    queries::get_session(&state.database, session_id, user.user_id)
        .await?
        .ok_or_else(|| Error::NotFound("Session not found".to_string()))?;
    queries::clear_queue_by_session(&state.database, session_id).await?;

    broadcast_queue_changed(&state, session_id).await;

    Ok(Json(QueueSuccessResponse {
        success: true,
        new_index: None,
        total_count: Some(0),
        added_count: None,
        up_next_count: Some(0),
    }))
}

/// DELETE /api/queue/up-next - Clear the explicitly queued songs
///
/// Removes every up-next song. The source list stays untouched, so playback
/// continues with it.
pub async fn clear_up_next(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Query(params): Query<SessionParams>,
) -> FerrotuneApiResult<Json<QueueSuccessResponse>> {
    let session_id = require_session_id(params.session_id.as_deref())?;
    let ResolvedQueue {
        queue,
        source_total,
        ..
    } = require_queue(&state.database, user.user_id, session_id).await?;
    queries::delete_up_next_by_session(&state.database, session_id).await?;

    let layout =
        UpNextLayout::new(queries::list_up_next_by_session(&state.database, session_id).await?);
    let new_index = queue.current_index.max(0) as usize;

    broadcast_queue_updated(&state, session_id).await;

    Ok(Json(QueueSuccessResponse {
        success: true,
        new_index: Some(new_index),
        total_count: Some(layout.total(source_total)),
        added_count: None,
        up_next_count: Some(0),
    }))
}

// ============================================================================
// Helper Functions
// ============================================================================

/// Get all disabled song IDs for a user
async fn get_disabled_song_ids(
    database: &crate::db::Database,
    user_id: i64,
) -> FerrotuneApiResult<std::collections::HashSet<String>> {
    Ok(queries::get_disabled_song_ids_for_user(database, user_id)
        .await?
        .into_iter()
        .collect())
}

async fn materialize_song_radio_songs(
    database: &crate::db::Database,
    user_id: i64,
    song_id: &str,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    #[cfg(feature = "bliss")]
    {
        let similar =
            crate::bliss::find_similar_songs(database, song_id, user_id, SONG_RADIO_SIZE - 1, None)
                .await?;
        let mut song_ids: Vec<String> = Vec::with_capacity(similar.len() + 1);
        song_ids.push(song_id.to_string());
        song_ids.extend(
            similar
                .into_iter()
                .map(|(id, _)| id)
                .filter(|id| id != song_id),
        );
        Ok(repo::browse::get_songs_by_ids_for_user(database, &song_ids, user_id).await?)
    }
    #[cfg(not(feature = "bliss"))]
    {
        Err(Error::InvalidRequest("Song radio requires the 'bliss' feature".to_string()).into())
    }
}

async fn materialize_favorites_songs(
    database: &crate::db::Database,
    user_id: i64,
    text_filter: Option<&str>,
    sort_field: Option<&str>,
    sort_dir: Option<&str>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    let songs = queries::get_starred_songs(database, user_id).await?;
    Ok(sorting::filter_and_sort_songs_for_user(
        database,
        user_id,
        songs,
        text_filter,
        sort_field,
        sort_dir,
    )
    .await?)
}

async fn materialize_history_songs(
    database: &crate::db::Database,
    user_id: i64,
    text_filter: Option<&str>,
    sort_field: Option<&str>,
    sort_dir: Option<&str>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    // The whole history, like the History view lists it.
    let aggregates = crate::db::repo::history::list_recent_song_aggregates(
        database.conn(),
        user_id,
        MAX_QUEUE_SIZE as i64,
        0,
    )
    .await?;
    let ids: Vec<String> = aggregates.iter().map(|a| a.song_id.clone()).collect();
    let rows = repo::browse::get_songs_by_ids_for_user(database, &ids, user_id).await?;
    let mut by_id: std::collections::HashMap<String, crate::db::models::Song> =
        rows.into_iter().map(|s| (s.id.clone(), s)).collect();
    let songs: Vec<crate::db::models::Song> = aggregates
        .into_iter()
        .filter_map(|agg| {
            let last_played = agg.last_played?;
            by_id.remove(&agg.song_id).map(|mut s| {
                s.play_count = Some(agg.play_count);
                s.last_played = Some(last_played);
                s
            })
        })
        .collect();

    Ok(sorting::filter_and_sort_songs_for_user(
        database,
        user_id,
        songs,
        text_filter,
        sort_field,
        sort_dir,
    )
    .await?)
}

async fn materialize_album_list_queue_songs(
    database: &crate::db::Database,
    user_id: i64,
    source_id: Option<&str>,
    filters: Option<&serde_json::Value>,
    text_filter: Option<&str>,
    sort_field: Option<&str>,
    sort_dir: Option<&str>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    // If albumIds are provided in filters, use those directly (backward compat)
    let album_ids: Option<Vec<String>> = filters
        .and_then(|f| f.get("albumIds"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        });

    let album_ids = if let Some(ids) = album_ids {
        ids
    } else {
        let list_type_str = source_id
            .ok_or_else(|| Error::InvalidRequest("Album list type required".to_string()))?;
        let list_type: crate::api::common::lists::AlbumListType =
            serde_json::from_value(serde_json::Value::String(list_type_str.to_string())).map_err(
                |_| Error::InvalidRequest(format!("Invalid album list type: {}", list_type_str)),
            )?;
        let since = filters
            .and_then(|f| f.get("since"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let mut seed = filters.and_then(|f| f.get("seed")).and_then(|v| v.as_i64());
        // The list endpoint pages 500 albums at a time; read pages until the
        // list ends or its albums fill a queue.
        const ALBUM_PAGE: i64 = 500;
        let mut ids = Vec::new();
        let mut song_total = 0i64;
        loop {
            let page = crate::api::common::lists::get_album_list_logic(
                database,
                user_id,
                list_type.clone(),
                ALBUM_PAGE,
                ids.len() as i64,
                None,
                None,
                None,
                None,
                since.clone(),
                seed,
                text_filter,
                sort_field,
                sort_dir,
            )
            .await?;
            // A random list must keep the seed its first page drew.
            seed = seed.or(page.seed);
            let page_len = page.albums.len() as i64;
            for album in page.albums {
                song_total += album.song_count;
                ids.push(album.id);
            }
            if page_len < ALBUM_PAGE || song_total >= MAX_QUEUE_SIZE as i64 {
                break;
            }
        }
        ids
    };

    let mut songs =
        repo::browse::get_songs_by_albums_for_user(database, &album_ids, user_id).await?;
    songs.truncate(MAX_QUEUE_SIZE);
    Ok(songs)
}

async fn materialize_forgotten_favorites_queue_songs(
    database: &crate::db::Database,
    user_id: i64,
    filters: Option<&serde_json::Value>,
    text_filter: Option<&str>,
    sort_field: Option<&str>,
    sort_dir: Option<&str>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    let seed = filters
        .and_then(|f| f.get("seed"))
        .and_then(|v| v.as_i64())
        .or(Some(0));
    let settings =
        crate::api::common::lists::ForgottenFavoritesSettings::for_user(database, user_id).await?;

    let result = crate::api::common::lists::get_forgotten_favorites_song_models(
        database,
        user_id,
        MAX_QUEUE_SIZE as i64,
        0,
        settings,
        seed,
        crate::api::common::lists::ListViewOptions {
            filter: text_filter,
            sort: sort_field,
            sort_dir,
        },
    )
    .await?;

    if result.1 as usize > MAX_QUEUE_SIZE {
        return Err(FerrotuneApiError(Error::InvalidRequest(format!(
            "Queue size {} exceeds maximum of {}",
            result.1, MAX_QUEUE_SIZE
        ))));
    }

    Ok(result.0)
}

async fn materialize_most_played_recently_queue_songs(
    database: &crate::db::Database,
    user_id: i64,
    filters: Option<&serde_json::Value>,
    text_filter: Option<&str>,
    sort_field: Option<&str>,
    sort_dir: Option<&str>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    let since = filters
        .and_then(|f| f.get("since"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let (songs, _) = crate::api::common::lists::get_most_played_recently_song_models(
        database,
        user_id,
        MAX_QUEUE_SIZE as i64,
        0,
        since,
        crate::api::common::lists::ListViewOptions {
            filter: text_filter,
            sort: sort_field,
            sort_dir,
        },
    )
    .await?;
    Ok(songs)
}

async fn materialize_most_liked_queue_songs(
    database: &crate::db::Database,
    user_id: i64,
    text_filter: Option<&str>,
    sort_field: Option<&str>,
    sort_dir: Option<&str>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    let (songs, _) = crate::api::common::lists::get_most_liked_song_models(
        database,
        user_id,
        MAX_QUEUE_SIZE as i64,
        0,
        crate::api::common::lists::ListViewOptions {
            filter: text_filter,
            sort: sort_field,
            sort_dir,
        },
    )
    .await?;
    Ok(songs)
}

/// Materialize songs for the Similar Tracks (discovery) queue source.
async fn materialize_similar_tracks_queue_songs(
    database: &crate::db::Database,
    user_id: i64,
    filters: Option<&serde_json::Value>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    #[cfg(feature = "bliss")]
    {
        // Use the same discovery logic (and seed) that produced the client view,
        // so the playback queue matches the list the user clicked on.
        let seed = filters.and_then(|f| f.get("seed")).and_then(|v| v.as_i64());
        let count = filters
            .and_then(|f| f.get("count"))
            .and_then(|v| v.as_i64())
            .unwrap_or(50);
        let exclude_recent_days = filters
            .and_then(|f| f.get("excludeRecentDays"))
            .and_then(|v| v.as_i64())
            .unwrap_or(7);
        // Forward the seed song ID resolved when the section's list was built.
        // Without this, a remote-controlling session could have recorded new
        // scrobbles between view and play, so the server would pick a different
        // seed song and materialize a different "similar tracks" list than the
        // one the user clicked — playing the wrong song.
        let seed_song_id = filters
            .and_then(|f| f.get("seedSongId"))
            .and_then(|v| v.as_str())
            .map(str::to_string);

        let discovery = crate::api::discovery::discover_similar_songs(
            database,
            user_id,
            count,
            exclude_recent_days,
            1000,
            0,
            None,
            seed,
            seed_song_id,
        )
        .await?;

        let song_ids: Vec<String> = discovery.song.into_iter().map(|s| s.id).collect();
        return Ok(repo::browse::get_songs_by_ids_for_user(database, &song_ids, user_id).await?);
    }

    #[cfg(not(feature = "bliss"))]
    {
        let _ = (database, user_id, filters);
        Ok(Vec::new())
    }
}

/// Materialize songs from a queue source
pub(crate) async fn materialize_queue_songs(
    database: &crate::db::Database,
    user_id: i64,
    source_type: QueueSourceType,
    source_id: Option<&str>,
    filters: Option<&serde_json::Value>,
    sort: Option<&serde_json::Value>,
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    // Parse sort params from JSON for use with non-search sources
    let (sort_field, sort_dir) = sorting::parse_sort_from_json(sort);

    // Extract text filter from filters JSON (used by artist/album/genre/playlist pages)
    let text_filter = filters
        .and_then(|f| f.get("filter"))
        .and_then(|v| v.as_str());

    match source_type {
        QueueSourceType::Album => {
            let album_id =
                source_id.ok_or_else(|| Error::InvalidRequest("Album ID required".to_string()))?;
            let songs =
                repo::browse::get_songs_by_album_for_user(database, album_id, user_id).await?;
            // Apply text filtering and sorting if provided
            Ok(sorting::filter_and_sort_songs_for_user(
                database,
                user_id,
                songs,
                text_filter,
                sort_field.as_deref(),
                sort_dir.as_deref(),
            )
            .await?)
        }
        QueueSourceType::Artist => {
            let artist_id =
                source_id.ok_or_else(|| Error::InvalidRequest("Artist ID required".to_string()))?;
            // Same query, filter and order as the artist page's song list, so
            // the queue matches what the user saw.
            let sort = crate::api::browse::artist_song_sort(sort_field.as_deref())?;
            let descending = crate::api::browse::collection_song_descending(sort_dir.as_deref())?;
            Ok(repo::browse::get_songs_by_artist_for_user(
                database,
                artist_id,
                user_id,
                text_filter,
                sort,
                descending,
            )
            .await?)
        }
        QueueSourceType::Playlist => {
            let playlist_id = source_id
                .ok_or_else(|| Error::InvalidRequest("Playlist ID required".to_string()))?;
            let songs_with_positions =
                queries::get_playlist_songs_with_positions(database, playlist_id, user_id).await?;
            if sort_field.is_none() && text_filter.is_none() {
                return Ok(songs_with_positions
                    .into_iter()
                    .map(|(_, _, song)| song)
                    .collect());
            }
            Ok(playlist_view_order(
                database,
                playlist_id,
                user_id,
                songs_with_positions,
                sort_field.as_deref(),
                sort_dir.as_deref(),
                text_filter,
            )
            .await?
            .into_iter()
            .map(|(_, song)| song)
            .collect())
        }
        QueueSourceType::SmartPlaylist => {
            let playlist_id = source_id
                .ok_or_else(|| Error::InvalidRequest("Smart playlist ID required".to_string()))?;
            // Smart playlists have their own sorting/filtering built into the rules,
            // but we allow the client to override sort when playing
            get_smart_playlist_songs_by_id(
                database,
                playlist_id,
                user_id,
                sort_field.as_deref(),
                sort_dir.as_deref(),
                text_filter,
            )
            .await
        }
        QueueSourceType::Genre => {
            // Genre uses search_songs_for_queue with genre filter for consistency with search3 API
            let genre =
                source_id.ok_or_else(|| Error::InvalidRequest("Genre required".to_string()))?;

            // Build search params with genre filter
            let mut search_params = build_search_params_from_json(filters, sort);
            search_params.genre = Some(genre.to_string());

            // Use text filter as FTS query, or wildcard for all songs in genre
            let query = text_filter.unwrap_or("*");

            Ok(search_songs_for_queue(database, user_id, query, &search_params).await?)
        }
        QueueSourceType::Favorites => {
            materialize_favorites_songs(
                database,
                user_id,
                text_filter,
                sort_field.as_deref(),
                sort_dir.as_deref(),
            )
            .await
        }
        QueueSourceType::Library | QueueSourceType::Search => {
            // For library/search, use the search function with filters and sort
            // The query can come from either source_id or filters.query
            // (client uses filters.query for search results, source_id for library filtering)
            let query_from_filters = filters
                .and_then(|f| f.get("query"))
                .and_then(|v| v.as_str());
            let query = query_from_filters.or(source_id).unwrap_or("*");

            // Parse filters and sort from JSON into SearchParams
            let search_params = build_search_params_from_json(filters, sort);

            Ok(search_songs_for_queue(database, user_id, query, &search_params).await?)
        }
        QueueSourceType::Directory => {
            let dir_id = source_id
                .ok_or_else(|| Error::InvalidRequest("Directory ID required".to_string()))?;
            let songs = queries::get_songs_by_directory(database, dir_id, user_id).await?;
            // Apply text filtering and sorting if provided
            Ok(sorting::filter_and_sort_songs_for_user(
                database,
                user_id,
                songs,
                text_filter,
                sort_field.as_deref(),
                sort_dir.as_deref(),
            )
            .await?)
        }
        QueueSourceType::DirectoryFlat => {
            // Non-recursive directory - only files in the current folder, not subfolders
            let dir_id = source_id
                .ok_or_else(|| Error::InvalidRequest("Directory ID required".to_string()))?;
            let songs = queries::get_songs_by_directory_flat(database, dir_id, user_id).await?;
            // Apply text filtering and sorting if provided
            Ok(sorting::filter_and_sort_songs_for_user(
                database,
                user_id,
                songs,
                text_filter,
                sort_field.as_deref(),
                sort_dir.as_deref(),
            )
            .await?)
        }
        QueueSourceType::History => {
            materialize_history_songs(
                database,
                user_id,
                text_filter,
                sort_field.as_deref(),
                sort_dir.as_deref(),
            )
            .await
        }
        QueueSourceType::SongRadio => {
            let song_id = source_id
                .ok_or_else(|| Error::InvalidRequest("Song ID required for radio".to_string()))?;
            materialize_song_radio_songs(database, user_id, song_id).await
        }
        QueueSourceType::AlbumList => {
            materialize_album_list_queue_songs(
                database,
                user_id,
                source_id,
                filters,
                text_filter,
                sort_field.as_deref(),
                sort_dir.as_deref(),
            )
            .await
        }
        QueueSourceType::ContinueListening => {
            // Every entry the Continue Listening page can scroll to, in pages.
            const ENTRY_PAGE: i64 = 500;
            let mut entries = Vec::new();
            loop {
                let page = crate::api::common::lists::get_continue_listening_logic(
                    database,
                    user_id,
                    ENTRY_PAGE,
                    entries.len() as i64,
                    None,
                    crate::api::common::lists::ListViewOptions {
                        filter: text_filter,
                        sort: sort_field.as_deref(),
                        sort_dir: sort_dir.as_deref(),
                    },
                )
                .await?;
                let fetched = page.entries.len() as i64;
                entries.extend(page.entries);
                if fetched < ENTRY_PAGE || entries.len() as i64 >= page.total {
                    break;
                }
            }

            let mut songs = Vec::new();
            for item in entries {
                if songs.len() >= MAX_QUEUE_SIZE {
                    break;
                }

                match item.entry_type.as_str() {
                    "album" => {
                        let Some(album) = item.album else {
                            continue;
                        };
                        let album_songs =
                            repo::browse::get_songs_by_album_for_user(database, &album.id, user_id)
                                .await?;
                        songs.extend(album_songs);
                    }
                    "playlist" => {
                        let Some(playlist) = item.playlist else {
                            continue;
                        };
                        let playlist_songs =
                            queries::get_playlist_songs(database, &playlist.id, user_id).await?;
                        songs.extend(playlist_songs);
                    }
                    "smartPlaylist" => {
                        let Some(playlist) = item.playlist else {
                            continue;
                        };
                        let smart_playlist_songs = get_smart_playlist_songs_by_id(
                            database,
                            &playlist.id,
                            user_id,
                            None,
                            None,
                            None,
                        )
                        .await?;
                        songs.extend(smart_playlist_songs);
                    }
                    "songRadio" => {
                        let Some(source) = item.source else {
                            continue;
                        };
                        let radio_songs =
                            materialize_song_radio_songs(database, user_id, &source.id).await?;
                        songs.extend(radio_songs);
                    }
                    "albumList" => {
                        let Some(source) = item.source else {
                            continue;
                        };
                        let album_list_songs = materialize_album_list_queue_songs(
                            database,
                            user_id,
                            Some(&source.id),
                            None,
                            None,
                            None,
                            None,
                        )
                        .await?;
                        songs.extend(album_list_songs);
                    }
                    "favorites" => {
                        let favorite_songs =
                            materialize_favorites_songs(database, user_id, None, None, None)
                                .await?;
                        songs.extend(favorite_songs);
                    }
                    "history" => {
                        let history_songs =
                            materialize_history_songs(database, user_id, None, None, None).await?;
                        songs.extend(history_songs);
                    }
                    "forgottenFavorites" => {
                        let forgotten_favorite_songs = materialize_forgotten_favorites_queue_songs(
                            database, user_id, None, None, None, None,
                        )
                        .await?;
                        songs.extend(forgotten_favorite_songs);
                    }
                    "mostPlayedRecently" => {
                        let most_played_recently_songs =
                            materialize_most_played_recently_queue_songs(
                                database, user_id, None, None, None, None,
                            )
                            .await?;
                        songs.extend(most_played_recently_songs);
                    }
                    "mostLiked" => {
                        songs.extend(
                            materialize_most_liked_queue_songs(database, user_id, None, None, None)
                                .await?,
                        );
                    }
                    "similarTracks" => {
                        let similar_songs =
                            materialize_similar_tracks_queue_songs(database, user_id, filters)
                                .await?;
                        songs.extend(similar_songs);
                    }
                    _ => {}
                }
            }
            songs.truncate(MAX_QUEUE_SIZE);
            Ok(songs)
        }
        QueueSourceType::ForgottenFavorites => {
            materialize_forgotten_favorites_queue_songs(
                database,
                user_id,
                filters,
                text_filter,
                sort_field.as_deref(),
                sort_dir.as_deref(),
            )
            .await
        }
        QueueSourceType::MostPlayedRecently => {
            materialize_most_played_recently_queue_songs(
                database,
                user_id,
                filters,
                text_filter,
                sort_field.as_deref(),
                sort_dir.as_deref(),
            )
            .await
        }
        QueueSourceType::MostLiked => {
            materialize_most_liked_queue_songs(
                database,
                user_id,
                text_filter,
                sort_field.as_deref(),
                sort_dir.as_deref(),
            )
            .await
        }
        QueueSourceType::SimilarTracks => {
            materialize_similar_tracks_queue_songs(database, user_id, filters).await
        }
        QueueSourceType::Other => {
            // For "other" source with no song IDs, treat as library
            let search_params = build_search_params_from_json(filters, sort);
            Ok(search_songs_for_queue(database, user_id, "*", &search_params).await?)
        }
    }
}

/// Materialize several collection sources in request order, keeping the first
/// occurrence of each song ID. This gives bulk actions deterministic ordering
/// without sending complete collection DTOs through the browser.
/// Song ids a queue source plays, in order, and their count when the
/// source is read live (`None` for stored sources). Public for the database
/// integration tests of the source queries.
pub async fn queue_source_song_ids(
    database: &crate::db::Database,
    user_id: i64,
    source: &QueueSourceRequest,
) -> FerrotuneApiResult<(Vec<String>, Option<usize>)> {
    let source_type: QueueSourceType = source.source_type.parse().map_err(|_| {
        Error::InvalidRequest(format!("Invalid source type: {}", source.source_type))
    })?;
    let live_count = match LiveSource::for_source(
        user_id,
        source_type,
        source.source_id.as_deref(),
        source.filters.as_ref(),
        source.sort.as_ref(),
    )? {
        Some(live) => Some(live.count(database, user_id).await?),
        None => None,
    };
    let ids = materialize_queue_source_ids(database, user_id, std::slice::from_ref(source)).await?;
    Ok((ids, live_count))
}

/// Song ids of one or more sources in order, each song once. Sources a
/// live queue can read come from an id-only query; the rest are
/// materialized.
pub(crate) async fn materialize_queue_source_ids(
    database: &crate::db::Database,
    user_id: i64,
    sources: &[QueueSourceRequest],
) -> FerrotuneApiResult<Vec<String>> {
    let mut seen = std::collections::HashSet::new();
    let mut song_ids = Vec::new();
    for source in sources {
        let source_type: QueueSourceType = source.source_type.parse().map_err(|_| {
            Error::InvalidRequest(format!("Invalid source type: {}", source.source_type))
        })?;
        let ids: Vec<String> = match LiveSource::for_source(
            user_id,
            source_type,
            source.source_id.as_deref(),
            source.filters.as_ref(),
            source.sort.as_ref(),
        )? {
            Some(live) if !live.is_text_search() => live
                .entries(database, user_id, 0, None)
                .await?
                .into_iter()
                .map(|entry| entry.song_id)
                .collect(),
            _ => materialize_queue_songs(
                database,
                user_id,
                source_type,
                source.source_id.as_deref(),
                source.filters.as_ref(),
                source.sort.as_ref(),
            )
            .await?
            .into_iter()
            .map(|song| song.id)
            .collect(),
        };
        for id in ids {
            if seen.insert(id.clone()) {
                song_ids.push(id);
            }
        }
    }
    Ok(song_ids)
}

pub(crate) async fn materialize_queue_sources(
    database: &crate::db::Database,
    user_id: i64,
    sources: &[QueueSourceRequest],
) -> FerrotuneApiResult<Vec<crate::db::models::Song>> {
    let mut seen = std::collections::HashSet::new();
    let mut songs = Vec::new();

    for source in sources {
        let source_type: QueueSourceType = source.source_type.parse().map_err(|_| {
            Error::InvalidRequest(format!("Invalid source type: {}", source.source_type))
        })?;
        let source_songs = materialize_queue_songs(
            database,
            user_id,
            source_type,
            source.source_id.as_deref(),
            source.filters.as_ref(),
            source.sort.as_ref(),
        )
        .await?;

        for song in source_songs {
            if seen.insert(song.id.clone()) {
                songs.push(song);
            }
        }
    }

    Ok(songs)
}

/// Build SearchParams from JSON filter and sort objects
pub(crate) fn build_search_params_from_json(
    filters: Option<&serde_json::Value>,
    sort: Option<&serde_json::Value>,
) -> SearchParams {
    let mut params = SearchParams {
        query: "*".to_string(),
        artist_count: None,
        artist_offset: None,
        album_count: None,
        album_offset: None,
        song_count: None,
        song_offset: None,
        song_sort: None,
        song_sort_dir: None,
        album_sort: None,
        album_sort_dir: None,
        artist_sort: None,
        artist_sort_dir: None,
        min_year: None,
        max_year: None,
        genre: None,
        min_duration: None,
        max_duration: None,
        min_rating: None,
        max_rating: None,
        starred_only: None,
        min_play_count: None,
        max_play_count: None,
        min_likes: None,
        max_likes: None,
        shuffle_excluded_only: None,
        disabled_only: None,
        min_bitrate: None,
        max_bitrate: None,
        added_after: None,
        added_before: None,
        inline_images: None, // Not used for queue materialization
        missing_cover_art: None,
        file_format: None,
        artist_filter: None,
        album_filter: None,
        title_filter: None,
        last_played_after: None,
        last_played_before: None,
        music_folder_id: None,
    };

    // Parse filters
    if let Some(f) = filters {
        if let Some(obj) = f.as_object() {
            if let Some(v) = obj.get("minYear").and_then(|v| v.as_i64()) {
                params.min_year = Some(v as i32);
            }
            if let Some(v) = obj.get("maxYear").and_then(|v| v.as_i64()) {
                params.max_year = Some(v as i32);
            }
            if let Some(v) = obj.get("genre").and_then(|v| v.as_str()) {
                params.genre = Some(v.to_string());
            }
            if let Some(v) = obj.get("minDuration").and_then(|v| v.as_i64()) {
                params.min_duration = Some(v as i32);
            }
            if let Some(v) = obj.get("maxDuration").and_then(|v| v.as_i64()) {
                params.max_duration = Some(v as i32);
            }
            if let Some(v) = obj.get("minRating").and_then(|v| v.as_i64()) {
                params.min_rating = Some(v as i32);
            }
            if let Some(v) = obj.get("maxRating").and_then(|v| v.as_i64()) {
                params.max_rating = Some(v as i32);
            }
            if let Some(v) = obj.get("starredOnly").and_then(|v| v.as_bool()) {
                params.starred_only = Some(v);
            }
            if let Some(v) = obj.get("minPlayCount").and_then(|v| v.as_i64()) {
                params.min_play_count = Some(v as i32);
            }
            if let Some(v) = obj.get("maxPlayCount").and_then(|v| v.as_i64()) {
                params.max_play_count = Some(v as i32);
            }
            if let Some(v) = obj.get("minLikes").and_then(|v| v.as_i64()) {
                params.min_likes = Some(v as i32);
            }
            if let Some(v) = obj.get("maxLikes").and_then(|v| v.as_i64()) {
                params.max_likes = Some(v as i32);
            }
            if let Some(v) = obj.get("shuffleExcludedOnly").and_then(|v| v.as_bool()) {
                params.shuffle_excluded_only = Some(v);
            }
            if let Some(v) = obj.get("disabledOnly").and_then(|v| v.as_bool()) {
                params.disabled_only = Some(v);
            }
            if let Some(v) = obj.get("minBitrate").and_then(|v| v.as_i64()) {
                params.min_bitrate = Some(v as i32);
            }
            if let Some(v) = obj.get("maxBitrate").and_then(|v| v.as_i64()) {
                params.max_bitrate = Some(v as i32);
            }
            if let Some(v) = obj.get("addedAfter").and_then(|v| v.as_str()) {
                params.added_after = Some(v.to_string());
            }
            if let Some(v) = obj.get("addedBefore").and_then(|v| v.as_str()) {
                params.added_before = Some(v.to_string());
            }
            if let Some(v) = obj.get("missingCoverArt").and_then(|v| v.as_bool()) {
                params.missing_cover_art = Some(v);
            }
            if let Some(v) = obj.get("fileFormat").and_then(|v| v.as_str()) {
                params.file_format = Some(v.to_string());
            }
            if let Some(v) = obj.get("artistFilter").and_then(|v| v.as_str()) {
                params.artist_filter = Some(v.to_string());
            }
            if let Some(v) = obj.get("albumFilter").and_then(|v| v.as_str()) {
                params.album_filter = Some(v.to_string());
            }
            if let Some(v) = obj.get("titleFilter").and_then(|v| v.as_str()) {
                params.title_filter = Some(v.to_string());
            }
            if let Some(v) = obj.get("lastPlayedAfter").and_then(|v| v.as_str()) {
                params.last_played_after = Some(v.to_string());
            }
            if let Some(v) = obj.get("lastPlayedBefore").and_then(|v| v.as_str()) {
                params.last_played_before = Some(v.to_string());
            }
            if let Some(v) = obj.get("musicFolderId").and_then(|v| v.as_i64()) {
                params.music_folder_id = Some(v);
            }
        }
    }

    // Parse sort
    if let Some(s) = sort {
        if let Some(obj) = s.as_object() {
            if let Some(v) = obj.get("field").and_then(|v| v.as_str()) {
                params.song_sort = Some(v.to_string());
            }
            if let Some(v) = obj.get("direction").and_then(|v| v.as_str()) {
                params.song_sort_dir = Some(v.to_string());
            }
        }
    }

    params
}

/// Generate shuffle indices that keep played tracks in order and only shuffle upcoming tracks.
///
/// When shuffling:
/// - Tracks from 0 to current_index (inclusive) remain in their original positions (already played)
/// - Tracks after current_index are shuffled
/// - The current track stays at current_index
fn generate_shuffle_indices(total: usize, current_index: usize, seed: u64) -> Vec<usize> {
    if total == 0 {
        return vec![];
    }

    if total == 1 {
        return vec![0];
    }

    // Place current song at position 0, shuffle ALL other songs after it.
    // This ensures every track in the source is reachable regardless of
    // where playback started.
    let mut others: Vec<usize> = (0..total).filter(|&i| i != current_index).collect();
    let mut rng = StdRng::seed_from_u64(seed);
    others.shuffle(&mut rng);

    let mut indices = Vec::with_capacity(total);
    indices.push(current_index);
    indices.extend(others);
    indices
}

/// Get shuffle indices from the in-memory cache, or parse from JSON and cache.
async fn get_shuffle_indices(
    state: &AppState,
    user_id: i64,
    shuffle_seed: Option<i64>,
    shuffle_indices_json: Option<&str>,
    total: usize,
) -> Vec<usize> {
    let seed = match shuffle_seed {
        Some(s) => s,
        None => {
            // No seed → can't cache, parse directly
            return shuffle_indices_json
                .and_then(|json| serde_json::from_str(json).ok())
                .unwrap_or_else(|| (0..total).collect());
        }
    };

    // Try read cache first
    {
        let cache = state.shuffle_cache.read().await;
        if let Some(indices) = cache.get(&(user_id, seed)) {
            return (**indices).clone();
        }
    }

    // Parse and fill cache
    let indices: Vec<usize> = shuffle_indices_json
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_else(|| (0..total).collect());

    let indices_arc = Arc::new(indices.clone());
    {
        let mut cache = state.shuffle_cache.write().await;
        cache.insert((user_id, seed), indices_arc);
    }

    indices
}

/// Invalidate the shuffle indices cache for a user.
async fn invalidate_shuffle_cache(state: &AppState, user_id: i64) {
    let mut cache = state.shuffle_cache.write().await;
    cache.retain(|&(uid, _), _| uid != user_id);
}

#[cfg(test)]
mod tests {
    use super::{
        drop_target, shifted_current_index_after_remove, shuffle_insert, shuffle_remove,
        QueueDisplayItem, UpNextLayout,
    };
    use crate::db::models::PlayQueueUpNext;

    fn up_next(entry_id: &str) -> PlayQueueUpNext {
        PlayQueueUpNext {
            entry_id: entry_id.to_string(),
            song_id: format!("song-{entry_id}"),
            sequence: 0,
        }
    }

    #[test]
    fn empty_up_next_keeps_source_positions() {
        let layout = UpNextLayout::default();
        assert_eq!(layout.total(5), 5);
        for index in 0..5 {
            assert_eq!(
                layout.display_item_at(index, 5, 2),
                Some(QueueDisplayItem::Source(index))
            );
        }
        assert_eq!(layout.display_item_at(5, 5, 2), None);
    }

    #[test]
    fn up_next_sits_between_current_and_next_source_row() {
        let layout = UpNextLayout::new(vec![up_next("a"), up_next("b")]);
        assert_eq!(layout.total(4), 6);
        let items: Vec<_> = (0..6)
            .map(|index| layout.display_item_at(index, 4, 1).unwrap())
            .collect();
        assert_eq!(
            items,
            vec![
                QueueDisplayItem::Source(0),
                QueueDisplayItem::Source(1),
                QueueDisplayItem::UpNext(0),
                QueueDisplayItem::UpNext(1),
                QueueDisplayItem::Source(2),
                QueueDisplayItem::Source(3),
            ]
        );
    }

    // Queue without the moved row: S0 S1(current) U0 U1 S2 S3.
    #[test]
    fn drop_right_after_current_or_up_next_joins_up_next() {
        assert_eq!(drop_target(2, 1, 2), QueueDisplayItem::UpNext(0));
        assert_eq!(drop_target(3, 1, 2), QueueDisplayItem::UpNext(1));
        // Just after the last up-next song.
        assert_eq!(drop_target(4, 1, 2), QueueDisplayItem::UpNext(2));
        // Empty up next: right below the current track starts it.
        assert_eq!(drop_target(2, 1, 0), QueueDisplayItem::UpNext(0));
    }

    #[test]
    fn drop_elsewhere_becomes_a_source_row() {
        assert_eq!(drop_target(0, 1, 2), QueueDisplayItem::Source(0));
        assert_eq!(drop_target(1, 1, 2), QueueDisplayItem::Source(1));
        assert_eq!(drop_target(5, 1, 2), QueueDisplayItem::Source(3));
        assert_eq!(drop_target(6, 1, 2), QueueDisplayItem::Source(4));
        assert_eq!(drop_target(3, 1, 0), QueueDisplayItem::Source(3));
    }

    #[test]
    fn shuffle_insert_stores_rows_after_the_row_they_follow() {
        // Shuffled order of stored rows 0..4.
        let mut indices = vec![2, 0, 3, 1];
        let stored = shuffle_insert(&mut indices, 2, 2);
        // Inserted after stored row 0, so they get stored positions 1 and 2.
        assert_eq!(stored, 1);
        assert_eq!(indices, vec![4, 0, 1, 2, 5, 3]);

        let mut indices = vec![1, 0];
        assert_eq!(shuffle_insert(&mut indices, 0, 1), 0);
        assert_eq!(indices, vec![0, 2, 1]);
    }

    #[test]
    fn shuffle_remove_returns_stored_position_and_compacts() {
        let mut indices = vec![4, 0, 1, 2, 5, 3];
        assert_eq!(shuffle_remove(&mut indices, 2), Some(1));
        assert_eq!(indices, vec![3, 0, 1, 4, 2]);
        assert_eq!(shuffle_remove(&mut indices, 9), None);
    }

    #[test]
    fn remove_after_current_keeps_current_index() {
        assert_eq!(shifted_current_index_after_remove(3, 5, 7), 3);
    }

    #[test]
    fn remove_before_current_shifts_current_index_back() {
        assert_eq!(shifted_current_index_after_remove(3, 1, 7), 2);
    }

    #[test]
    fn remove_current_keeps_position_when_next_song_exists() {
        assert_eq!(shifted_current_index_after_remove(3, 3, 7), 3);
    }

    #[test]
    fn remove_current_last_song_clamps_to_new_end() {
        assert_eq!(shifted_current_index_after_remove(7, 7, 7), 6);
    }

    #[test]
    fn remove_only_song_resets_current_index() {
        assert_eq!(shifted_current_index_after_remove(0, 0, 0), 0);
    }
}
