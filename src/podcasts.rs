//! Podcast feeds: RSS parsing, storing a fetched Feed, and the sync engine.
//!
//! A check fetches a Feed and stores its metadata and Episodes. A reconcile
//! makes the Downloaded Episodes match what subscribers Want (see GLOSSARY.md):
//! it downloads Wanted Episodes into the Podcast Library, indexed as Songs, and
//! deletes the files nobody Wants.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Utc};
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use tokio::io::AsyncWriteExt;
use ts_rs::TS;

use crate::api::common::tag_io::{update_tags_as, CoverArtAction};
use crate::api::tags::TagEntry;
use crate::config::PodcastConfig;
use crate::db::repo::podcasts::{
    self, EpisodeUserState, PodcastEpisode, PodcastFeed, PodcastSubscription,
};
use crate::db::repo::scanner;
use crate::db::Database;
use crate::scanner::scan_specific_files;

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
        artwork: clean(channel.itunes_image.or(channel.rss_image)).filter(|url| is_web_url(url)),
        website: clean(channel.website).filter(|url| is_web_url(url)),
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
        artwork: clean(item.itunes_image).filter(|url| is_web_url(url)),
        published_at: item
            .pub_date
            .and_then(|date| DateTime::parse_from_rfc2822(date.trim()).ok()),
        duration_seconds: item.duration.as_deref().and_then(parse_duration),
        season: item.season.and_then(|s| s.trim().parse().ok()),
        episode_number: item.episode.and_then(|e| e.trim().parse().ok()),
        link: clean(item.link),
    })
}

/// The feed URLs an OPML file lists: every `xmlUrl` at any outline depth, in
/// file order, each once. Outlines without one (categories) are skipped.
pub fn parse_opml(xml: &[u8]) -> Result<Vec<String>, String> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_reader(xml);
    let mut urls = Vec::new();
    loop {
        match reader
            .read_event()
            .map_err(|e| format!("Invalid OPML: {e}"))?
        {
            Event::Start(tag) | Event::Empty(tag) if tag.name().as_ref() == "outline" => {
                let attribute = tag
                    .try_get_attribute("xmlUrl")
                    .map_err(|e| format!("Invalid OPML: {e}"))?;
                if let Some(attribute) = attribute {
                    let url = attribute
                        .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .map_err(|e| format!("Invalid OPML: {e}"))?;
                    if let Some(url) = clean(Some(url.into_owned())) {
                        urls.push(url);
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(dedupe(urls))
}

/// An OPML 2.0 file listing `feeds` as subscriptions, the shape `parse_opml` reads.
pub fn write_opml(feeds: &[PodcastFeed]) -> std::io::Result<Vec<u8>> {
    use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
    let mut writer = quick_xml::Writer::new_with_indent(Vec::new(), b' ', 2);
    writer.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;
    let mut opml = BytesStart::new("opml");
    opml.push_attribute(("version", "2.0"));
    writer.write_event(Event::Start(opml))?;
    writer.write_event(Event::Start(BytesStart::new("head")))?;
    writer.write_event(Event::Start(BytesStart::new("title")))?;
    writer.write_event(Event::Text(BytesText::new("Ferrotune podcasts")))?;
    writer.write_event(Event::End(BytesEnd::new("title")))?;
    writer.write_event(Event::End(BytesEnd::new("head")))?;
    writer.write_event(Event::Start(BytesStart::new("body")))?;
    for feed in feeds {
        let title = feed.title.as_deref().unwrap_or(&feed.url);
        let mut outline = BytesStart::new("outline");
        outline.push_attribute(("type", "rss"));
        outline.push_attribute(("text", title));
        outline.push_attribute(("title", title));
        outline.push_attribute(("xmlUrl", feed.url.as_str()));
        if let Some(website) = feed.website.as_deref() {
            outline.push_attribute(("htmlUrl", website));
        }
        writer.write_event(Event::Empty(outline))?;
    }
    writer.write_event(Event::End(BytesEnd::new("body")))?;
    writer.write_event(Event::End(BytesEnd::new("opml")))?;
    Ok(writer.into_inner())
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

/// Bytes read before the file is named: enough for `content_extension`.
const HEAD_BYTES: usize = 64;

/// The extension the content calls for when it clearly differs from the
/// `declared` one, which hosts get wrong; the scanner reads files by extension.
fn content_extension(head: &[u8], declared: &'static str) -> &'static str {
    let contains = |needle: &[u8]| head.windows(needle.len()).any(|window| window == needle);
    if head.get(4..8) == Some(b"ftyp") {
        return if declared == "mp4" { "mp4" } else { "m4a" };
    }
    if head.starts_with(b"fLaC") {
        return "flac";
    }
    if head.starts_with(b"OggS") {
        return if contains(b"OpusHead") {
            "opus"
        } else if contains(b"vorbis") {
            "ogg"
        } else {
            declared
        };
    }
    // MP3 and AAC have no reliable magic, so they only replace a container
    // extension whose own magic is missing.
    if matches!(declared, "mp3" | "aac") {
        return declared;
    }
    match head {
        [b'I', b'D', b'3', ..] => "mp3",
        // A frame sync; the layer bits are 00 for AAC only.
        [0xFF, second, ..] if second & 0xF6 == 0xF0 => "aac",
        [0xFF, second, ..] if second & 0xE0 == 0xE0 && second & 0x06 != 0 => "mp3",
        _ => declared,
    }
}

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        // Per read, not per download: a stalled host fails instead of hanging the
        // download, the feed lock and the poller behind it.
        .read_timeout(Duration::from_secs(60))
        // `get_following_redirects` follows redirects itself, so it can see permanent ones.
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("ferrotune/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("static reqwest client config")
}

const MAX_REDIRECTS: usize = 10;

/// Whether a redirect hop counts as a permanent move. A downgrade from https to
/// http is followed but not treated as one.
fn hop_is_permanent(permanent: bool, from: &reqwest::Url, to: &reqwest::Url) -> bool {
    permanent && !(from.scheme() == "https" && to.scheme() == "http")
}

/// GETs `url`, following redirects by hand. Returns the final response and,
/// when the last redirect was permanent, the URL it went to.
async fn get_following_redirects(
    http: &reqwest::Client,
    url: &str,
) -> Result<(reqwest::Response, Option<String>), String> {
    let mut current = reqwest::Url::parse(url).map_err(|e| format!("Invalid URL {url}: {e}"))?;
    let mut moved_to = None;
    // Still true while every hop so far was a permanent redirect.
    let mut all_permanent = true;
    for _ in 0..MAX_REDIRECTS {
        let response = http
            .get(current.clone())
            .send()
            .await
            .map_err(|e| format!("Request to {current} failed: {e}"))?;
        let status = response.status();
        if !status.is_redirection() {
            return Ok((response, moved_to));
        }
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| format!("Redirect from {current} has no Location"))?;
        let next = current
            .join(location)
            .map_err(|e| format!("Bad redirect target {location}: {e}"))?;
        let permanent = matches!(
            status,
            reqwest::StatusCode::MOVED_PERMANENTLY | reqwest::StatusCode::PERMANENT_REDIRECT
        );
        all_permanent &= hop_is_permanent(permanent, &current, &next);
        // Only a chain made entirely of permanent hops counts as a move.
        moved_to = all_permanent.then(|| next.to_string());
        current = next;
    }
    Err(format!("More than {MAX_REDIRECTS} redirects from {url}"))
}

/// Largest feed body read; a bigger response is an error, not a truncated parse.
const MAX_FEED_BYTES: usize = 20 * 1024 * 1024;

/// Fetches and parses a feed. The second value is the URL a permanent redirect
/// moved it to, if it did.
// shortcut: any podcast user can make the server GET arbitrary URLs incl. LAN; reject non-global IPs if untrusted users get access
pub async fn fetch_feed(
    http: &reqwest::Client,
    url: &str,
) -> Result<(Feed, Option<String>), String> {
    tokio::time::timeout(Duration::from_secs(60), async {
        let (response, moved_to) = get_following_redirects(http, url).await?;
        let mut response = response
            .error_for_status()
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
        Ok((parse_feed(&String::from_utf8_lossy(&body))?, moved_to))
    })
    .await
    .map_err(|_| "Timed out fetching feed".to_string())?
}

/// One check or reconcile per Feed at a time, so an Episode is never
/// downloaded twice. Keyed by feed id; a feed merged away keeps its entry.
static FEED_LOCKS: LazyLock<Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Default::default);

fn feed_lock(feed_id: i64) -> Arc<tokio::sync::Mutex<()>> {
    FEED_LOCKS
        .lock()
        .expect("feed lock map")
        .entry(feed_id)
        .or_default()
        .clone()
}

pub async fn lock_feed(feed_id: i64) -> tokio::sync::OwnedMutexGuard<()> {
    feed_lock(feed_id).lock_owned().await
}

/// `None` when the Feed is busy; a merge then defers rather than waits.
fn try_lock_feed(feed_id: i64) -> Option<tokio::sync::OwnedMutexGuard<()>> {
    feed_lock(feed_id).try_lock_owned().ok()
}

/// One download per Episode at a time. A fetch takes only this lock, not the feed
/// lock, so it need not wait for the Feed's other downloads. An entry goes with
/// its last holder.
static EPISODE_LOCKS: LazyLock<Mutex<HashMap<i64, std::sync::Weak<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Default::default);

async fn lock_episode(episode_id: i64) -> tokio::sync::OwnedMutexGuard<()> {
    let lock = {
        let mut locks = EPISODE_LOCKS.lock().expect("episode lock map");
        locks.retain(|_, lock| lock.strong_count() > 0);
        match locks.get(&episode_id).and_then(std::sync::Weak::upgrade) {
            Some(lock) => lock,
            None => {
                let lock = Arc::new(tokio::sync::Mutex::new(()));
                locks.insert(episode_id, Arc::downgrade(&lock));
                lock
            }
        }
    };
    lock.lock_owned().await
}

fn is_web_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// What a Show Link points at.
#[derive(Debug, PartialEq)]
enum ShowLink {
    /// An RSS URL, used as it is.
    Rss(String),
    /// An Apple Podcasts show id, looked up for its feed URL.
    Apple(String),
    /// A Yle Areena series id, such as `1-3821595`.
    Yle(String),
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Recognises the three Show Link shapes. Apple and Yle pages are matched by
/// host, and their show id by its path segment, so extra segments and query
/// parameters (such as an episode `?i=`) do not matter.
fn parse_show_link(input: &str) -> Result<ShowLink, String> {
    let input = input.trim();
    let url =
        reqwest::Url::parse(input).map_err(|_| "Show link must be a web address".to_string())?;
    // Parsed first, so the scheme is judged after normalising case (`HTTPS://`).
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Show link must be http(s)".to_string());
    }
    let segments: Vec<&str> = url
        .path_segments()
        .map(|segments| segments.collect())
        .unwrap_or_default();
    match url.host_str() {
        Some("podcasts.apple.com" | "itunes.apple.com") => segments
            .iter()
            .rev()
            .find_map(|segment| segment.strip_prefix("id").filter(|id| is_digits(id)))
            .map(|id| ShowLink::Apple(id.to_string()))
            .ok_or_else(|| "Apple Podcasts link must name a show".to_string()),
        Some("areena.yle.fi") => segments
            .iter()
            .rev()
            .find(|segment| segment.strip_prefix("1-").is_some_and(is_digits))
            .map(|segment| ShowLink::Yle(segment.to_string()))
            .ok_or_else(|| "Yle Areena link must name a podcast series".to_string()),
        _ => Ok(ShowLink::Rss(input.to_string())),
    }
}

#[derive(Debug, Deserialize)]
struct ItunesResults {
    #[serde(default)]
    results: Vec<ItunesShow>,
}

/// One show from the iTunes Lookup or Search API.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItunesShow {
    collection_name: Option<String>,
    track_name: Option<String>,
    artist_name: Option<String>,
    feed_url: Option<String>,
    artwork_url600: Option<String>,
    artwork_url100: Option<String>,
}

/// A user's Podcast Index API key and secret. Both are needed to sign requests.
#[derive(Clone)]
pub struct PodcastIndexCredentials {
    pub key: String,
    pub secret: String,
}

impl std::fmt::Debug for PodcastIndexCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PodcastIndexCredentials")
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Deserialize)]
struct PodcastIndexFeeds {
    #[serde(default)]
    feeds: Vec<PodcastIndexFeed>,
}

#[derive(Debug, Deserialize)]
struct PodcastIndexFeed {
    title: Option<String>,
    url: Option<String>,
    author: Option<String>,
    description: Option<String>,
    image: Option<String>,
    artwork: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PodcastIndexPeople {
    #[serde(default)]
    items: Vec<PodcastIndexPersonItem>,
}

#[derive(Debug, Deserialize)]
struct PodcastIndexPersonItem {
    title: Option<String>,
    #[serde(rename = "feedTitle")]
    feed_title: Option<String>,
    #[serde(rename = "feedUrl")]
    feed_url: Option<String>,
    #[serde(rename = "datePublished")]
    published: Option<i64>,
    image: Option<String>,
    #[serde(rename = "feedImage")]
    feed_image: Option<String>,
}

/// A show in the Podcast Directory, to pick a Show Link from.
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct DirectoryShow {
    pub title: String,
    pub author: Option<String>,
    pub artwork_url: Option<String>,
    pub feed_url: String,
    pub description: Option<String>,
}

/// An episode from Podcast Index's person search.
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct PersonEpisode {
    pub episode_title: String,
    pub feed_title: String,
    pub feed_url: String,
    #[ts(type = "string | null")]
    pub published: Option<DateTime<Utc>>,
    pub artwork_url: Option<String>,
}

/// The feed URL a Show Link stands for. Apple's lookup gives it, and Yle's
/// series feed is built from the id.
pub async fn resolve_show_link(
    http: &reqwest::Client,
    config: &PodcastConfig,
    input: &str,
) -> Result<String, String> {
    match parse_show_link(input)? {
        ShowLink::Rss(url) => Ok(url),
        ShowLink::Apple(id) => {
            let lookup: ItunesResults = get_json(
                http,
                &format!("{}/lookup", config.itunes_base_url),
                &[("id", id.as_str()), ("entity", "podcast")],
                &[],
            )
            .await?;
            lookup
                .results
                .into_iter()
                .find_map(|show| clean(show.feed_url))
                .ok_or_else(|| {
                    "Apple Podcasts doesn't share this show's feed; paste its RSS link instead"
                        .to_string()
                })
        }
        // Verified live: feeds.yle.fi/areena/v1/series/1-3821595.rss returns RSS,
        // while the same id without the `1-` prefix returns 404.
        ShowLink::Yle(id) => {
            let feed_url = format!(
                "{}/areena/v1/series/{id}.rss?lang=fi&downloadable=true",
                config.yle_feeds_base_url
            );
            // Only the status is needed: a series id that is not a series 404s here.
            let status = http
                .get(&feed_url)
                .timeout(Duration::from_secs(15))
                .send()
                .await
                .map_err(|e| format!("Request to {feed_url} failed: {e}"))?
                .status();
            if status == reqwest::StatusCode::NOT_FOUND {
                return Err(
                    "That Yle Areena link isn't a podcast series (episode links aren't supported); open the series page and paste its link"
                        .to_string(),
                );
            }
            Ok(feed_url)
        }
    }
}

/// The headers Podcast Index expects: the key, the unix time, and the SHA-1
/// hex of key, secret and time concatenated.
pub fn podcast_index_headers(
    key: &str,
    secret: &str,
    unix_time: u64,
) -> [(&'static str, String); 3] {
    let digest = Sha1::digest(format!("{key}{secret}{unix_time}"));
    let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    [
        ("X-Auth-Key", key.to_string()),
        ("X-Auth-Date", unix_time.to_string()),
        ("Authorization", hash),
    ]
}

async fn get_json<T: serde::de::DeserializeOwned>(
    http: &reqwest::Client,
    url: &str,
    query: &[(&str, &str)],
    headers: &[(&str, String)],
) -> Result<T, String> {
    let mut request = http.get(url).query(query).timeout(Duration::from_secs(15));
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    let failed = |e: reqwest::Error| format!("Request to {url} failed: {e}");
    request
        .send()
        .await
        .map_err(failed)?
        .error_for_status()
        .map_err(failed)?
        .json()
        .await
        .map_err(|e| format!("Bad response from {url}: {e}"))
}

async fn podcast_index_get<T: serde::de::DeserializeOwned>(
    http: &reqwest::Client,
    config: &PodcastConfig,
    credentials: &PodcastIndexCredentials,
    path: &str,
    term: &str,
) -> Result<T, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    let headers = podcast_index_headers(&credentials.key, &credentials.secret, now);
    get_json(
        http,
        &format!("{}/api/1.0/{path}", config.podcast_index_base_url),
        &[("q", term)],
        &headers,
    )
    .await
}

/// Shows matching `term`: Podcast Index with the caller's credentials when they
/// have both, else the iTunes Search API. Results without a feed URL are dropped.
pub async fn search_directory(
    http: &reqwest::Client,
    config: &PodcastConfig,
    credentials: Option<&PodcastIndexCredentials>,
    term: &str,
) -> Result<Vec<DirectoryShow>, String> {
    let shows = if let Some(credentials) = credentials {
        let found: PodcastIndexFeeds =
            podcast_index_get(http, config, credentials, "search/byterm", term).await?;
        found
            .feeds
            .into_iter()
            .filter_map(|feed| {
                Some(DirectoryShow {
                    title: clean(feed.title).unwrap_or_default(),
                    author: clean(feed.author),
                    artwork_url: clean(feed.artwork).or(clean(feed.image)),
                    feed_url: clean(feed.url)?,
                    description: clean(feed.description),
                })
            })
            .collect()
    } else {
        let found: ItunesResults = get_json(
            http,
            &format!("{}/search", config.itunes_base_url),
            &[("media", "podcast"), ("term", term)],
            &[],
        )
        .await?;
        found
            .results
            .into_iter()
            .filter_map(|show| {
                Some(DirectoryShow {
                    title: clean(show.collection_name.or(show.track_name)).unwrap_or_default(),
                    author: clean(show.artist_name),
                    artwork_url: clean(show.artwork_url600).or(clean(show.artwork_url100)),
                    feed_url: clean(show.feed_url)?,
                    description: None,
                })
            })
            .collect()
    };
    Ok(shows)
}

/// Episodes whose guests or hosts match `term`, from Podcast Index.
pub async fn search_people(
    http: &reqwest::Client,
    config: &PodcastConfig,
    credentials: &PodcastIndexCredentials,
    term: &str,
) -> Result<Vec<PersonEpisode>, String> {
    let found: PodcastIndexPeople =
        podcast_index_get(http, config, credentials, "search/byperson", term).await?;
    Ok(found
        .items
        .into_iter()
        .filter_map(|item| {
            Some(PersonEpisode {
                episode_title: clean(item.title).unwrap_or_default(),
                feed_title: clean(item.feed_title).unwrap_or_default(),
                feed_url: clean(item.feed_url)?,
                published: item
                    .published
                    .and_then(|secs| DateTime::from_timestamp(secs, 0)),
                // Podcast Index sends "" rather than null, so empty values fall through.
                artwork_url: clean(item.image).or(clean(item.feed_image)),
            })
        })
        .collect())
}

/// Adds a Feed for a new subscription: fetches `url` and stores what it
/// publishes under the Feed it belongs to, following a move.
pub async fn add_feed(
    database: &Database,
    http: &reqwest::Client,
    url: &str,
) -> Result<PodcastFeed, String> {
    let (parsed, moved_to) = fetch_feed(http, url).await?;
    let (parsed, target) = resolve_target(http, url, parsed, moved_to).await?;
    store_fetched(database, None, &parsed, &target).await
}

/// Subscribes `user_id` to a Feed that is already stored, and makes its
/// Episodes Wanted. Downloads nothing. `None` when the user already has a
/// Subscription to it, which is left as it is.
pub async fn subscribe_feed(
    database: &Database,
    feed: &PodcastFeed,
    user_id: i64,
    retention: &str,
    rolling_count: Option<i64>,
    backlog_count: Option<i64>,
    labels: &[String],
) -> crate::error::Result<Option<PodcastSubscription>> {
    if podcasts::find_subscription(database, user_id, feed.id)
        .await?
        .is_some()
    {
        return Ok(None);
    }
    podcasts::record_check(database, feed.id, None).await?;
    let subscription = podcasts::create_subscription(
        database,
        user_id,
        feed.id,
        retention,
        rolling_count,
        backlog_count,
        labels,
    )
    .await?;
    // Wanted rows first, so the caller can stream its Song at once; the download follows.
    refresh_wanted(database, feed.id).await?;
    Ok(Some(subscription))
}

/// Fetches a known Feed and stores its metadata and Episodes, following a
/// move. Downloads nothing. Returns the Feed the content ended up in.
pub async fn check_feed(
    database: &Database,
    http: &reqwest::Client,
    feed_id: i64,
) -> Result<PodcastFeed, String> {
    let _guard = lock_feed(feed_id).await;
    let feed = podcasts::find_feed_by_id(database, feed_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("Feed no longer exists")?;
    let (parsed, moved_to) = fetch_feed(http, &feed.url).await?;
    let (parsed, target) = resolve_target(http, &feed.url, parsed, moved_to).await?;
    store_fetched(database, Some(&feed), &parsed, &target).await
}

/// Where fetched content belongs. A permanent redirect moved the feed, and its
/// content came from the new URL. A `itunes:new-feed-url` is fetched itself,
/// so content is never stored under a URL it was not fetched from. A new URL
/// that fails to fetch fails the check, leaving the feed where it was.
async fn resolve_target(
    http: &reqwest::Client,
    requested: &str,
    parsed: Feed,
    moved_to: Option<String>,
) -> Result<(Feed, String), String> {
    let fetched_url = moved_to.unwrap_or_else(|| requested.to_string());
    let new_url = parsed.new_feed_url.clone().filter(|url| {
        *url != fetched_url
            && is_web_url(url)
            && !(fetched_url.starts_with("https://") && url.starts_with("http://"))
    });
    let Some(new_url) = new_url else {
        return Ok((parsed, fetched_url));
    };
    let (feed, moved_again) = fetch_feed(http, &new_url)
        .await
        .map_err(|e| format!("new feed URL {new_url} failed: {e}"))?;
    Ok((feed, moved_again.unwrap_or(new_url)))
}

/// Stores fetched content under the Feed at `target`. When `target` is another
/// Feed, `current` is merged into it; when it is a new URL, `current` is renamed.
async fn store_fetched(
    database: &Database,
    current: Option<&PodcastFeed>,
    parsed: &Feed,
    target: &str,
) -> Result<PodcastFeed, String> {
    let existing = podcasts::find_feed_by_url(database, target)
        .await
        .map_err(|e| e.to_string())?;
    match (current, existing) {
        (Some(current), Some(other)) if current.id != other.id => {
            // Both feeds' episodes are touched, so the surviving feed must be idle too.
            let _survivor = try_lock_feed(other.id).ok_or("merge deferred, retry next check")?;
            let orphaned = podcasts::merge_feed(database, current.id, other.id)
                .await
                .map_err(|e| e.to_string())?;
            for song_id in orphaned {
                // The merged feed is stored either way; a stray file is only logged.
                if let Err(error) = remove_song(database, &song_id, None).await {
                    tracing::warn!("Failed to remove duplicate podcast song {song_id}: {error}");
                }
            }
        }
        (Some(current), None) => podcasts::rename_feed(database, current.id, target)
            .await
            .map_err(|e| e.to_string())?,
        _ => {}
    }
    let stored = podcasts::upsert_feed_metadata(database, target, parsed)
        .await
        .map_err(|e| e.to_string())?;
    podcasts::upsert_episodes(database, stored.id, &parsed.episodes)
        .await
        .map_err(|e| e.to_string())?;
    Ok(stored)
}

/// Makes the Downloaded Episodes of a Feed match what its subscribers Want:
/// downloads the Wanted Episodes that have no Song, and deletes the files of
/// Songs nobody Wants. One failure does not stop the others; the first error
/// is returned.
pub async fn reconcile_feed(
    database: &Database,
    http: &reqwest::Client,
    feed_id: i64,
) -> Result<(), String> {
    let _guard = lock_feed(feed_id).await;
    let Some(feed) = podcasts::find_feed_by_id(database, feed_id)
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(());
    };
    let episodes = podcasts::list_episodes(database, feed_id)
        .await
        .map_err(|e| e.to_string())?;
    let wanted: HashSet<i64> = refresh_wanted(database, feed_id)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(_, episode_id)| episode_id)
        .collect();

    let downloads: Vec<&PodcastEpisode> = episodes
        .iter()
        .filter(|e| e.song_id.is_none() && wanted.contains(&e.id))
        .collect();
    let removals: Vec<&PodcastEpisode> = episodes
        .iter()
        .filter(|e| e.song_id.is_some() && !wanted.contains(&e.id))
        .collect();
    if downloads.is_empty() && removals.is_empty() {
        return Ok(());
    }

    let folder = library_folder(database).await?;

    let mut first_error = None;
    for episode in removals {
        let Some(song_id) = episode.song_id.as_deref() else {
            continue;
        };
        if let Err(error) = remove_song(database, song_id, Some(episode.id)).await {
            tracing::warn!(
                "Failed to remove podcast episode {}: {error}",
                episode.title
            );
            first_error.get_or_insert(error);
        }
    }
    for episode in downloads {
        if let Err(error) = download_if_missing(database, http, &folder, &feed, episode.id).await {
            tracing::warn!(
                "Podcast episode {} (id {}) failed: {}",
                episode.title,
                episode.id,
                redact_urls(&error)
            );
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

async fn library_folder(database: &Database) -> Result<crate::db::models::MusicFolder, String> {
    let folder_id = crate::api::server_config::podcast_library_folder(database)
        .await
        .ok_or("The Podcast Library isn't chosen")?;
    scanner::get_enabled_music_folder(database, folder_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "The Podcast Library folder is missing".to_string())
}

/// Downloads one Episode now, ahead of whatever else its Feed is downloading.
/// The caller must have made it Wanted first, or the next reconcile deletes it.
pub async fn fetch_now(database: &Database, episode_id: i64) -> Result<(), String> {
    let episode = podcasts::find_episode_by_id(database, episode_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("The Episode is gone")?;
    let feed = podcasts::find_feed_by_id(database, episode.feed_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("The Feed is gone")?;
    let folder = library_folder(database).await?;
    download_if_missing(database, &http_client(), &folder, &feed, episode_id).await
}

/// Downloads the Episode unless someone else has since: a fetch and a reconcile
/// can both be after it.
async fn download_if_missing(
    database: &Database,
    http: &reqwest::Client,
    folder: &crate::db::models::MusicFolder,
    feed: &PodcastFeed,
    episode_id: i64,
) -> Result<(), String> {
    let _guard = lock_episode(episode_id).await;
    match podcasts::find_episode_by_id(database, episode_id)
        .await
        .map_err(|e| e.to_string())?
    {
        Some(episode) if episode.song_id.is_none() => {
            download_episode(database, http, folder, feed, &episode).await
        }
        _ => Ok(()),
    }
}

/// Stores which Episodes each subscriber of the Feed Wants, and returns the
/// (user id, episode id) pairs. Takes no feed lock, so requests can call it
/// and see their own change at once, even while a download holds the lock.
pub async fn refresh_wanted(
    database: &Database,
    feed_id: i64,
) -> crate::error::Result<HashSet<(i64, i64)>> {
    let episodes = podcasts::list_episodes(database, feed_id).await?;
    let subscriptions = podcasts::list_subscriptions_for_feed(database, feed_id).await?;
    let states = podcasts::list_user_states_for_feed(database, feed_id).await?;
    let wanted = wanted_by_user(&episodes, &subscriptions, &states);
    let pairs: Vec<(i64, i64)> = wanted.iter().copied().collect();
    podcasts::replace_wanted(database, feed_id, &pairs).await?;
    Ok(wanted)
}

/// Downloads one Episode into `<library>/<show>/<date> <title>.<ext>`, tags it
/// from the Feed, indexes it and points the Episode at its Song.
async fn download_episode(
    database: &Database,
    http: &reqwest::Client,
    folder: &crate::db::models::MusicFolder,
    feed: &PodcastFeed,
    episode: &PodcastEpisode,
) -> Result<(), String> {
    let show = feed
        .title
        .clone()
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| "Podcast".to_string());
    let show_dir = Path::new(&folder.path).join(safe_file_name(&show));
    tokio::fs::create_dir_all(&show_dir)
        .await
        .map_err(|e| format!("Failed to create {}: {e}", show_dir.display()))?;
    let date = episode.published_at.unwrap_or(episode.first_seen_at);
    let stem = format!(
        "{} {}",
        date.format("%Y-%m-%d"),
        safe_file_name(&episode.title)
    );

    let (response, _) = get_following_redirects(http, &episode.audio_url).await?;
    let mut response = response
        .error_for_status()
        .map_err(|e| format!("Download failed: {e}"))?;
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_string()
        });
    let ext = audio_extension(&episode.audio_url, mime.as_deref())
        .ok_or_else(|| format!("Unsupported audio for {}", episode.audio_url))?;
    let mut head = Vec::new();
    while head.len() < HEAD_BYTES {
        let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| format!("Download failed: {e}"))?
        else {
            break;
        };
        head.extend_from_slice(&chunk);
    }
    let ext = content_extension(&head[..head.len().min(HEAD_BYTES)], ext);

    let (path, partial, mut file) = create_unused_file(&show_dir, &stem, ext).await?;
    let mut indexed = false;
    let result = async {
        file.write_all(&head)
            .await
            .map_err(|e| format!("Failed to write {}: {e}", partial.display()))?;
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

        let mut tags = vec![
            TagEntry::new("TITLE", episode.title.clone()),
            TagEntry::new("ALBUM", show.clone()),
            TagEntry::new("ALBUMARTIST", show.clone()),
            TagEntry::new(
                "ARTIST",
                feed.author.clone().unwrap_or_else(|| show.clone()),
            ),
            TagEntry::new("GENRE", "Podcast"),
        ];
        if let Some(published) = episode.published_at {
            tags.push(TagEntry::new(
                "DATE",
                published.format("%Y-%m-%d").to_string(),
            ));
        }
        let tag_path = partial.clone();
        let tagged = tokio::task::spawn_blocking(move || {
            update_tags_as(&tag_path, ext, &tags, &[], CoverArtAction::Keep)
        })
        .await
        .map_err(|e| e.to_string())?;
        if let Err(error) = tagged {
            // Tags are a nicety, and a failed write leaves the file as it was: keep the episode.
            tracing::warn!("Keeping podcast episode {} untagged: {error}", episode.id);
        }

        tokio::fs::rename(&partial, &path)
            .await
            .map_err(|e| format!("Failed to move episode into place: {e}"))?;
        scan_specific_files(database, folder.id, vec![path.clone()])
            .await
            .map_err(|e| format!("Failed to index episode: {e}"))?;
        indexed = true;
        let relative = path
            .strip_prefix(&folder.path)
            .unwrap_or(&path)
            .to_string_lossy()
            .to_string();
        let song_id = scanner::find_song_id_by_path(database.conn(), &relative, folder.id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Indexed song for {relative} not found"))?;
        podcasts::set_episode_song(database, episode.id, Some(&song_id))
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&partial).await;
        if let Err(error) = tokio::fs::remove_file(&path).await {
            if indexed {
                tracing::warn!(
                    "Failed to remove {} after a failed download: {error}",
                    path.display()
                );
            }
        }
        if indexed {
            // Rescanning the now-missing file drops the Song row, so no Episode-less Song stays visible.
            let _ = scan_specific_files(database, folder.id, vec![path.clone()]).await;
        }
    }
    result
}

/// Reserves `<dir>/<stem>.<ext>` (or `<stem> (n).<ext>`) by creating its
/// `.part` file exclusively, so two downloads never pick the same name.
/// Returns the final path, the partial path and the open partial file.
async fn create_unused_file(
    dir: &Path,
    stem: &str,
    ext: &str,
) -> Result<(PathBuf, PathBuf, tokio::fs::File), String> {
    for n in 1..=1000 {
        let name = if n == 1 {
            stem.to_string()
        } else {
            format!("{stem} ({n})")
        };
        let path = dir.join(format!("{name}.{ext}"));
        if path.exists() {
            continue;
        }
        let partial = dir.join(format!("{name}.{ext}.part"));
        match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
            .await
        {
            Ok(file) => return Ok((path, partial, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("Failed to create {}: {error}", partial.display())),
        }
    }
    Err(format!("No free file name for {stem}.{ext}"))
}

/// Deletes a Song's file and rescans the folder, which drops the Song row. With
/// `episode`, that Episode's `song_id` is cleared as soon as the file is gone, so
/// a failed rescan cannot leave it pointing at a missing file and a later fetch
/// downloads it again.
async fn remove_song(
    database: &Database,
    song_id: &str,
    episode: Option<i64>,
) -> Result<(), String> {
    let Some((relative, Some(folder_id))) = podcasts::find_song_location(database, song_id)
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(());
    };
    let folder_path = scanner::get_music_folder_path(database.conn(), folder_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or("Music folder of the podcast song is missing")?;
    let path = Path::new(&folder_path).join(&relative);
    match tokio::fs::remove_file(&path).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Failed to delete {}: {error}", path.display())),
    }
    if let Some(episode_id) = episode {
        podcasts::set_episode_song(database, episode_id, None)
            .await
            .map_err(|e| e.to_string())?;
    }
    scan_specific_files(database, folder_id, vec![path])
        .await
        .map_err(|e| format!("Failed to remove {relative} from the library: {e}"))
}

/// Reduces every http(s) URL in `text` to `scheme://host[:port]`. Feed and
/// enclosure URLs carry tokens in their paths and queries, so no error text
/// that is stored or logged keeps them.
pub fn redact_urls(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = ["http://", "https://"]
        .iter()
        .filter_map(|scheme| rest.find(scheme))
        .min()
    {
        out.push_str(&rest[..start]);
        let end = rest[start..]
            .find(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '"' | '\'' | '<' | '>'))
            .map_or(rest.len(), |offset| start + offset);
        let url = &rest[start..end];
        let scheme_len = if url.starts_with("https://") { 8 } else { 7 };
        let after_scheme = &url[scheme_len..];
        let authority = &after_scheme[..after_scheme
            .find(['/', '?', '#', ')'])
            .unwrap_or(after_scheme.len())];
        // Drops any `user:password@` in front of the host.
        let host = authority.rsplit('@').next().unwrap_or(authority);
        out.push_str(&url[..scheme_len]);
        out.push_str(host);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Records a check's outcome on the Feed: the time, and the first error.
async fn record_outcome(database: &Database, feed_id: i64, outcome: Result<(), String>) {
    let error = outcome.err().map(|error| redact_urls(&error));
    if let Err(db_error) = podcasts::record_check(database, feed_id, error.as_deref()).await {
        tracing::warn!("Failed to record podcast check for feed {feed_id}: {db_error}");
    }
}

/// Checks a Feed, then reconciles it even when the check failed (a subscriber
/// may have left). Records the outcome. Returns the Feed the subscriptions
/// ended up on, which differs from `feed_id` after a merge.
pub async fn sync_and_record(database: &Database, http: &reqwest::Client, feed_id: i64) -> i64 {
    let (id, checked) = match check_feed(database, http, feed_id).await {
        Ok(feed) => (feed.id, Ok(())),
        Err(error) => (feed_id, Err(error)),
    };
    let reconciled = reconcile_feed(database, http, id).await;
    record_outcome(database, id, checked.and(reconciled)).await;
    id
}

/// Reconciles a Feed in the background after its subscriptions changed. Only a
/// failure is recorded: the check time and the last check's outcome stay.
pub fn spawn_reconcile(database: Database, feed_id: i64) {
    tokio::spawn(async move {
        let http = http_client();
        if let Err(error) = reconcile_feed(&database, &http, feed_id).await {
            let error = redact_urls(&error);
            if let Err(db_error) = podcasts::record_error(&database, feed_id, &error).await {
                tracing::warn!("Failed to record podcast error for feed {feed_id}: {db_error}");
            }
        }
    });
}

async fn sync_all(database: &Database, http: &reqwest::Client) {
    let feed_ids = match podcasts::list_checked_feed_ids(database).await {
        Ok(ids) => ids,
        Err(error) => {
            tracing::warn!("Failed to list podcast feeds: {error}");
            return;
        }
    };
    for feed_id in feed_ids {
        sync_and_record(database, http, feed_id).await;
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

/// Longest name kept, in bytes: leaves room in a 255-byte file name for the date and extension.
const MAX_NAME_BYTES: usize = 180;

/// Makes a feed-controlled name safe as a single path component.
pub fn safe_file_name(name: &str) -> String {
    let mut cleaned = String::new();
    for c in name.chars().map(|c| match c {
        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
        c if c.is_control() => '_',
        c => c,
    }) {
        if cleaned.len() + c.len_utf8() > MAX_NAME_BYTES {
            break;
        }
        cleaned.push(c);
    }
    let trimmed = cleaned.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        "Untitled".to_string()
    } else {
        trimmed.to_string()
    }
}

/// When an Episode counts as new: its publish date, else when it was first seen.
pub fn order_key(episode: &PodcastEpisode) -> DateTime<FixedOffset> {
    episode.published_at.unwrap_or(episode.first_seen_at)
}

/// The Episodes a Subscription's Retention keeps, given them newest first.
fn retained_episode_ids(
    newest_first: &[&PodcastEpisode],
    subscription: &PodcastSubscription,
) -> HashSet<i64> {
    // Eligible: everything published since subscribing, plus the newest Backlog of the rest.
    let (after, before): (Vec<&PodcastEpisode>, Vec<&PodcastEpisode>) = newest_first
        .iter()
        .copied()
        .partition(|e| order_key(e) >= subscription.subscribed_at);
    let backlog = subscription
        .backlog_count
        .map_or(before.len(), |n| n.max(0) as usize);
    let eligible = after
        .into_iter()
        .chain(before.into_iter().take(backlog))
        .map(|e| e.id);
    if subscription.retention == "rolling" {
        let count = subscription.rolling_count.unwrap_or(0).max(0) as usize;
        return eligible.take(count).collect();
    }
    eligible.collect()
}

/// The Episodes some subscriber Wants kept (GLOSSARY.md "Wanted").
pub fn wanted_episode_ids(
    episodes: &[PodcastEpisode],
    subscriptions: &[PodcastSubscription],
    states: &[EpisodeUserState],
) -> HashSet<i64> {
    wanted_by_user(episodes, subscriptions, states)
        .into_iter()
        .map(|(_, episode_id)| episode_id)
        .collect()
}

/// The (user id, episode id) pairs that are Wanted (GLOSSARY.md "Wanted"). For
/// each Subscription, Paused ones included: an Episode is Wanted unless Discarded,
/// and it is within the Retention, Started or fetched by that user. A paused
/// Subscription's Retention only sees Episodes first seen before it was paused,
/// so it keeps its old ones and wants nothing newer.
pub fn wanted_by_user(
    episodes: &[PodcastEpisode],
    subscriptions: &[PodcastSubscription],
    states: &[EpisodeUserState],
) -> HashSet<(i64, i64)> {
    let state_by_key: HashMap<(i64, i64), &EpisodeUserState> = states
        .iter()
        .map(|state| ((state.user_id, state.episode_id), state))
        .collect();
    let mut newest_first: Vec<&PodcastEpisode> = episodes.iter().collect();
    newest_first.sort_by_key(|e| Reverse((order_key(e), e.id)));

    let mut wanted = HashSet::new();
    for subscription in subscriptions {
        // A paused Subscription without a stamp (none is written) sees every Episode.
        let visible: Vec<&PodcastEpisode> = match (subscription.paused, subscription.paused_at) {
            (true, Some(paused_at)) => newest_first
                .iter()
                .copied()
                .filter(|e| e.first_seen_at <= paused_at)
                .collect(),
            _ => newest_first.clone(),
        };
        let retained = retained_episode_ids(&visible, subscription);
        for episode in episodes {
            let state = state_by_key.get(&(subscription.user_id, episode.id));
            if state.is_some_and(|s| s.discarded) {
                continue;
            }
            let started = state.is_some_and(|s| !s.played && s.position_ms.unwrap_or(0) > 0);
            let fetched = state.is_some_and(|s| s.fetched);
            let kept = retained.contains(&episode.id);
            if kept || started || fetched {
                wanted.insert((subscription.user_id, episode.id));
            }
        }
    }
    wanted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_links_and_artwork_are_kept_only_when_http_or_https() {
        let feed = |website: &str, image: &str| {
            format!(
                r#"<?xml version="1.0"?><rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel>
                <title>Show</title><link>{website}</link><itunes:image href="{image}"/>
                <item><title>E</title><enclosure url="https://f.example/e.mp3" type="audio/mpeg"/>
                <itunes:image href="{image}"/></item></channel></rss>"#
            )
        };
        let parsed =
            parse_feed(&feed("javascript:alert(1)", "data:image/png;base64,AAAA")).unwrap();
        assert_eq!(parsed.website, None);
        assert_eq!(parsed.artwork, None);
        assert_eq!(parsed.episodes[0].artwork, None);

        let parsed =
            parse_feed(&feed("https://show.example/", "https://img.example/a.jpg")).unwrap();
        assert_eq!(parsed.website.as_deref(), Some("https://show.example/"));
        assert_eq!(parsed.artwork.as_deref(), Some("https://img.example/a.jpg"));
        assert_eq!(
            parsed.episodes[0].artwork.as_deref(),
            Some("https://img.example/a.jpg")
        );
    }

    #[test]
    fn opml_urls_come_from_outlines_at_any_depth_once_each() {
        let flat = br#"<?xml version="1.0"?><opml version="2.0"><body>
            <outline type="rss" text="A" xmlUrl="https://a.example/feed.xml"/>
            <outline type="rss" text="B" xmlUrl="https://b.example/feed.xml"></outline>
            <outline type="rss" text="A again" xmlUrl="https://a.example/feed.xml"/>
        </body></opml>"#;
        assert_eq!(
            parse_opml(flat).unwrap(),
            ["https://a.example/feed.xml", "https://b.example/feed.xml"]
        );

        let nested = br#"<opml version="2.0"><body>
            <outline text="News">
                <outline text="Deep"><outline type="rss" xmlUrl="https://c.example/feed.xml"/></outline>
            </outline>
            <outline text="Just a category"/>
        </body></opml>"#;
        assert_eq!(parse_opml(nested).unwrap(), ["https://c.example/feed.xml"]);
    }

    #[test]
    fn opml_urls_are_unescaped_and_malformed_files_are_refused() {
        let escaped = br#"<opml><body><outline xmlUrl="https://d.example/feed.xml?a=1&amp;b=2"/></body></opml>"#;
        assert_eq!(
            parse_opml(escaped).unwrap(),
            ["https://d.example/feed.xml?a=1&b=2"]
        );
        assert!(parse_opml(b"<opml><body></opml>").is_err());
    }

    #[test]
    fn opml_export_escapes_titles_and_reads_back_its_urls() {
        let feed = |title: &str, url: &str| PodcastFeed {
            id: 1,
            url: url.to_string(),
            title: Some(title.to_string()),
            author: None,
            description: None,
            categories: None,
            artwork_url: None,
            website: Some("https://site.example/?a=1&b=2".to_string()),
            language: None,
            last_checked_at: None,
            last_error: None,
        };
        let feeds = [
            feed(
                "Tom & Jerry \"<live>\"",
                "https://e.example/feed.xml?x=1&y=2",
            ),
            feed("Plain", "https://f.example/feed.xml"),
        ];
        let xml = write_opml(&feeds).unwrap();
        let text = String::from_utf8(xml.clone()).unwrap();
        assert!(text.contains(r#"<opml version="2.0">"#), "{text}");
        assert!(
            text.contains("Tom &amp; Jerry &quot;&lt;live&gt;&quot;"),
            "{text}"
        );
        assert_eq!(
            parse_opml(&xml).unwrap(),
            [
                "https://e.example/feed.xml?x=1&y=2",
                "https://f.example/feed.xml"
            ]
        );
    }

    #[test]
    fn show_links_resolve_by_their_shape() {
        use ShowLink::{Apple, Rss, Yle};
        let cases = [
            ("HTTPS://podcasts.apple.com/podcast/id8", Apple("8".into())),
            (
                "https://itunes.apple.com/us/podcast/some-name/id9",
                Apple("9".into()),
            ),
            (
                "HTTPS://example.com/feed.xml",
                Rss("HTTPS://example.com/feed.xml".into()),
            ),
            (
                "https://example.com/feed.xml",
                Rss("https://example.com/feed.xml".into()),
            ),
            (
                " http://example.com/feed.xml ",
                Rss("http://example.com/feed.xml".into()),
            ),
            (
                "https://podcasts.apple.com/fi/podcast/some-name/id1234567890",
                Apple("1234567890".into()),
            ),
            (
                "https://podcasts.apple.com/podcast/id42",
                Apple("42".into()),
            ),
            (
                "https://podcasts.apple.com/us/podcast/some-name/id7?i=1000123",
                Apple("7".into()),
            ),
            (
                "https://areena.yle.fi/podcastit/1-3821595",
                Yle("1-3821595".into()),
            ),
            ("https://areena.yle.fi/1-3821595", Yle("1-3821595".into())),
        ];
        for (input, expected) in cases {
            assert_eq!(parse_show_link(input).unwrap(), expected, "{input}");
        }
    }

    #[test]
    fn show_links_that_name_no_show_are_rejected() {
        for input in [
            "ftp://example.com/feed.xml",
            "not a link",
            "https://podcasts.apple.com/fi/podcast/some-name",
            "https://areena.yle.fi/podcastit/ohjelmat/30-144",
        ] {
            assert!(parse_show_link(input).is_err(), "{input}");
        }
    }

    #[test]
    fn podcast_index_signs_key_secret_and_time() {
        // sha1("ks1700000000"), computed with sha1sum.
        let headers = podcast_index_headers("k", "s", 1_700_000_000);
        assert_eq!(headers[0], ("X-Auth-Key", "k".to_string()));
        assert_eq!(headers[1], ("X-Auth-Date", "1700000000".to_string()));
        assert_eq!(
            headers[2],
            (
                "Authorization",
                "e5b405233537c8825f2c365d91c7dec6669650de".to_string()
            )
        );
    }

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

#[cfg(test)]
mod sync_tests {
    use super::*;
    use chrono::TimeZone;

    /// Midday UTC on `day` of December 2025.
    fn at(day: u32) -> DateTime<FixedOffset> {
        FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(2025, 12, day, 12, 0, 0)
            .unwrap()
    }

    /// An Episode `id` published on `published_day` (undated when `None`), first seen on
    /// `seen_day`, and downloaded when `downloaded`.
    fn episode(
        id: i64,
        published_day: Option<u32>,
        seen_day: u32,
        downloaded: bool,
    ) -> PodcastEpisode {
        PodcastEpisode {
            id,
            feed_id: 1,
            guid: format!("g{id}"),
            audio_url: format!("https://x/{id}.mp3"),
            title: format!("E{id}"),
            show_notes: None,
            artwork_url: None,
            published_at: published_day.map(at),
            duration_seconds: None,
            season: None,
            episode_number: None,
            link: None,
            song_id: downloaded.then(|| format!("song-{id}")),
            first_seen_at: at(seen_day),
        }
    }

    /// Five dated Episodes, one per day 1..=5, none downloaded.
    fn five() -> Vec<PodcastEpisode> {
        (1..=5)
            .map(|day| episode(day as i64, Some(day), 20, false))
            .collect()
    }

    fn subscription(
        user_id: i64,
        retention: &str,
        rolling_count: Option<i64>,
        backlog_count: Option<i64>,
        subscribed_day: u32,
    ) -> PodcastSubscription {
        PodcastSubscription {
            id: user_id * 10,
            user_id,
            feed_id: 1,
            retention: retention.to_string(),
            rolling_count,
            backlog_count,
            paused: false,
            playback_speed: 1.0,
            paused_at: None,
            subscribed_at: at(subscribed_day),
        }
    }

    fn rolling(user_id: i64, count: i64) -> PodcastSubscription {
        subscription(user_id, "rolling", Some(count), None, 1)
    }

    fn archive(user_id: i64, backlog: Option<i64>, subscribed_day: u32) -> PodcastSubscription {
        subscription(user_id, "archive", None, backlog, subscribed_day)
    }

    fn state(user_id: i64, episode_id: i64) -> EpisodeUserState {
        EpisodeUserState {
            user_id,
            episode_id,
            discarded: false,
            fetched: false,
            played: false,
            position_ms: None,
            updated_at: at(1),
        }
    }

    fn wanted(
        episodes: &[PodcastEpisode],
        subscriptions: &[PodcastSubscription],
        states: &[EpisodeUserState],
    ) -> Vec<i64> {
        let mut ids: Vec<i64> = wanted_episode_ids(episodes, subscriptions, states)
            .into_iter()
            .collect();
        ids.sort();
        ids
    }

    #[test]
    fn rolling_keeps_the_newest_n() {
        assert_eq!(wanted(&five(), &[rolling(1, 2)], &[]), [4, 5]);
    }

    #[test]
    fn rolling_with_no_backlog_wants_nothing_older_than_subscribing() {
        // Subscribed on day 3: days 1 and 2 are older and not in the backlog.
        let subs = [subscription(1, "rolling", Some(5), Some(0), 3)];
        assert_eq!(wanted(&five(), &subs, &[]), [3, 4, 5]);
    }

    #[test]
    fn rolling_backlog_is_pushed_out_by_new_episodes() {
        // Subscribed on day 9 with days 1..=8 published: the backlog of 2 is days 7 and 8.
        let mut episodes: Vec<PodcastEpisode> = (1..=8)
            .map(|day| episode(day as i64, Some(day), 20, false))
            .collect();
        let subs = [subscription(1, "rolling", Some(5), Some(2), 9)];
        assert_eq!(wanted(&episodes, &subs, &[]), [7, 8]);

        // Three new episodes keep both backlog episodes within the newest five.
        for day in 9..=11 {
            episodes.push(episode(day as i64, Some(day), 20, false));
        }
        assert_eq!(wanted(&episodes, &subs, &[]), [7, 8, 9, 10, 11]);

        // Four new: only one backlog episode is among the newest five.
        episodes.push(episode(12, Some(12), 20, false));
        assert_eq!(wanted(&episodes, &subs, &[]), [8, 9, 10, 11, 12]);

        // Five new: the backlog is gone.
        episodes.push(episode(13, Some(13), 20, false));
        episodes.push(episode(14, Some(14), 20, false));
        assert_eq!(wanted(&episodes, &subs, &[]), [10, 11, 12, 13, 14]);
    }

    #[test]
    fn rolling_without_a_backlog_limit_keeps_the_newest_n_of_everything() {
        let mut episodes = five();
        episodes.push(episode(6, Some(6), 20, false));
        // Subscribed on day 3, backlog All: days 1..=6 are eligible, the newest two are kept.
        let subs = [subscription(1, "rolling", Some(2), None, 3)];
        assert_eq!(wanted(&episodes, &subs, &[]), [5, 6]);
    }

    #[test]
    fn archive_keeps_what_came_after_subscribing_plus_the_backlog() {
        // Subscribed on day 3: days 4 and 5 are new, and a backlog of 1 adds day 3.
        // Episode 3 is published the moment of subscribing, so it counts as new.
        let subs = [archive(1, Some(1), 3)];
        assert_eq!(wanted(&five(), &subs, &[]), [2, 3, 4, 5]);
    }

    #[test]
    fn backlog_all_keeps_every_older_episode_and_zero_keeps_none() {
        let all = [archive(1, None, 3)];
        assert_eq!(wanted(&five(), &all, &[]), [1, 2, 3, 4, 5]);
        let none = [archive(1, Some(0), 3)];
        assert_eq!(wanted(&five(), &none, &[]), [3, 4, 5]);
    }

    #[test]
    fn undated_episodes_are_ordered_by_when_first_seen() {
        let mut episodes = five();
        episodes.push(episode(6, None, 4, false)); // first seen after subscribing on day 3
        episodes.push(episode(7, None, 1, false)); // first seen before it
        let subs = [archive(1, Some(0), 3)];
        assert_eq!(wanted(&episodes, &subs, &[]), [3, 4, 5, 6]);
        // Rolling orders them the same way: the newest by key is day 5, then first seen day 4.
        assert_eq!(wanted(&episodes, &[rolling(1, 2)], &[]), [5, 6]);
    }

    #[test]
    fn started_episodes_are_protected_until_played_or_discarded() {
        let mut started = state(1, 1);
        started.position_ms = Some(5000);
        assert_eq!(
            wanted(&five(), &[rolling(1, 1)], &[started.clone()]),
            [1, 5]
        );

        started.played = true;
        assert_eq!(wanted(&five(), &[rolling(1, 1)], &[started.clone()]), [5]);

        started.played = false;
        started.position_ms = Some(0);
        assert_eq!(wanted(&five(), &[rolling(1, 1)], &[started.clone()]), [5]);

        started.position_ms = Some(5000);
        started.discarded = true;
        assert_eq!(wanted(&five(), &[rolling(1, 1)], &[started]), [5]);
    }

    #[test]
    fn fetched_episodes_are_wanted_and_discarded_overrides_everything() {
        let mut fetched = state(1, 2);
        fetched.fetched = true;
        assert_eq!(
            wanted(&five(), &[rolling(1, 1)], &[fetched.clone()]),
            [2, 5]
        );

        // Discarded wins over being fetched and over the Retention.
        let mut discarded = state(1, 5);
        discarded.fetched = true;
        discarded.discarded = true;
        assert_eq!(
            wanted(&five(), &[rolling(1, 1)], &[discarded]),
            Vec::<i64>::new()
        );
    }

    #[test]
    fn two_subscribers_with_different_retention_both_count() {
        let subs = [rolling(1, 1), archive(2, Some(0), 2)];
        assert_eq!(wanted(&five(), &subs, &[]), [2, 3, 4, 5]);
    }

    #[test]
    fn a_paused_subscriber_keeps_what_it_has_and_wants_nothing_newer() {
        // Episodes one to three were seen before pausing on day 15; four and five arrive after.
        let mut episodes: Vec<PodcastEpisode> = (1..=3)
            .map(|day| episode(day, Some(day as u32), 10, false))
            .collect();
        let mut paused = rolling(1, 2);
        paused.paused = true;
        paused.paused_at = Some(at(15));
        assert_eq!(wanted(&episodes, &[paused.clone()], &[]), [2, 3]);

        episodes.push(episode(4, Some(4), 20, false));
        episodes.push(episode(5, Some(5), 20, false));
        assert_eq!(wanted(&episodes, &[paused.clone()], &[]), [2, 3]);

        // A paused archive keeps its backlog and does not want what arrived after pausing.
        let mut paused_archive = archive(1, Some(0), 2);
        paused_archive.paused = true;
        paused_archive.paused_at = Some(at(15));
        assert_eq!(wanted(&episodes, &[paused_archive.clone()], &[]), [2, 3]);

        // Unpaused, the same Subscriptions want the new Episodes.
        assert_eq!(wanted(&episodes, &[rolling(2, 2)], &[]), [4, 5]);
        assert_eq!(
            wanted(&episodes, &[paused, rolling(2, 2)], &[]),
            [2, 3, 4, 5]
        );
    }

    #[test]
    fn only_subscribers_count_not_other_users_states() {
        let mut started = state(9, 1);
        started.position_ms = Some(5000);
        assert_eq!(wanted(&five(), &[], &[started]), Vec::<i64>::new());
    }

    #[test]
    fn an_https_to_http_hop_is_followed_but_not_a_move() {
        let url = |s: &str| reqwest::Url::parse(s).unwrap();
        assert!(!hop_is_permanent(
            true,
            &url("https://a.example/f"),
            &url("http://a.example/f")
        ));
        assert!(hop_is_permanent(
            true,
            &url("http://a.example/f"),
            &url("https://a.example/f")
        ));
        assert!(hop_is_permanent(
            true,
            &url("https://a.example/f"),
            &url("https://b.example/f")
        ));
        assert!(!hop_is_permanent(
            false,
            &url("https://a.example/f"),
            &url("https://b.example/f")
        ));
    }

    #[test]
    fn safe_file_name_removes_path_separators_and_dots() {
        assert_eq!(safe_file_name("a/b:c?"), "a_b_c_");
        assert_eq!(safe_file_name("  ..  "), "Untitled");
        assert_eq!(safe_file_name("..hidden.."), "hidden");
        assert_eq!(safe_file_name(&"x".repeat(300)).len(), MAX_NAME_BYTES);
    }

    #[test]
    fn safe_file_name_cuts_at_a_char_boundary() {
        // Three bytes per character: 60 characters fit in 180 bytes, and none is split.
        let name = safe_file_name(&"日本語".repeat(100));
        assert_eq!(name, "日本語".repeat(20));
        assert!(name.len() <= MAX_NAME_BYTES);
        // A four-byte character that would overflow the limit is dropped whole.
        let emoji = safe_file_name(&format!("{}🎧", "a".repeat(178)));
        assert_eq!(emoji, "a".repeat(178));
    }

    #[test]
    fn audio_extension_comes_from_the_url_or_the_mime_type() {
        assert_eq!(audio_extension("https://x/a.MP3?t=1", None), Some("mp3"));
        assert_eq!(
            audio_extension("https://x/stream", Some("audio/x-m4a")),
            Some("m4a")
        );
        assert_eq!(
            audio_extension("https://x/a.mkv", Some("video/x-matroska")),
            None
        );
    }

    #[tokio::test]
    async fn unused_file_names_get_a_number_when_taken() {
        let dir = std::env::temp_dir().join(format!("podcast-names-{}", std::process::id()));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        tokio::fs::write(dir.join("2025-12-01 Hello.mp3"), b"x")
            .await
            .unwrap();
        let (first, _, _) = create_unused_file(&dir, "2025-12-01 Hello", "mp3")
            .await
            .unwrap();
        let (second, _, _) = create_unused_file(&dir, "2025-12-01 Hello", "mp3")
            .await
            .unwrap();
        assert_eq!(first.file_name().unwrap(), "2025-12-01 Hello (2).mp3");
        // The first call reserved (2) with its partial file, so the second gets (3).
        assert_eq!(second.file_name().unwrap(), "2025-12-01 Hello (3).mp3");
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}

#[cfg(test)]
mod redact_tests {
    use super::redact_urls;

    #[test]
    fn urls_are_reduced_to_scheme_and_host() {
        assert_eq!(
            redact_urls("Failed to fetch feed: 404 (https://h.example/private/abc123/feed.xml?token=secret)"),
            "Failed to fetch feed: 404 (https://h.example)"
        );
        assert_eq!(
            redact_urls("new feed URL http://h.example:8080/a/b?k=v#x failed: timed out"),
            "new feed URL http://h.example:8080 failed: timed out"
        );
        assert_eq!(
            redact_urls("Request to https://user:pw@h.example/x failed"),
            "Request to https://h.example failed"
        );
        assert_eq!(redact_urls("no url here"), "no url here");
    }
}
