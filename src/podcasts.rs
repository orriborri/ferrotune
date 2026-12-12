//! Podcast feed polling.
//!
//! Each subscribed feed (`podcast_feeds`) is polled hourly. New episodes are
//! downloaded into `<music folder>/<show title>/`, tagged with the show as
//! album and album artist, and indexed with `scanner::scan_specific_files`,
//! so they play like any other song.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, FixedOffset};
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;

use crate::api::common::tag_io::{update_tags, CoverArtAction};
use crate::api::tags::TagEntry;
use crate::db::repo::podcasts::{self, PodcastFeed};
use crate::db::Database;

const POLL_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// shortcut: only the newest episodes are kept in sync, and one of them deleted
/// from disk is downloaded again; track downloaded GUIDs if that bites.
const EPISODES_PER_FEED: usize = 5;

#[derive(Debug, Deserialize)]
struct Rss {
    channel: Channel,
}

#[derive(Debug, Default)]
struct Channel {
    title: Option<String>,
    items: Vec<Item>,
}

#[derive(Debug, Default)]
struct Item {
    title: Option<String>,
    pub_date: Option<String>,
    enclosure: Option<Enclosure>,
}

// quick-xml keys elements by local name, so `<itunes:title>` arrives as a
// second `title`, which derived structs reject. These keep the first one.
impl<'de> Deserialize<'de> for Channel {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(FirstWins::<Channel>(std::marker::PhantomData))
    }
}

impl<'de> Deserialize<'de> for Item {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(FirstWins::<Item>(std::marker::PhantomData))
    }
}

trait RssElement: Default {
    fn read_field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
    ) -> Result<(), A::Error>;
}

impl RssElement for Channel {
    fn read_field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
    ) -> Result<(), A::Error> {
        match key {
            "title" if self.title.is_none() => self.title = Some(map.next_value()?),
            "item" => self.items.push(map.next_value()?),
            _ => {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(())
    }
}

impl RssElement for Item {
    fn read_field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
    ) -> Result<(), A::Error> {
        match key {
            "title" if self.title.is_none() => self.title = Some(map.next_value()?),
            "pubDate" if self.pub_date.is_none() => self.pub_date = Some(map.next_value()?),
            "enclosure" if self.enclosure.is_none() => self.enclosure = Some(map.next_value()?),
            _ => {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(())
    }
}

struct FirstWins<T>(std::marker::PhantomData<T>);

impl<'de, T: RssElement> Visitor<'de> for FirstWins<T> {
    type Value = T;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("an RSS element")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<T, A::Error> {
        let mut value = T::default();
        while let Some(key) = map.next_key::<String>()? {
            value.read_field(&key, &mut map)?;
        }
        Ok(value)
    }
}

#[derive(Debug, Deserialize)]
struct Enclosure {
    #[serde(rename = "@url")]
    url: String,
    #[serde(rename = "@type")]
    mime: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Episode {
    pub title: String,
    pub published: DateTime<FixedOffset>,
    pub url: String,
    pub extension: &'static str,
}

#[derive(Debug, PartialEq)]
pub struct Feed {
    pub title: String,
    /// Newest first, at most `EPISODES_PER_FEED`.
    pub episodes: Vec<Episode>,
}

/// Parses an RSS feed, keeping the newest episodes with a playable enclosure.
pub fn parse_feed(xml: &str) -> Result<Feed, String> {
    let rss: Rss = quick_xml::de::from_str(xml).map_err(|e| format!("Invalid RSS feed: {e}"))?;
    let mut episodes: Vec<Episode> = rss
        .channel
        .items
        .into_iter()
        .filter_map(|item| {
            let enclosure = item.enclosure?;
            let published = DateTime::parse_from_rfc2822(item.pub_date?.trim()).ok()?;
            Some(Episode {
                title: item.title.unwrap_or_default().trim().to_string(),
                published,
                extension: audio_extension(&enclosure.url, enclosure.mime.as_deref())?,
                url: enclosure.url,
            })
        })
        .collect();
    episodes.sort_by_key(|episode| std::cmp::Reverse(episode.published));
    episodes.truncate(EPISODES_PER_FEED);
    Ok(Feed {
        title: rss
            .channel
            .title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .ok_or("RSS feed has no title")?,
        episodes,
    })
}

/// The file extension to save an enclosure under; `None` when the scanner
/// would not index it.
fn audio_extension(url: &str, mime: Option<&str>) -> Option<&'static str> {
    const SUPPORTED: [&str; 7] = ["mp3", "m4a", "mp4", "aac", "ogg", "opus", "flac"];
    let from_url = reqwest::Url::parse(url).ok().and_then(|url| {
        let ext = Path::new(url.path()).extension()?.to_str()?.to_lowercase();
        SUPPORTED.into_iter().find(|supported| *supported == ext)
    });
    from_url.or(match mime {
        Some("audio/mpeg" | "audio/mp3") => Some("mp3"),
        Some("audio/mp4" | "audio/x-m4a" | "audio/m4a") => Some("m4a"),
        Some("audio/aac") => Some("aac"),
        Some("audio/ogg") => Some("ogg"),
        Some("audio/opus") => Some("opus"),
        _ => None,
    })
}

/// Makes feed-controlled text safe as a single path component.
pub fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .take(150)
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        "Untitled".to_string()
    } else {
        trimmed.to_string()
    }
}

fn episode_path(show_dir: &Path, episode: &Episode) -> PathBuf {
    show_dir.join(format!(
        "{} {}.{}",
        episode.published.format("%Y-%m-%d"),
        safe_file_name(&episode.title),
        episode.extension
    ))
}

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .user_agent(concat!("ferrotune/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("static reqwest client config")
}

pub async fn fetch_feed(http: &reqwest::Client, url: &str) -> Result<Feed, String> {
    let response = http
        .get(url)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("Failed to fetch feed: {e}"))?;
    let body = response
        .text()
        .await
        .map_err(|e| format!("Failed to read feed: {e}"))?;
    parse_feed(&body)
}

/// Downloads the feed's missing episodes and indexes them. Returns the feed
/// title so the subscription can follow renames.
pub async fn sync_feed(
    database: &Database,
    http: &reqwest::Client,
    feed: &PodcastFeed,
) -> Result<String, String> {
    let parsed = fetch_feed(http, &feed.url).await?;
    let folder = crate::db::repo::music_folders::find_by_id(database, feed.music_folder_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("Music folder no longer exists")?;
    let show_dir = Path::new(&folder.path).join(safe_file_name(&parsed.title));
    tokio::fs::create_dir_all(&show_dir)
        .await
        .map_err(|e| format!("Failed to create {}: {e}", show_dir.display()))?;

    let mut downloaded = Vec::new();
    let mut first_error = None;
    for episode in &parsed.episodes {
        let path = episode_path(&show_dir, episode);
        if path.exists() {
            continue;
        }
        match download_episode(http, &parsed.title, episode, &path).await {
            Ok(()) => downloaded.push(path),
            Err(error) => {
                tracing::warn!("Podcast episode {}: {error}", episode.url);
                first_error.get_or_insert(error);
            }
        }
    }

    if !downloaded.is_empty() {
        tracing::info!(
            "Downloaded {} episode(s) of {}",
            downloaded.len(),
            parsed.title
        );
        crate::scanner::scan_specific_files(database, folder.id, downloaded)
            .await
            .map_err(|e| format!("Failed to index episodes: {e}"))?;
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(parsed.title),
    }
}

/// Streams the episode to a `.part` file, tags it, then moves it into place so
/// the library watcher never sees a half-written or untagged file.
async fn download_episode(
    http: &reqwest::Client,
    show: &str,
    episode: &Episode,
    path: &Path,
) -> Result<(), String> {
    let partial = path.with_extension(format!("{}.part", episode.extension));
    let result = async {
        let mut response = http
            .get(&episode.url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| format!("Download failed: {e}"))?;
        let mut file = tokio::fs::File::create(&partial)
            .await
            .map_err(|e| format!("Failed to create {}: {e}", partial.display()))?;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| format!("Download failed: {e}"))?
        {
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("Failed to write {}: {e}", partial.display()))?;
        }
        file.flush().await.map_err(|e| e.to_string())?;
        drop(file);

        let tags = vec![
            TagEntry::new("TITLE", episode.title.clone()),
            TagEntry::new("ALBUM", show),
            TagEntry::new("ALBUMARTIST", show),
            TagEntry::new("ARTIST", show),
            TagEntry::new("DATE", episode.published.format("%Y-%m-%d").to_string()),
            TagEntry::new("GENRE", "Podcast"),
        ];
        let tag_path = partial.clone();
        tokio::task::spawn_blocking(move || {
            update_tags(&tag_path, &tags, &[], CoverArtAction::Keep)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Failed to tag episode: {e}"))?;

        tokio::fs::rename(&partial, path)
            .await
            .map_err(|e| format!("Failed to move episode into place: {e}"))
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&partial).await;
    }
    result
}

async fn sync_all(database: &Database, http: &reqwest::Client) {
    let feeds = match podcasts::list_feeds(database).await {
        Ok(feeds) => feeds,
        Err(error) => {
            tracing::warn!("Failed to list podcast feeds: {error}");
            return;
        }
    };
    for feed in feeds {
        sync_and_record(database, http, &feed).await;
    }
}

pub async fn sync_and_record(database: &Database, http: &reqwest::Client, feed: &PodcastFeed) {
    let outcome = sync_feed(database, http, feed).await;
    let (title, error) = match &outcome {
        Ok(title) => (Some(title.as_str()), None),
        Err(error) => (None, Some(error.as_str())),
    };
    if let Err(db_error) = podcasts::record_check(database, feed.id, title, error).await {
        tracing::warn!(
            "Failed to record podcast check for {}: {db_error}",
            feed.url
        );
    }
}

pub fn spawn_poller(database: Database) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let http = http_client();
        let mut interval = tokio::time::interval(POLL_INTERVAL);
        loop {
            interval.tick().await;
            sync_all(&database, &http).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:atom="http://www.w3.org/2005/Atom">
  <channel>
    <title> My Show </title>
    <atom:link href="https://example.com/feed" rel="self"/>
    <itunes:author>Someone</itunes:author>
    <image><title>My Show</title><url>https://example.com/a.jpg</url></image>
    <item>
      <title>Older</title>
      <itunes:title>Older (itunes)</itunes:title>
      <guid isPermaLink="false">a</guid>
      <pubDate>Mon, 01 Dec 2025 10:00:00 +0000</pubDate>
      <enclosure url="https://cdn.example.com/older.mp3?x=1" length="1" type="audio/mpeg"/>
    </item>
    <item>
      <title>Newer: part 2/3 &amp; more</title>
      <pubDate>Tue, 02 Dec 2025 10:00:00 GMT</pubDate>
      <enclosure url="https://cdn.example.com/stream" type="audio/x-m4a"/>
    </item>
    <item>
      <title>No audio</title>
      <pubDate>Wed, 03 Dec 2025 10:00:00 GMT</pubDate>
    </item>
    <item>
      <title>Video</title>
      <pubDate>Wed, 03 Dec 2025 10:00:00 GMT</pubDate>
      <enclosure url="https://cdn.example.com/v.mkv" type="video/x-matroska"/>
    </item>
  </channel>
</rss>"#;

    #[test]
    fn parses_playable_episodes_newest_first() {
        let feed = parse_feed(FEED).unwrap();
        assert_eq!(feed.title, "My Show");
        let summary: Vec<_> = feed
            .episodes
            .iter()
            .map(|e| (e.title.as_str(), e.extension, e.url.as_str()))
            .collect();
        assert_eq!(
            summary,
            [
                (
                    "Newer: part 2/3 & more",
                    "m4a",
                    "https://cdn.example.com/stream"
                ),
                ("Older", "mp3", "https://cdn.example.com/older.mp3?x=1"),
            ]
        );
    }

    #[test]
    fn keeps_only_the_newest_episodes() {
        let items: String = (1..=9)
            .map(|day| {
                format!(
                    "<item><title>E{day}</title><pubDate>0{day} Dec 2025 10:00:00 +0000</pubDate>\
                     <enclosure url=\"https://x/{day}.mp3\"/></item>"
                )
            })
            .collect();
        let xml = format!("<rss><channel><title>S</title>{items}</channel></rss>");
        let titles: Vec<_> = parse_feed(&xml)
            .unwrap()
            .episodes
            .into_iter()
            .map(|e| e.title)
            .collect();
        assert_eq!(titles, ["E9", "E8", "E7", "E6", "E5"]);
    }

    #[test]
    fn rejects_non_rss() {
        assert!(parse_feed("<html><body>nope</body></html>").is_err());
    }

    #[test]
    fn file_names_cannot_escape_the_show_folder() {
        assert_eq!(safe_file_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe_file_name(".."), "Untitled");
        assert_eq!(safe_file_name("  "), "Untitled");
        assert_eq!(safe_file_name("a\0b\nc"), "a_b_c");
        assert_eq!(safe_file_name("Part 2/3: Why?"), "Part 2_3_ Why_");
        assert_eq!(safe_file_name(&"x".repeat(500)).len(), 150);
    }
}
