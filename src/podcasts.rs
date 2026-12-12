//! Podcast feed polling and RSS parsing.
//!
//! `parse_feed` turns an RSS document into a `Feed`: its metadata and every
//! playable episode. `sync_feed` stores that in the podcast tables.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, FixedOffset};
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::Deserialize;

use crate::db::repo::podcasts::{self, PodcastFeed};
use crate::db::Database;

const POLL_INTERVAL: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Deserialize)]
struct Rss {
    channel: Channel,
}

#[derive(Debug, Default)]
struct Channel {
    title: Option<String>,
    author: Option<String>,
    description: Option<String>,
    summary: Option<String>,
    categories: Vec<String>,
    /// `<itunes:image href>`, preferred over the RSS `<image><url>`.
    itunes_image: Option<String>,
    rss_image: Option<String>,
    website: Option<String>,
    language: Option<String>,
    new_feed_url: Option<String>,
    items: Vec<Item>,
}

#[derive(Debug, Default)]
struct Item {
    title: Option<String>,
    pub_date: Option<String>,
    enclosure: Option<Enclosure>,
    guid: Option<String>,
    link: Option<String>,
    description: Option<String>,
    summary: Option<String>,
    encoded: Option<String>,
    itunes_image: Option<String>,
    duration: Option<String>,
    season: Option<String>,
    episode: Option<String>,
}

// quick-xml keys elements by local name, so `<itunes:title>` arrives as a
// second `title`, which derived structs reject. These keep the first one, so
// the winner depends on element order (quick-xml drops namespace prefixes).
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

/// An element that may carry attributes or children, such as `<guid
/// isPermaLink="false">`, `<atom:link href>`, `<image><url>` or
/// `<itunes:image href>`. Plain text elements are read as `text`.
#[derive(Debug, Default, Deserialize)]
struct Element {
    #[serde(rename = "$text", default)]
    text: Option<String>,
    #[serde(rename = "@href", default)]
    href: Option<String>,
    #[serde(rename = "@text", default)]
    text_attr: Option<String>,
    #[serde(default)]
    url: Option<String>,
    /// Nested `<itunes:category>` elements.
    #[serde(default)]
    category: Vec<Element>,
}

impl Element {
    fn text(self) -> Option<String> {
        clean(self.text)
    }

    /// The `text` attributes of this category and its nested ones.
    fn category_names(self, into: &mut Vec<String>) {
        if let Some(name) = clean(self.text_attr.or(self.text)) {
            into.push(name);
        }
        for child in self.category {
            child.category_names(into);
        }
    }
}

impl RssElement for Channel {
    fn read_field<'de, A: MapAccess<'de>>(
        &mut self,
        key: &str,
        map: &mut A,
    ) -> Result<(), A::Error> {
        match key {
            "title" if self.title.is_none() => self.title = Some(map.next_value()?),
            "author" if self.author.is_none() => self.author = Some(map.next_value()?),
            "description" if self.description.is_none() => {
                self.description = Some(map.next_value()?)
            }
            "summary" if self.summary.is_none() => self.summary = Some(map.next_value()?),
            "language" if self.language.is_none() => self.language = Some(map.next_value()?),
            "new-feed-url" if self.new_feed_url.is_none() => {
                self.new_feed_url = Some(map.next_value()?)
            }
            "link" if self.website.is_none() => {
                self.website = map.next_value::<Element>()?.text();
            }
            "image" => {
                let image: Element = map.next_value()?;
                match (image.href, image.url) {
                    (Some(href), _) => self.itunes_image = self.itunes_image.take().or(Some(href)),
                    (None, Some(url)) => self.rss_image = self.rss_image.take().or(Some(url)),
                    (None, None) => {}
                }
            }
            "category" => map
                .next_value::<Element>()?
                .category_names(&mut self.categories),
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
            "guid" if self.guid.is_none() => self.guid = map.next_value::<Element>()?.text(),
            "link" if self.link.is_none() => self.link = map.next_value::<Element>()?.text(),
            "description" if self.description.is_none() => {
                self.description = Some(map.next_value()?)
            }
            "summary" if self.summary.is_none() => self.summary = Some(map.next_value()?),
            "encoded" if self.encoded.is_none() => self.encoded = Some(map.next_value()?),
            "image" => {
                let image: Element = map.next_value()?;
                if let Some(href) = image.href {
                    self.itunes_image.get_or_insert(href);
                }
            }
            "duration" if self.duration.is_none() => self.duration = Some(map.next_value()?),
            "season" if self.season.is_none() => self.season = Some(map.next_value()?),
            "episode" if self.episode.is_none() => self.episode = Some(map.next_value()?),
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
    /// The RSS `<guid>`, else the enclosure URL. Identifies the episode in its feed.
    pub guid: String,
    pub audio_url: String,
    pub title: String,
    pub show_notes: Option<String>,
    pub artwork: Option<String>,
    /// `None` when the item has no parseable `pubDate`. Sorted last.
    pub published_at: Option<DateTime<FixedOffset>>,
    pub duration_seconds: Option<i64>,
    pub season: Option<i64>,
    pub episode_number: Option<i64>,
    pub link: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Feed {
    pub title: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub categories: Vec<String>,
    pub artwork: Option<String>,
    pub website: Option<String>,
    pub language: Option<String>,
    pub new_feed_url: Option<String>,
    /// Newest first; every item with a playable enclosure.
    pub episodes: Vec<Episode>,
}

/// Parses an RSS feed into its metadata and every playable episode.
pub fn parse_feed(xml: &str) -> Result<Feed, String> {
    let rss: Rss = quick_xml::de::from_str(xml).map_err(|e| format!("Invalid RSS feed: {e}"))?;
    let channel = rss.channel;
    let mut episodes: Vec<Episode> = channel.items.into_iter().filter_map(into_episode).collect();
    episodes.sort_by_key(|episode| Reverse(episode.published_at));
    // A guid repeated within one feed would violate the (feed, guid) key; keep the newest.
    let mut seen = HashSet::new();
    episodes.retain(|episode| seen.insert(episode.guid.clone()));
    Ok(Feed {
        title: clean(channel.title).ok_or("RSS feed has no title")?,
        author: clean(channel.author),
        description: clean(channel.description.or(channel.summary)),
        categories: dedupe(channel.categories),
        artwork: channel.itunes_image.or(channel.rss_image),
        website: clean(channel.website),
        language: clean(channel.language),
        new_feed_url: clean(channel.new_feed_url),
        episodes,
    })
}

fn into_episode(item: Item) -> Option<Episode> {
    let enclosure = item.enclosure?;
    audio_extension(&enclosure.url, enclosure.mime.as_deref())?;
    Some(Episode {
        guid: clean(item.guid).unwrap_or_else(|| enclosure.url.clone()),
        audio_url: enclosure.url,
        title: item.title.unwrap_or_default().trim().to_string(),
        show_notes: clean(item.encoded.or(item.description).or(item.summary)),
        artwork: item.itunes_image,
        published_at: item
            .pub_date
            .and_then(|date| DateTime::parse_from_rfc2822(date.trim()).ok()),
        duration_seconds: item.duration.as_deref().and_then(parse_duration),
        season: item.season.and_then(|s| s.trim().parse().ok()),
        episode_number: item.episode.and_then(|e| e.trim().parse().ok()),
        link: clean(item.link),
    })
}

/// Removes repeats, keeping the first occurrence of each.
pub fn dedupe(items: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.clone()))
        .collect()
}

/// Trims text and drops it when nothing is left.
fn clean(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// `itunes:duration`: seconds, `MM:SS` or `HH:MM:SS`, where only the last part
/// may be fractional.
fn parse_duration(text: &str) -> Option<i64> {
    let parts: Vec<&str> = text.trim().split(':').map(str::trim).collect();
    let (last, leading) = parts.split_last()?;
    if leading.len() > 2 {
        return None;
    }
    let mut total = 0.0;
    for part in leading {
        total = total * 60.0 + f64::from(part.parse::<u32>().ok()?);
    }
    let seconds: f64 = last.parse().ok()?;
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some((total * 60.0 + seconds).round() as i64)
}

/// Whether the scanner can index an enclosure, judged by its URL extension or
/// MIME type.
fn audio_extension(url: &str, mime: Option<&str>) -> Option<&'static str> {
    const SUPPORTED: [&str; 7] = ["mp3", "m4a", "mp4", "aac", "ogg", "opus", "flac"];
    let from_url = reqwest::Url::parse(url).ok().and_then(|url| {
        let ext = std::path::Path::new(url.path())
            .extension()?
            .to_str()?
            .to_lowercase();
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

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .user_agent(concat!("ferrotune/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("static reqwest client config")
}

/// Largest feed body read; a bigger response is an error, not a truncated parse.
const MAX_FEED_BYTES: usize = 20 * 1024 * 1024;

// shortcut: any podcast user can make the server GET arbitrary URLs incl. LAN; reject non-global IPs if untrusted users get access
pub async fn fetch_feed(http: &reqwest::Client, url: &str) -> Result<Feed, String> {
    let mut response = http
        .get(url)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("Failed to fetch feed: {e}"))?;
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("Failed to read feed: {e}"))?
    {
        if body.len() + chunk.len() > MAX_FEED_BYTES {
            return Err(format!("Feed is larger than {MAX_FEED_BYTES} bytes"));
        }
        body.extend_from_slice(&chunk);
    }
    // shortcut: assumes UTF-8 (non-UTF-8 feeds get replacement characters); decode by charset if one shows up.
    parse_feed(&String::from_utf8_lossy(&body))
}

/// Fetches the feed and stores its metadata and episodes. Nothing is deleted.
pub async fn sync_feed(
    database: &Database,
    http: &reqwest::Client,
    feed: &PodcastFeed,
) -> Result<(), String> {
    let parsed = fetch_feed(http, &feed.url).await?;
    let stored = podcasts::upsert_feed_metadata(database, &feed.url, &parsed)
        .await
        .map_err(|e| e.to_string())?;
    podcasts::upsert_episodes(database, stored.id, &parsed.episodes)
        .await
        .map_err(|e| e.to_string())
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
    let error = sync_feed(database, http, feed).await.err();
    if let Err(db_error) = podcasts::record_check(database, feed.id, error.as_deref()).await {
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
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd" xmlns:atom="http://www.w3.org/2005/Atom" xmlns:content="http://purl.org/rss/1.0/modules/content/">
  <channel>
    <title> My Show </title>
    <link>https://show.example.com/</link>
    <atom:link href="https://example.com/feed" rel="self"/>
    <language>en-us</language>
    <description>About the show</description>
    <itunes:summary>Summary of the show</itunes:summary>
    <itunes:author>Someone</itunes:author>
    <itunes:new-feed-url>https://new.example.com/feed.xml</itunes:new-feed-url>
    <itunes:category text="Technology"><itunes:category text="Software"/></itunes:category>
    <category>Plain</category>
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

    fn episode_titles(feed: &Feed) -> Vec<&str> {
        feed.episodes.iter().map(|e| e.title.as_str()).collect()
    }

    #[test]
    fn parses_feed_metadata() {
        let feed = parse_feed(FEED).unwrap();
        assert_eq!(feed.title, "My Show");
        assert_eq!(feed.author.as_deref(), Some("Someone"));
        assert_eq!(feed.description.as_deref(), Some("About the show"));
        assert_eq!(feed.categories, ["Technology", "Software", "Plain"]);
        assert_eq!(feed.artwork.as_deref(), Some("https://example.com/a.jpg"));
        assert_eq!(feed.website.as_deref(), Some("https://show.example.com/"));
        assert_eq!(feed.language.as_deref(), Some("en-us"));
        assert_eq!(
            feed.new_feed_url.as_deref(),
            Some("https://new.example.com/feed.xml")
        );
    }

    #[test]
    fn feed_description_falls_back_to_itunes_summary_and_itunes_image_wins() {
        let xml = r#"<rss xmlns:itunes="x"><channel><title>S</title>
            <itunes:summary>Only summary</itunes:summary>
            <image><url>https://rss.example/a.jpg</url></image>
            <itunes:image href="https://itunes.example/b.jpg"/>
            </channel></rss>"#;
        let feed = parse_feed(xml).unwrap();
        assert_eq!(feed.description.as_deref(), Some("Only summary"));
        assert_eq!(
            feed.artwork.as_deref(),
            Some("https://itunes.example/b.jpg")
        );
    }

    #[test]
    fn feed_artwork_falls_back_to_rss_image() {
        let xml = r#"<rss><channel><title>S</title>
            <image><url>https://rss.example/a.jpg</url></image>
            </channel></rss>"#;
        let feed = parse_feed(xml).unwrap();
        assert_eq!(feed.artwork.as_deref(), Some("https://rss.example/a.jpg"));
        assert_eq!(feed.website, None);
    }

    #[test]
    fn parses_playable_episodes_newest_first() {
        let feed = parse_feed(FEED).unwrap();
        assert_eq!(episode_titles(&feed), ["Newer: part 2/3 & more", "Older"]);
        assert_eq!(
            feed.episodes[1].audio_url,
            "https://cdn.example.com/older.mp3?x=1"
        );
    }

    #[test]
    fn keeps_every_episode() {
        let items: String = (1..=9)
            .map(|day| {
                format!(
                    "<item><title>E{day}</title><pubDate>0{day} Dec 2025 10:00:00 +0000</pubDate>\
                     <enclosure url=\"https://x/{day}.mp3\"/></item>"
                )
            })
            .collect();
        let xml = format!("<rss><channel><title>S</title>{items}</channel></rss>");
        let feed = parse_feed(&xml).unwrap();
        assert_eq!(feed.episodes.len(), 9);
        assert_eq!(episode_titles(&feed)[0], "E9");
        assert_eq!(episode_titles(&feed)[8], "E1");
    }

    #[test]
    fn episodes_without_a_date_are_kept_and_sorted_last() {
        let xml = r#"<rss><channel><title>S</title>
            <item><title>Undated</title><enclosure url="https://x/u.mp3"/></item>
            <item><title>Dated</title><pubDate>Tue, 02 Dec 2025 10:00:00 GMT</pubDate>
                  <enclosure url="https://x/d.mp3"/></item>
            <item><title>Garbled date</title><pubDate>someday</pubDate>
                  <enclosure url="https://x/g.mp3"/></item>
            </channel></rss>"#;
        let feed = parse_feed(xml).unwrap();
        assert_eq!(episode_titles(&feed), ["Dated", "Undated", "Garbled date"]);
        assert!(feed.episodes[1].published_at.is_none());
        assert!(feed.episodes[2].published_at.is_none());
    }

    #[test]
    fn guid_falls_back_to_enclosure_url() {
        let feed = parse_feed(FEED).unwrap();
        let guids: Vec<_> = feed.episodes.iter().map(|e| e.guid.as_str()).collect();
        assert_eq!(guids, ["https://cdn.example.com/stream", "a"]);
    }

    #[test]
    fn show_notes_prefer_content_encoded_then_description_then_summary() {
        let xml = r#"<rss xmlns:itunes="x" xmlns:content="y"><channel><title>S</title>
            <item><title>A</title><enclosure url="https://x/a.mp3"/>
                  <description>Plain</description>
                  <itunes:summary>Summary</itunes:summary>
                  <content:encoded><![CDATA[<p>Rich</p>]]></content:encoded></item>
            <item><title>B</title><enclosure url="https://x/b.mp3"/>
                  <description>Plain</description>
                  <itunes:summary>Summary</itunes:summary></item>
            <item><title>C</title><enclosure url="https://x/c.mp3"/>
                  <itunes:summary>Summary</itunes:summary></item>
            </channel></rss>"#;
        let feed = parse_feed(xml).unwrap();
        let notes: Vec<_> = feed.episodes.iter().map(|e| e.show_notes.clone()).collect();
        assert_eq!(
            notes,
            [
                Some("<p>Rich</p>".to_string()),
                Some("Plain".to_string()),
                Some("Summary".to_string())
            ]
        );
    }

    #[test]
    fn episode_fields_are_read() {
        let xml = r#"<rss xmlns:itunes="x"><channel><title>S</title>
            <item>
              <title>Ep</title>
              <link>https://show.example/ep1</link>
              <pubDate>Tue, 02 Dec 2025 10:00:00 GMT</pubDate>
              <enclosure url="https://x/ep.mp3"/>
              <itunes:image href="https://x/ep.jpg"/>
              <itunes:duration>1:02:03</itunes:duration>
              <itunes:season>2</itunes:season>
              <itunes:episode>14</itunes:episode>
            </item></channel></rss>"#;
        let episode = parse_feed(xml).unwrap().episodes.remove(0);
        assert_eq!(episode.link.as_deref(), Some("https://show.example/ep1"));
        assert_eq!(episode.artwork.as_deref(), Some("https://x/ep.jpg"));
        assert_eq!(episode.duration_seconds, Some(3723));
        assert_eq!(episode.season, Some(2));
        assert_eq!(episode.episode_number, Some(14));
    }

    #[test]
    fn duration_accepts_seconds_minutes_and_hours() {
        assert_eq!(parse_duration("90"), Some(90));
        assert_eq!(parse_duration("1:30"), Some(90));
        assert_eq!(parse_duration("01:02:03"), Some(3723));
        assert_eq!(parse_duration(" 5:00 "), Some(300));
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("1:xx"), None);
        assert_eq!(parse_duration("1:2:3:4"), None);
        assert_eq!(parse_duration("00:45.5"), Some(46));
        assert_eq!(parse_duration("3600.0"), Some(3600));
        assert_eq!(parse_duration("1:30.25"), Some(90));
        assert_eq!(parse_duration("-5"), None);
        assert_eq!(parse_duration("NaN"), None);
    }

    #[test]
    fn first_wins_depends_on_element_order() {
        // Pins current behaviour: the first `title` in document order wins,
        // whichever namespace it came from, and `atom:link` text is not a website.
        let xml = r#"<rss xmlns:itunes="x" xmlns:atom="y"><channel>
            <itunes:title>Itunes first</itunes:title><title>Plain second</title>
            <atom:link>https://atom.example/</atom:link>
            </channel></rss>"#;
        let feed = parse_feed(xml).unwrap();
        assert_eq!(feed.title, "Itunes first");
        assert_eq!(feed.website.as_deref(), Some("https://atom.example/"));
    }

    #[test]
    fn duplicate_guids_keep_the_newest_item() {
        let xml = r#"<rss><channel><title>S</title>
            <item><title>Old copy</title><guid>same</guid>
                  <pubDate>Mon, 01 Dec 2025 10:00:00 GMT</pubDate>
                  <enclosure url="https://x/old.mp3"/></item>
            <item><title>New copy</title><guid>same</guid>
                  <pubDate>Tue, 02 Dec 2025 10:00:00 GMT</pubDate>
                  <enclosure url="https://x/new.mp3"/></item>
            </channel></rss>"#;
        let feed = parse_feed(xml).unwrap();
        assert_eq!(episode_titles(&feed), ["New copy"]);
    }

    #[test]
    fn categories_are_deduplicated_in_order() {
        let xml = r#"<rss xmlns:itunes="x"><channel><title>S</title>
            <itunes:category text="News"/><category>Tech</category>
            <itunes:category text="News"/></channel></rss>"#;
        assert_eq!(parse_feed(xml).unwrap().categories, ["News", "Tech"]);
    }

    #[test]
    fn rejects_non_rss() {
        assert!(parse_feed("<html><body>nope</body></html>").is_err());
    }
}
