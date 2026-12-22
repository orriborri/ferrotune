use crate::api::common::models::*;
use crate::api::common::sort_fields::GenreSortField;
use crate::api::common::starring::{get_ratings_map, get_starred_map};
use crate::api::common::utils::{
    format_datetime_iso, format_datetime_iso_ms, get_content_type_for_format,
};
use crate::db::models::{Album, ItemType, Song};
use std::collections::HashMap;

// ===================================
// Core Logic Functions
// ===================================

/// Get all artists grouped by first letter (for getArtists endpoint)
pub async fn get_artists_logic(
    database: &crate::db::Database,
    user_id: i64,
) -> crate::error::Result<ArtistsIndex> {
    let artists = crate::db::repo::browse::get_artists_for_user(database, user_id).await?;

    // Get starred status and ratings for all artists
    let artist_ids: Vec<String> = artists.iter().map(|a| a.id.clone()).collect();
    let starred_map = get_starred_map(database, user_id, ItemType::Artist, &artist_ids).await?;
    let ratings_map = get_ratings_map(database, user_id, ItemType::Artist, &artist_ids).await?;

    // Group artists by first letter
    let mut grouped: HashMap<String, Vec<ArtistResponse>> = HashMap::new();

    for artist in artists {
        let first_char = artist
            .sort_name
            .as_ref()
            .unwrap_or(&artist.name)
            .chars()
            .next()
            .unwrap_or('#')
            .to_uppercase()
            .to_string();

        let index_name = if first_char.chars().next().unwrap().is_alphabetic() {
            first_char
        } else {
            "#".to_string()
        };

        let starred = starred_map.get(&artist.id).cloned();
        let user_rating = ratings_map.get(&artist.id).copied();

        grouped.entry(index_name).or_default().push(ArtistResponse {
            id: artist.id.clone(),
            name: artist.name.clone(),
            album_count: Some(artist.album_count),
            song_count: Some(artist.song_count),
            cover_art: Some(artist.id),
            cover_art_data: None,
            starred,
            user_rating,
        });
    }

    // Sort into index list
    let mut indexes: Vec<ArtistIndex> = grouped
        .into_iter()
        .map(|(name, mut artists)| {
            artists.sort_by_key(|a| a.name.to_lowercase());
            ArtistIndex {
                name,
                artist: artists,
            }
        })
        .collect();

    indexes.sort_by_key(|a| a.name.to_lowercase());

    Ok(ArtistsIndex { index: indexes })
}

/// Get artist metadata. Child collections have dedicated paginated endpoints.
pub async fn get_artist_logic(
    database: &crate::db::Database,
    user_id: i64,
    artist_id: &str,
) -> crate::error::Result<ArtistDetail> {
    let artist = crate::db::repo::browse::get_artist_by_id(database, artist_id)
        .await?
        .ok_or_else(|| crate::error::Error::NotFound(format!("Artist {} not found", artist_id)))?;
    if crate::db::repo::podcasts::artist_is_podcast_only(database, artist_id).await? {
        return Err(crate::error::Error::NotFound(format!(
            "Artist {} not found",
            artist_id
        )));
    }

    // Get starred status and rating for the artist itself
    let artist_ids_vec = vec![artist_id.to_string()];
    let artist_starred_map =
        get_starred_map(database, user_id, ItemType::Artist, &artist_ids_vec).await?;
    let artist_ratings_map =
        get_ratings_map(database, user_id, ItemType::Artist, &artist_ids_vec).await?;

    Ok(ArtistDetail {
        id: artist.id.clone(),
        name: artist.name,
        album_count: Some(artist.album_count),
        song_count: Some(artist.song_count),
        cover_art: Some(artist.id.clone()),
        cover_art_data: None,
        starred: artist_starred_map.get(&artist.id).cloned(),
        user_rating: artist_ratings_map.get(&artist.id).copied(),
    })
}

/// Get album metadata. Songs are exposed through the paginated album endpoint.
pub async fn get_album_logic(
    database: &crate::db::Database,
    user_id: i64,
    album_id: &str,
) -> crate::error::Result<AlbumDetail> {
    let album = crate::db::repo::browse::get_album_by_id(database, album_id)
        .await?
        .ok_or_else(|| crate::error::Error::NotFound(format!("Album {} not found", album_id)))?;
    if crate::db::repo::podcasts::album_is_podcast_only(database, album_id).await? {
        return Err(crate::error::Error::NotFound(format!(
            "Album {} not found",
            album_id
        )));
    }

    // Get starred status and rating for the album itself
    let album_ids_vec = vec![album_id.to_string()];
    let album_starred_map =
        get_starred_map(database, user_id, ItemType::Album, &album_ids_vec).await?;
    let album_ratings_map =
        get_ratings_map(database, user_id, ItemType::Album, &album_ids_vec).await?;

    Ok(AlbumDetail {
        id: album.id.clone(),
        name: album.name.clone(),
        artist: album.artist_name.clone(),
        artist_id: album.artist_id.clone(),
        cover_art: Some(album.id.clone()),
        cover_art_data: None,
        song_count: album.song_count,
        duration: album.duration,
        year: album.year,
        genre: album.genre,
        created: format_datetime_iso_ms(album.created_at),
        starred: album_starred_map.get(&album.id).cloned(),
        user_rating: album_ratings_map.get(&album.id).copied(),
    })
}

/// Get song details (for getSong endpoint)
pub async fn get_song_logic(
    database: &crate::db::Database,
    user_id: i64,
    song_id: &str,
) -> crate::error::Result<SongResponse> {
    if !crate::db::repo::podcasts::podcast_song_visible_to(database, user_id, song_id).await? {
        return Err(crate::error::Error::NotFound(format!(
            "Song {} not found",
            song_id
        )));
    }
    let song_with_folder = crate::db::repo::browse::get_song_by_id_with_folder(database, song_id)
        .await?
        .ok_or_else(|| crate::error::Error::NotFound(format!("Song {} not found", song_id)))?;

    let folder_path = song_with_folder.folder_path.clone();
    let mut song = song_with_folder.into_song();
    crate::db::repo::song_likes::attach_song_likes(
        database,
        user_id,
        std::slice::from_mut(&mut song),
    )
    .await?;
    crate::db::repo::listening::attach_song_listening_time(
        database,
        user_id,
        std::slice::from_mut(&mut song),
    )
    .await?;

    // Get album info if available
    let album = if let Some(album_id) = &song.album_id {
        crate::db::repo::browse::get_album_by_id(database, album_id).await?
    } else {
        None
    };

    // Get starred status and rating
    let song_ids_vec = vec![song_id.to_string()];
    let starred_map = get_starred_map(database, user_id, ItemType::Song, &song_ids_vec).await?;
    let starred = starred_map.get(song_id).cloned();
    let ratings_map = get_ratings_map(database, user_id, ItemType::Song, &song_ids_vec).await?;
    let user_rating = ratings_map.get(song_id).copied();

    // Get play statistics
    let play_stats = get_song_play_stats(database, user_id, song_id).await?;

    Ok(song_to_response_with_stats(
        song,
        album.as_ref(),
        starred,
        user_rating,
        Some(play_stats),
        folder_path.as_deref(),
        None,
    ))
}

/// Get all genres (for getGenres endpoint)
pub async fn get_genres_logic(
    database: &crate::db::Database,
    user_id: i64,
    filter: Option<&str>,
    sort: Option<GenreSortField>,
    descending: bool,
) -> crate::error::Result<GenresList> {
    let genres = crate::db::repo::browse::list_genres_for_user(database, user_id).await?;
    let needle = filter
        .map(str::trim)
        .filter(|filter| !filter.is_empty())
        .map(str::to_lowercase);

    let json_genres: Vec<GenreResponse> = genres
        .into_iter()
        .filter(|r| {
            needle
                .as_deref()
                .is_none_or(|needle| r.genre.to_lowercase().contains(needle))
        })
        .map(|r| GenreResponse {
            name: r.genre,
            song_count: r.song_count,
            album_count: r.album_count,
        })
        .collect();
    let mut json_genres = json_genres;
    json_genres.sort_by(|a, b| {
        let by_name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
        let primary = match sort {
            Some(GenreSortField::SongCount) => a.song_count.cmp(&b.song_count),
            Some(GenreSortField::AlbumCount) => a.album_count.cmp(&b.album_count),
            Some(GenreSortField::Name) | None => by_name(),
        };
        let primary = if descending {
            primary.reverse()
        } else {
            primary
        };
        primary.then_with(by_name)
    });

    Ok(GenresList { genre: json_genres })
}

/// Get indexes (for getIndexes endpoint)
/// Returns top-level directories grouped by first letter.
/// IDs are returned as "dir-<urlencoded_path>" to support filesystem browsing.
pub async fn get_indexes_logic(
    database: &crate::db::Database,
    user_id: i64,
    folder_id: Option<i64>,
) -> crate::error::Result<(Vec<DirectoryIndex>, i64)> {
    // Get top-level directory names from songs table by extracting the first
    // path component in Rust. Files in the root (no '/') are ignored.
    let file_paths =
        crate::db::repo::browse::list_visible_file_paths(database, user_id, folder_id).await?;

    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut directory_names: Vec<String> = Vec::new();
    for path in file_paths {
        let Some(idx) = path.find('/') else {
            continue;
        };
        let name = &path[..idx];
        if name.is_empty() {
            continue;
        }
        if seen.insert(name.to_string()) {
            directory_names.push(name.to_string());
        }
    }
    directory_names.sort_by_key(|s| s.to_lowercase());

    // Group by first letter
    let mut grouped: HashMap<String, Vec<DirectoryArtist>> = HashMap::new();

    for name in directory_names {
        if name.is_empty() {
            continue;
        }

        let first_char = name
            .chars()
            .next()
            .unwrap_or('#')
            .to_uppercase()
            .to_string();

        let index_name = if first_char.chars().next().unwrap().is_alphabetic() {
            first_char
        } else {
            "#".to_string()
        };

        // Construct ID compatible with getMusicDirectory (dir-<urlencoded>)
        let id = format!("dir-{}", urlencoding::encode(&name));

        grouped
            .entry(index_name)
            .or_default()
            .push(DirectoryArtist {
                id,
                name,
                starred: None,
                user_rating: None,
            });
    }

    // Sort into index list
    let mut indexes: Vec<DirectoryIndex> = grouped
        .into_iter()
        .map(|(name, mut artists)| {
            artists.sort_by_key(|a| a.name.to_lowercase());
            DirectoryIndex {
                name,
                artist: artists,
            }
        })
        .collect();

    indexes.sort_by(|a, b| {
        // Put # at the end
        match (a.name.as_str(), b.name.as_str()) {
            ("#", "#") => std::cmp::Ordering::Equal,
            ("#", _) => std::cmp::Ordering::Greater,
            (_, "#") => std::cmp::Ordering::Less,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        }
    });

    // Get last modification time (use current time as approximation)
    let last_modified = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    Ok((indexes, last_modified))
}

// ===================================
// Helper Functions
// ===================================

/// Get play statistics for a song from scrobbles table
pub async fn get_song_play_stats(
    database: &crate::db::Database,
    user_id: i64,
    song_id: &str,
) -> crate::error::Result<SongPlayStats> {
    let row =
        crate::db::repo::browse::get_song_play_count_and_last(database, user_id, song_id).await?;
    let row = (row.play_count, row.last_played);

    // Convert zero play count to None (never played)
    let (play_count, last_played) = if row.0 == 0 {
        (None, None)
    } else {
        (Some(row.0), row.1.map(format_datetime_iso))
    };

    Ok(SongPlayStats {
        play_count,
        last_played,
    })
}

// Helper function to convert Song model to API response
pub fn song_to_response(
    song: Song,
    album: Option<&Album>,
    starred: Option<String>,
    user_rating: Option<i32>,
) -> SongResponse {
    song_to_response_with_stats(song, album, starred, user_rating, None, None, None)
}

// Helper function to convert Song model to API response with optional play stats and folder path
pub fn song_to_response_with_stats(
    song: Song,
    album: Option<&Album>,
    starred: Option<String>,
    user_rating: Option<i32>,
    play_stats: Option<SongPlayStats>,
    folder_path: Option<&str>,
    cover_art_data: Option<String>,
) -> SongResponse {
    let content_type = get_content_type_for_format(&song.file_format);

    // Use song's artist name, fall back to album artist if empty
    let artist = if song.artist_name.is_empty() {
        album
            .map(|a| a.artist_name.clone())
            .unwrap_or_else(|| "Unknown Artist".to_string())
    } else {
        song.artist_name.clone()
    };

    let (play_count, last_played) = play_stats
        .map(|s| (s.play_count, s.last_played))
        .unwrap_or((None, None));

    // Use song's own ID for cover art. The cover art endpoint will look up the song's
    // cover_art_hash first, falling back to album cover only if the song has no hash.
    // This enables individual songs to have different cover art than their album.
    let cover_art = song.id.clone();

    // Use album name from Album object if provided, otherwise use song's album_name field
    let album_name = album
        .map(|a| a.name.clone())
        .or_else(|| song.album_name.clone());

    // For ReplayGain, prefer computed values if available, fall back to original tags
    let replay_gain_track_gain = song
        .computed_replaygain_track_gain
        .or(song.original_replaygain_track_gain);
    let replay_gain_track_peak = song
        .computed_replaygain_track_peak
        .or(song.original_replaygain_track_peak);

    // Also expose original and computed values separately for detailed display
    let original_replay_gain_track_gain = song.original_replaygain_track_gain;
    let original_replay_gain_track_peak = song.original_replaygain_track_peak;
    let computed_replay_gain_track_gain = song.computed_replaygain_track_gain;
    let computed_replay_gain_track_peak = song.computed_replaygain_track_peak;

    SongResponse {
        id: song.id.clone(),
        parent: song.album_id.clone(),
        title: song.title,
        album: album_name,
        album_id: song.album_id,
        artist,
        artist_id: song.artist_id,
        track: song.track_number,
        disc_number: Some(song.disc_number),
        year: song.year,
        genre: song.genre,
        cover_art: Some(cover_art),
        cover_art_data,
        cover_art_width: song.cover_art_width,
        cover_art_height: song.cover_art_height,
        size: song.file_size,
        content_type: content_type.to_string(),
        suffix: song.file_format.clone(),
        duration: song.duration,
        bit_rate: song.bitrate,
        path: song.file_path.clone(),
        full_path: folder_path.map(|fp| format!("{}/{}", fp, song.file_path)),
        starred,
        user_rating,
        created: format_datetime_iso_ms(song.created_at),
        media_type: "music".to_string(),
        play_count,
        last_played,
        play_starts: song.play_starts,
        listening_seconds: song.listening_seconds,
        like_count: song.like_count,
        last_liked: song.last_liked.map(format_datetime_iso_ms),
        replay_gain_track_gain,
        replay_gain_track_peak,
        original_replay_gain_track_gain,
        original_replay_gain_track_peak,
        computed_replay_gain_track_gain,
        computed_replay_gain_track_peak,
    }
}
