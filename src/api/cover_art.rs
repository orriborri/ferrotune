//! Cover art endpoint with thumbnail support
//!
//! This endpoint serves album cover art at three size tiers:
//! - Small: Pre-generated thumbnails from database (for list items, rows)
//! - Medium: Pre-generated thumbnails from database (for cards, dialogs)
//! - Large/Original: Fetched from media files on demand
//!
//! The client can request a specific size using:
//! - `size=small` / `size=s` - Small thumbnail
//! - `size=medium` / `size=m` - Medium thumbnail
//! - `size=large` / `size=l` / `size=original` - Original size
//! - Numeric size (backwards compatible): mapped to nearest tier

use crate::api::auth::FerrotuneAuthenticatedUser;
use crate::api::AppState;
use crate::error::{Error, Result};
use crate::thumbnails::ThumbnailSize;
use axum::{
    body::Body,
    extract::{Query, State},
    http::{header, StatusCode},
    response::Response,
};
use image::{imageops::FilterType, ImageFormat};
use serde::Deserialize;
use std::io::Cursor;
use std::sync::Arc;

/// Cache-Control header for cover art responses (30 days)
/// Cover art is content-addressable (hash-based), so aggressive caching is safe.
const COVER_ART_CACHE_HEADER: &str = "public, max-age=2592000";

/// Numeric sizes up to this are served at the display tier; larger ones
/// (and `size=large`) get the original.
const MAX_DISPLAY_REQUEST: u32 = 1024;

#[derive(Deserialize)]
pub struct CoverArtParams {
    id: String,
    /// Size can be either numeric (for backwards compatibility) or
    /// a string like "small", "medium", "large"
    size: Option<String>,
}

impl CoverArtParams {
    /// `size=display` (or `d`), or a numeric size between the medium tier
    /// and 1024: the original scaled to `COVER_DISPLAY` (720 px).
    fn wants_display(&self) -> bool {
        match self.size.as_deref() {
            Some("display" | "d") => true,
            Some(value) => value.parse::<u32>().is_ok_and(|size| {
                size > crate::thumbnails::THUMBNAIL_MEDIUM && size <= MAX_DISPLAY_REQUEST
            }),
            None => false,
        }
    }

    /// Parse the size parameter into a ThumbnailSize enum
    fn get_thumbnail_size(&self) -> ThumbnailSize {
        match &self.size {
            None => ThumbnailSize::Large, // Default to original
            Some(s) => {
                // Try parsing as string first
                if let Ok(size) = s.parse::<ThumbnailSize>() {
                    return size;
                }
                // Try parsing as number for backwards compatibility
                if let Ok(num) = s.parse::<u32>() {
                    return ThumbnailSize::from_size(num);
                }
                ThumbnailSize::Large // Default fallback
            }
        }
    }
}

pub async fn get_cover_art(
    user: FerrotuneAuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Query(params): Query<CoverArtParams>,
) -> Result<Response> {
    // Handle empty or missing ID
    if params.id.is_empty() {
        return Err(Error::NotFound("No cover art ID provided".to_string()));
    }

    let display = params.wants_display();
    let requested_size = if display {
        ThumbnailSize::Large
    } else {
        params.get_thumbnail_size()
    };

    // For albums, try to use pre-generated thumbnails
    // IDs can have prefixes (al-, so-, ar-, pl-, sp-, pf-) or be plain UUIDs
    let image_data = if params.id.starts_with("al-") {
        get_album_cover_with_thumbnails(&state, &params.id, requested_size).await?
    } else if params.id.starts_with("so-") {
        // Song - get album ID and use its thumbnail if available
        get_song_cover_with_thumbnails(&state, user.user_id, &params.id, requested_size).await?
    } else if params.id.starts_with("ar-") {
        // Artist - use first album's thumbnail
        get_artist_cover_with_thumbnails(&state, &params.id, requested_size).await?
    } else if params.id.starts_with("pl-") {
        // Playlist - generate tiled cover art
        get_playlist_cover_art(&state, &params.id, requested_size).await?
    } else if params.id.starts_with("sp-") {
        // Smart playlist - generate tiled cover art from matching songs
        get_smart_playlist_cover_art(&state, &params.id, requested_size).await?
    } else if params.id.starts_with("pf-") {
        // Playlist folder - use custom uploaded cover art
        get_playlist_folder_cover_art(&state, &params.id, requested_size).await?
    } else {
        // No prefix - try to infer entity type by checking if ID exists
        // Try album first (most common for cover art), then song
        if let Ok(data) = get_album_cover_with_thumbnails(&state, &params.id, requested_size).await
        {
            data
        } else if let Ok(data) =
            get_song_cover_with_thumbnails(&state, user.user_id, &params.id, requested_size).await
        {
            data
        } else {
            return Err(Error::NotFound(format!(
                "Cover art not found for ID: {}",
                params.id
            )));
        }
    };

    let display_data = if display {
        crate::thumbnails::display_cover(&state.config.cache.path, &image_data).await?
    } else {
        None
    };
    let resized_to_display = display_data.is_some();
    let image_data = display_data.unwrap_or(image_data);

    // Determine content type
    let content_type = if resized_to_display
        || matches!(requested_size, ThumbnailSize::Small | ThumbnailSize::Medium)
    {
        // Thumbnails are always JPEG
        "image/jpeg"
    } else {
        // Detect original image type from magic bytes
        detect_image_content_type(&image_data)
    };

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, image_data.len())
        .header(header::CACHE_CONTROL, COVER_ART_CACHE_HEADER)
        .body(Body::from(image_data))
        .unwrap())
}

/// Get album cover art, using pre-generated thumbnails for small/medium sizes
async fn get_album_cover_with_thumbnails(
    state: &AppState,
    album_id: &str,
    size: ThumbnailSize,
) -> Result<Vec<u8>> {
    // For small/medium, try thumbnail first
    if size != ThumbnailSize::Large {
        let hash =
            crate::db::repo::coverart::get_album_cover_art_hash(&state.database, album_id).await?;

        if let Some(cover_art_hash) = hash {
            if let Ok(Some(thumbnail)) =
                crate::thumbnails::get_thumbnail(&state.database, &cover_art_hash, size).await
            {
                return Ok(thumbnail);
            }
        }
    }

    // Get original cover art
    get_album_cover_art_original(state, album_id).await
}

/// Get song cover art, prioritizing song's own cover art when available
async fn get_song_cover_with_thumbnails(
    state: &AppState,
    user_id: i64,
    song_id: &str,
    size: ThumbnailSize,
) -> Result<Vec<u8>> {
    if !crate::db::repo::podcasts::podcast_song_visible_to(&state.database, user_id, song_id)
        .await?
    {
        return Err(Error::NotFound(format!("Song {} not found", song_id)));
    }
    let song = crate::db::repo::browse::get_song_by_id(&state.database, song_id)
        .await?
        .ok_or_else(|| Error::NotFound(format!("Song {} not found", song_id)))?;

    // If song has its own cover art hash, use it (don't fall back to album)
    if let Some(hash) = &song.cover_art_hash {
        // For small/medium sizes, try pre-generated thumbnails
        if size != ThumbnailSize::Large {
            if let Ok(Some(thumbnail)) =
                crate::thumbnails::get_thumbnail(&state.database, hash, size).await
            {
                return Ok(thumbnail);
            }
        }
        // For large size OR if thumbnail not found, get original from file
        return get_song_cover_art_original(state, &song.id).await;
    }

    // Only fall back to album cover if song has NO cover_art_hash
    if let Some(album_id) = &song.album_id {
        if let Ok(data) = get_album_cover_with_thumbnails(state, album_id, size).await {
            return Ok(data);
        }
    }

    // Last resort: try to get from file anyway
    get_song_cover_art_original(state, &song.id).await
}

/// Get artist cover art (from first album)
async fn get_artist_cover_with_thumbnails(
    state: &AppState,
    artist_id: &str,
    size: ThumbnailSize,
) -> Result<Vec<u8>> {
    let artist = crate::db::repo::browse::get_artist_by_id(&state.database, artist_id)
        .await?
        .ok_or_else(|| Error::NotFound(format!("Artist {} not found", artist_id)))?;

    // Check artist's cover_art_hash
    if let Some(hash) = &artist.cover_art_hash {
        if size != ThumbnailSize::Large {
            if let Ok(Some(thumbnail)) =
                crate::thumbnails::get_thumbnail(&state.database, hash, size).await
            {
                return Ok(thumbnail);
            }
        }
    }

    // Get first album by this artist
    let albums = crate::db::repo::browse::get_albums_by_artist(&state.database, artist_id).await?;

    if let Some(album) = albums.first() {
        return get_album_cover_with_thumbnails(state, &album.id, size).await;
    }

    // No albums - try to find a track by this artist
    let songs = crate::db::repo::browse::get_songs_by_artist(&state.database, artist_id).await?;

    if let Some(song) = songs.first() {
        if let Some(album_id) = &song.album_id {
            if let Ok(data) = get_album_cover_with_thumbnails(state, album_id, size).await {
                return Ok(data);
            }
        }
        // Fall back to song's own cover
        return get_song_cover_art_original(state, &song.id).await;
    }

    Err(Error::NotFound("No cover art found for artist".to_string()))
}

/// Get original album cover art from files (for large size or thumbnail fallback)
async fn get_album_cover_art_original(state: &AppState, album_id: &str) -> Result<Vec<u8>> {
    let _album = crate::db::repo::browse::get_album_by_id(&state.database, album_id)
        .await?
        .ok_or_else(|| Error::NotFound(format!("Album {} not found", album_id)))?;

    let song_with_folder =
        crate::db::repo::coverart::get_album_first_track_folder_path(&state.database, album_id)
            .await?;

    if let Some(crate::db::repo::coverart::SongFolderPath {
        file_path,
        folder_path,
    }) = song_with_folder
    {
        let full_path = std::path::PathBuf::from(&folder_path).join(&file_path);

        // Try external cover art files first
        if let Ok(cover_data) = crate::thumbnails::find_external_cover_art(&full_path).await {
            return Ok(cover_data);
        }

        // Fall back to embedded cover art
        if let Ok(cover_data) = crate::thumbnails::extract_embedded_cover_art(&full_path).await {
            return Ok(cover_data);
        }
    }

    Err(Error::NotFound("No cover art found for album".to_string()))
}

/// Get song's own cover art from file
async fn get_song_cover_art_original(state: &AppState, song_id: &str) -> Result<Vec<u8>> {
    let song_with_folder =
        crate::db::repo::coverart::get_song_folder_path(&state.database, song_id).await?;

    let crate::db::repo::coverart::SongFolderPath {
        file_path,
        folder_path,
    } = song_with_folder.ok_or_else(|| Error::NotFound(format!("Song {} not found", song_id)))?;

    let full_path = std::path::PathBuf::from(&folder_path).join(&file_path);

    // Try external cover art first
    if let Ok(cover_data) = crate::thumbnails::find_external_cover_art(&full_path).await {
        return Ok(cover_data);
    }

    // Fall back to embedded cover art
    crate::thumbnails::extract_embedded_cover_art(&full_path).await
}

/// Generate playlist cover art (2x2 tiled from album covers)
async fn get_playlist_cover_art(
    state: &AppState,
    playlist_id: &str,
    size: ThumbnailSize,
) -> Result<Vec<u8>> {
    // Get up to 4 hashes from playlist songs
    let hashes =
        crate::db::repo::coverart::get_playlist_cover_art_hashes(&state.database, playlist_id)
            .await?;

    if hashes.is_empty() {
        return Err(Error::NotFound(
            "No cover art found for playlist".to_string(),
        ));
    }

    // For small/medium playlist covers, use small/medium album thumbnails
    let album_size = match size {
        ThumbnailSize::Small => ThumbnailSize::Small,
        ThumbnailSize::Medium => ThumbnailSize::Medium,
        ThumbnailSize::Large => ThumbnailSize::Medium, // Use medium for tiling efficiency
    };

    let mut covers: Vec<Vec<u8>> = Vec::new();
    for cover_art_hash in hashes {
        if let Ok(Some(cover_data)) =
            crate::thumbnails::get_thumbnail(&state.database, &cover_art_hash, album_size).await
        {
            covers.push(cover_data);
        }
    }

    if covers.is_empty() {
        return Err(Error::NotFound(
            "No cover art found for playlist".to_string(),
        ));
    }

    // If only one cover, return it directly (already at correct size)
    if covers.len() == 1 {
        return Ok(covers.remove(0));
    }

    // Target size based on requested size
    let target_size = match size {
        ThumbnailSize::Small => crate::thumbnails::THUMBNAIL_SMALL * 2, // 128px total
        ThumbnailSize::Medium => crate::thumbnails::THUMBNAIL_MEDIUM * 2, // 512px total
        ThumbnailSize::Large => crate::api::server_config::get_max_cover_size(state)
            .await
            .min(600),
    };

    // Generate tiled image
    let tiled_image =
        tokio::task::spawn_blocking(move || generate_tiled_cover(covers, target_size))
            .await
            .map_err(|e| Error::Internal(e.to_string()))??;

    Ok(tiled_image)
}

/// Generate a 2x2 tiled image from cover art images
fn generate_tiled_cover(covers: Vec<Vec<u8>>, target_size: u32) -> Result<Vec<u8>> {
    use image::{DynamicImage, GenericImage, RgbImage};

    let tile_size = target_size / 2;

    let mut tiles: Vec<RgbImage> = Vec::new();
    for cover_data in &covers {
        if let Ok(img) = image::load_from_memory(cover_data) {
            let resized = img.resize_to_fill(tile_size, tile_size, FilterType::Triangle);
            tiles.push(resized.to_rgb8());
        }
    }

    if tiles.is_empty() {
        return Err(Error::NotFound(
            "Failed to process cover images".to_string(),
        ));
    }

    let mut output = RgbImage::new(target_size, target_size);

    for pixel in output.pixels_mut() {
        *pixel = image::Rgb([0, 0, 0]);
    }

    let positions: [(u32, u32); 4] = [
        (0, 0),
        (tile_size, 0),
        (0, tile_size),
        (tile_size, tile_size),
    ];

    let tile_count = tiles.len();
    for (i, &(x, y)) in positions.iter().enumerate() {
        let tile_idx = match tile_count {
            1 => 0,
            2 => i % 2,
            3 => {
                if i == 3 {
                    0
                } else {
                    i
                }
            }
            _ => i,
        };

        if tile_idx < tiles.len() {
            let _ = output.copy_from(&tiles[tile_idx], x, y);
        }
    }

    let mut buffer = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(output)
        .write_to(&mut buffer, ImageFormat::Jpeg)
        .map_err(Error::Image)?;

    Ok(buffer.into_inner())
}

/// Detect image content type from magic bytes
fn detect_image_content_type(data: &[u8]) -> &'static str {
    if data.len() < 4 {
        return "application/octet-stream";
    }

    // Check magic bytes
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if data.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        "image/png"
    } else if data.starts_with(b"GIF8") {
        "image/gif"
    } else if data.starts_with(b"RIFF") && data.len() > 11 && &data[8..12] == b"WEBP" {
        "image/webp"
    } else if data.len() > 11
        && (&data[4..8] == b"ftyp" || &data[4..12] == b"ftypavif" || &data[4..12] == b"ftypavis")
    {
        "image/avif"
    } else {
        // Default to JPEG as it's most common for cover art
        "image/jpeg"
    }
}

/// Generate smart playlist cover art (2x2 tiled from album covers of matching songs)
async fn get_smart_playlist_cover_art(
    state: &AppState,
    smart_playlist_id: &str,
    size: ThumbnailSize,
) -> Result<Vec<u8>> {
    use crate::api::smart_playlists::{materialize_smart_playlist_songs, SmartPlaylistRulesApi};

    // Strip the sp- prefix if present (smart playlist IDs are stored without prefix)
    let id = smart_playlist_id
        .strip_prefix("sp-")
        .unwrap_or(smart_playlist_id);

    // Fetch the smart playlist with its sort settings (no user filter - cover art is public)
    let playlist =
        crate::db::repo::coverart::get_smart_playlist_for_cover_art(&state.database, id).await?;

    let crate::db::repo::coverart::SmartPlaylistCoverArtRow {
        rules_json,
        owner_id,
        max_songs,
        sort_field,
        sort_direction,
    } = playlist.ok_or_else(|| Error::NotFound("Smart playlist not found".to_string()))?;

    // Parse rules
    let rules: SmartPlaylistRulesApi = serde_json::from_str(&rules_json)
        .map_err(|e| Error::Internal(format!("Failed to parse rules: {}", e)))?;

    // Materialize songs to get cover art hashes (limit to get enough for 4 unique covers)
    // Use the smart playlist's custom sort settings for consistency
    let songs = materialize_smart_playlist_songs(
        &state.database,
        &rules,
        owner_id,
        sort_field.as_deref(),     // Use playlist's sort field
        sort_direction.as_deref(), // Use playlist's sort direction
        max_songs.or(Some(100)),   // Limit to 100 songs max for efficiency
        None,                      // No offset
        None,                      // No limit
    )
    .await
    .map_err(|_| Error::NotFound("Smart playlist not found".to_string()))?;

    if songs.is_empty() {
        return Err(Error::NotFound(
            "No songs in smart playlist for cover art".to_string(),
        ));
    }

    // Collect up to 4 unique cover art hashes from songs
    let mut hashes: Vec<String> = Vec::new();
    let mut seen_hashes = std::collections::HashSet::new();
    for song in songs {
        if let Some(hash) = song.cover_art_hash {
            if !seen_hashes.contains(&hash) {
                seen_hashes.insert(hash.clone());
                hashes.push(hash);
                if hashes.len() >= 4 {
                    break;
                }
            }
        }
    }

    if hashes.is_empty() {
        return Err(Error::NotFound(
            "No cover art found for smart playlist".to_string(),
        ));
    }

    // For small/medium smart playlist covers, use small/medium album thumbnails
    let album_size = match size {
        ThumbnailSize::Small => ThumbnailSize::Small,
        ThumbnailSize::Medium => ThumbnailSize::Medium,
        ThumbnailSize::Large => ThumbnailSize::Medium, // Use medium for tiling efficiency
    };

    let mut covers: Vec<Vec<u8>> = Vec::new();
    for hash in hashes {
        if let Ok(Some(cover_data)) =
            crate::thumbnails::get_thumbnail(&state.database, &hash, album_size).await
        {
            covers.push(cover_data);
        }
    }

    if covers.is_empty() {
        return Err(Error::NotFound(
            "No cover art found for smart playlist".to_string(),
        ));
    }

    // If only one cover, return it directly (already at correct size)
    if covers.len() == 1 {
        return Ok(covers.remove(0));
    }

    // Target size based on requested size
    let target_size = match size {
        ThumbnailSize::Small => crate::thumbnails::THUMBNAIL_SMALL * 2, // 128px total
        ThumbnailSize::Medium => crate::thumbnails::THUMBNAIL_MEDIUM * 2, // 512px total
        ThumbnailSize::Large => crate::api::server_config::get_max_cover_size(state)
            .await
            .min(600),
    };

    // Generate tiled image
    let tiled_image =
        tokio::task::spawn_blocking(move || generate_tiled_cover(covers, target_size))
            .await
            .map_err(|e| Error::Internal(e.to_string()))??;

    Ok(tiled_image)
}

/// Get playlist folder cover art from database
async fn get_playlist_folder_cover_art(
    state: &AppState,
    folder_id: &str,
    size: ThumbnailSize,
) -> Result<Vec<u8>> {
    // Strip the pf- prefix if present (folder IDs are stored without prefix)
    let id = folder_id.strip_prefix("pf-").unwrap_or(folder_id);

    // Fetch the cover_art blob from the database
    let data = crate::db::repo::coverart::get_playlist_folder_cover_art(&state.database, id)
        .await?
        .ok_or_else(|| Error::NotFound("No cover art found for playlist folder".to_string()))?;

    // If small/medium size requested, resize the image
    if matches!(size, ThumbnailSize::Small | ThumbnailSize::Medium) {
        let target_size = match size {
            ThumbnailSize::Small => crate::thumbnails::THUMBNAIL_SMALL,
            ThumbnailSize::Medium => crate::thumbnails::THUMBNAIL_MEDIUM,
            ThumbnailSize::Large => unreachable!(),
        };

        let resized = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
            let img = image::load_from_memory(&data)
                .map_err(|e| Error::Internal(format!("Failed to decode image: {}", e)))?;
            let resized = img.resize_to_fill(target_size, target_size, FilterType::Triangle);
            let mut buffer = Cursor::new(Vec::new());
            resized
                .write_to(&mut buffer, ImageFormat::Jpeg)
                .map_err(Error::Image)?;
            Ok(buffer.into_inner())
        })
        .await
        .map_err(|e| Error::Internal(e.to_string()))??;

        return Ok(resized);
    }

    // Return original for large size
    Ok(data)
}
