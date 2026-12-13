//! One-off import of an Audiobookshelf library's podcasts into one ferrotune
//! user's subscriptions (`ferrotune import-audiobookshelf`). No audio is
//! copied: each show is subscribed the way the API does it, its Episodes are
//! marked fetched, and the server's hourly reconcile downloads them. Running it
//! again changes nothing that ferrotune already holds for the user.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::{DateTime, FixedOffset};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

use crate::db::models::User;
use crate::db::repo::podcasts::{self as repo, EpisodeStateChange, PodcastFeed};
use crate::db::repo::users as users_repo;
use crate::db::Database;
use crate::error::{Error, Result};
use crate::podcasts::{add_feed, redact_urls, subscribe_feed, Episode};

/// An Audiobookshelf user's listening to one episode.
struct Listen {
    current_time: f64,
    duration: f64,
    finished: bool,
}

/// An Audiobookshelf progress row: episode id, current time, duration, finished.
type ProgressRow = (String, Option<f64>, Option<f64>, Option<i64>);

/// Audiobookshelf user progress, by Audiobookshelf episode id.
type Progress = HashMap<String, Listen>;

/// An Audiobookshelf podcast episode as the import reads it.
type AbsEpisodeRow = (
    String,         // id
    Option<String>, // title
    Option<String>, // description
    Option<String>, // pubDate
    Option<String>, // publishedAt
    Option<String>, // enclosureURL
    Option<String>, // extraData
);

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Subscribed,
    AlreadySubscribed,
    /// The reason, with every URL reduced to scheme and host.
    Failed(String),
}

/// Counts of distinct ferrotune Episodes by how they were matched, and of
/// progress rows applied.
#[derive(Debug, Default, PartialEq)]
pub struct Tally {
    pub by_guid: usize,
    pub by_url: usize,
    pub by_title: usize,
    pub created: usize,
    /// Audiobookshelf episodes with no audio URL to match or create them by.
    pub skipped: usize,
    pub played: usize,
    pub positions: usize,
}

#[derive(Debug, PartialEq)]
pub struct ShowReport {
    pub title: String,
    pub outcome: Outcome,
    pub tally: Tally,
}

#[derive(Debug, PartialEq)]
pub struct ImportReport {
    pub shows: Vec<ShowReport>,
}

impl ImportReport {
    /// The summary the command prints. Titles only: feed URLs can carry tokens.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for show in &self.shows {
            let title = if show.title.is_empty() {
                "(untitled)"
            } else {
                &show.title
            };
            let status = match &show.outcome {
                Outcome::Subscribed => "subscribed".to_string(),
                Outcome::AlreadySubscribed => "already subscribed".to_string(),
                Outcome::Failed(reason) => format!("failed: {reason}"),
            };
            out += &format!("{title}: {status}\n");
            if matches!(show.outcome, Outcome::Failed(_)) {
                continue;
            }
            let tally = &show.tally;
            out += &format!(
                "  episodes: {} matched by guid, {} by audio URL, {} by title and date, {} created from Audiobookshelf, {} without an audio URL\n",
                tally.by_guid, tally.by_url, tally.by_title, tally.created, tally.skipped
            );
            out += &format!(
                "  progress: {} played, {} resume positions\n",
                tally.played, tally.positions
            );
        }
        let count = |wanted: fn(&Outcome) -> bool| {
            self.shows
                .iter()
                .filter(|show| wanted(&show.outcome))
                .count()
        };
        out += &format!(
            "\n{} subscribed, {} already subscribed, {} failed.\n",
            count(|o| *o == Outcome::Subscribed),
            count(|o| *o == Outcome::AlreadySubscribed),
            count(|o| matches!(o, Outcome::Failed(_))),
        );
        out += "Downloads start at the server's next hourly check (the server also checks at startup), or when a subscriber checks a show.\n";
        out
    }
}

/// Imports the podcasts and episode progress of Audiobookshelf user
/// `abs_username` (required when the database has several users) into
/// ferrotune user `username`. `abs_db` is read through a private snapshot
/// taken with `VACUUM INTO`, so it can be a live database.
pub async fn import(
    database: &Database,
    abs_db: &Path,
    username: &str,
    abs_username: Option<&str>,
) -> Result<ImportReport> {
    let user = users_repo::get_user_by_username(database, username)
        .await?
        .ok_or_else(|| Error::NotFound(format!("User '{username}' not found")))?;
    let folder = crate::api::server_config::podcast_library_folder(database)
        .await
        .ok_or_else(|| Error::Conflict("The Podcast Library isn't chosen yet".to_string()))?;
    if !users_repo::get_enabled_accessible_music_folder_ids(database, user.id)
        .await?
        .contains(&folder)
    {
        return Err(Error::Forbidden(format!(
            "User '{username}' has no access to the Podcast Library"
        )));
    }

    // A random name, created exclusively: the snapshot holds the whole ABS database.
    let snapshot =
        std::env::temp_dir().join(format!("ferrotune-abs-{}.sqlite", uuid::Uuid::new_v4()));
    let result: Result<ImportReport> = async {
        create_private_file(&snapshot)
            .map_err(|e| Error::Config(format!("Cannot create a snapshot file: {e}")))?;
        snapshot_database(abs_db, &snapshot).await?;
        let pool = read_only_pool(&snapshot).await?;
        let result = import_rows(database, &pool, &user, abs_username).await;
        pool.close().await;
        result
    }
    .await;
    let _ = std::fs::remove_file(&snapshot);
    result
}

/// Creates an empty file readable by its owner only. `VACUUM INTO` fills an
/// empty file it is given, so the snapshot never lands with default permissions.
fn create_private_file(path: &Path) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map(|_| ())
}

/// Writes a consistent copy of the Audiobookshelf database to `snapshot`. The
/// source is opened read-only, and a live Audiobookshelf is read as it stands.
async fn snapshot_database(abs_db: &Path, snapshot: &Path) -> Result<()> {
    let pool = read_only_pool(abs_db).await?;
    let target = snapshot
        .to_str()
        .ok_or_else(|| Error::Config("The temp directory path is not UTF-8".to_string()))?;
    let result = sqlx::query("VACUUM INTO ?")
        .bind(target)
        .execute(&pool)
        .await
        .map(|_| ())
        .map_err(abs_error);
    pool.close().await;
    result
}

async fn read_only_pool(path: &Path) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::new().filename(path).read_only(true);
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .map_err(|e| Error::Config(format!("Cannot open {}: {e}", path.display())))
}

async fn import_rows(
    database: &Database,
    pool: &SqlitePool,
    user: &User,
    abs_username: Option<&str>,
) -> Result<ImportReport> {
    let progress = match abs_user_id(pool, abs_username).await? {
        Some(id) => progress_rows(pool, &id).await?,
        None => Progress::new(),
    };
    let podcasts: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT id, title, feedURL FROM podcasts ORDER BY title")
            .fetch_all(pool)
            .await
            .map_err(abs_error)?;

    let http = crate::podcasts::http_client();
    let mut shows = Vec::new();
    for (podcast_id, title, feed_url) in podcasts {
        let mut tally = Tally::default();
        let outcome = match subscribe_show(database, &http, user.id, feed_url.as_deref()).await {
            Ok((feed, outcome)) => {
                import_episodes(
                    database,
                    pool,
                    &feed,
                    user,
                    &podcast_id,
                    &progress,
                    &mut tally,
                )
                .await?;
                outcome
            }
            Err(reason) => Outcome::Failed(redact_urls(&reason)),
        };
        shows.push(ShowReport {
            title: title.unwrap_or_default(),
            outcome,
            tally,
        });
    }
    Ok(ImportReport { shows })
}

/// Subscribes the user to the Feed behind an Audiobookshelf `feedURL`. The
/// existing Subscription of an already subscribed user is kept as it is.
async fn subscribe_show(
    database: &Database,
    http: &reqwest::Client,
    user_id: i64,
    feed_url: Option<&str>,
) -> std::result::Result<(PodcastFeed, Outcome), String> {
    let url = feed_url.ok_or("Audiobookshelf has no feed URL for it")?;
    let feed = add_feed(database, http, url).await?;
    let subscription = subscribe_feed(database, &feed, user_id, "archive", None, Some(0), &[])
        .await
        .map_err(|e| e.to_string())?;
    let outcome = if subscription.is_some() {
        Outcome::Subscribed
    } else {
        Outcome::AlreadySubscribed
    };
    Ok((feed, outcome))
}

/// How an Audiobookshelf episode was matched to an existing ferrotune Episode.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Matched {
    Guid,
    Url,
    Title,
}

/// Where a ferrotune Episode came from: matched, or created by this import.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    Matched(Matched),
    Created,
}

/// A title and publish time pair within this many seconds of each other.
const TITLE_MATCH_WINDOW_SECS: i64 = 24 * 60 * 60;

/// The known Episode an Audiobookshelf episode pairs with on title and publish
/// time: the closest of `candidates` (publish time, episode id) within the
/// window and not in `taken`.
fn pick_title_match(
    candidates: &[(i64, i64)],
    published: i64,
    taken: &HashSet<i64>,
) -> Option<i64> {
    candidates
        .iter()
        .filter(|(_, id)| !taken.contains(id))
        .filter(|(at, _)| (at - published).abs() <= TITLE_MATCH_WINDOW_SECS)
        .min_by_key(|(at, _)| (at - published).abs())
        .map(|(_, id)| *id)
}

/// The per-episode progress to store, folded from every Audiobookshelf row
/// that points at the episode: played wins, else the largest position.
#[derive(Default)]
struct Fold {
    played: bool,
    position_ms: Option<i64>,
    progressed: bool,
}

impl Fold {
    fn add(&mut self, listen: &Listen) {
        self.progressed = true;
        if is_played(listen.finished, listen.current_time, listen.duration) {
            self.played = true;
        } else if listen.current_time > 0.0 {
            let ms = (listen.current_time * 1000.0).round() as i64;
            self.position_ms = Some(self.position_ms.map_or(ms, |p| p.max(ms)));
        }
    }

    /// The `played` and `position_ms` to store. A played Episode keeps no position.
    fn state(&self) -> (Option<bool>, Option<i64>) {
        if self.played {
            (Some(true), None)
        } else if self.progressed {
            (Some(false), self.position_ms)
        } else {
            (None, None)
        }
    }
}

/// Links each Audiobookshelf episode of the podcast to a ferrotune Episode and
/// marks it fetched with the user's progress. Matching, in order: guid, audio
/// URL, then title with a publish time within a day (closest first, each known
/// Episode taken once). Otherwise a new Episode is made from its metadata.
/// Counts report what was written: a rerun reports nothing new.
async fn import_episodes(
    database: &Database,
    pool: &SqlitePool,
    feed: &PodcastFeed,
    user: &User,
    abs_podcast_id: &str,
    progress: &Progress,
    tally: &mut Tally,
) -> Result<()> {
    let rows: Vec<AbsEpisodeRow> = sqlx::query_as(
        "SELECT id, title, description, pubDate, publishedAt, enclosureURL, extraData \
         FROM podcastEpisodes WHERE podcastId = ?",
    )
    .bind(abs_podcast_id)
    .fetch_all(pool)
    .await
    .map_err(abs_error)?;
    let episodes: Vec<AbsEpisode> = rows
        .into_iter()
        .map(
            |(id, title, description, pub_date, published_at, enclosure_url, extra_data)| {
                AbsEpisode {
                    guid: abs_guid(extra_data.as_deref()),
                    audio_url: enclosure_url
                        .map(|url| url.trim().to_string())
                        .filter(|url| !url.is_empty()),
                    title: title.unwrap_or_default().trim().to_string(),
                    published: parse_published(published_at.as_deref(), pub_date.as_deref()),
                    description: description.filter(|text| !text.trim().is_empty()),
                    id,
                }
            },
        )
        .collect();

    let known = repo::list_episodes(database, feed.id).await?;
    let by_guid: HashMap<&str, i64> = known.iter().map(|e| (e.guid.as_str(), e.id)).collect();
    let by_url: HashMap<&str, i64> = known.iter().map(|e| (e.audio_url.as_str(), e.id)).collect();
    let mut by_title: HashMap<&str, Vec<(i64, i64)>> = HashMap::new();
    for e in &known {
        if let Some(published) = e.published_at {
            by_title
                .entry(e.title.trim())
                .or_default()
                .push((published.timestamp(), e.id));
        }
    }

    // Guid and URL first, for every row; titles only take what is left.
    let mut matched: Vec<Option<(i64, Matched)>> = vec![None; episodes.len()];
    let mut taken: HashSet<i64> = HashSet::new();
    for (i, e) in episodes.iter().enumerate() {
        let hit = e
            .guid
            .as_deref()
            .and_then(|g| by_guid.get(g))
            .map(|id| (*id, Matched::Guid))
            .or_else(|| {
                e.audio_url
                    .as_deref()
                    .and_then(|u| by_url.get(u))
                    .map(|id| (*id, Matched::Url))
            });
        if let Some((id, how)) = hit {
            matched[i] = Some((id, how));
            taken.insert(id);
        }
    }
    for (i, e) in episodes.iter().enumerate() {
        let Some(published) = e.published else {
            continue;
        };
        if matched[i].is_some() || e.title.is_empty() {
            continue;
        }
        let Some(candidates) = by_title.get(e.title.as_str()) else {
            continue;
        };
        if let Some(id) = pick_title_match(candidates, published.timestamp(), &taken) {
            matched[i] = Some((id, Matched::Title));
            taken.insert(id);
        }
    }

    // What is left and has a URL becomes a new Episode, keyed by guid or URL.
    let mut created: HashMap<String, Episode> = HashMap::new();
    let mut created_key: Vec<Option<String>> = vec![None; episodes.len()];
    for (i, e) in episodes.iter().enumerate() {
        if matched[i].is_some() {
            continue;
        }
        let Some(url) = &e.audio_url else {
            tally.skipped += 1;
            continue;
        };
        let key = e.guid.clone().unwrap_or_else(|| url.clone());
        created.entry(key.clone()).or_insert_with(|| Episode {
            guid: key.clone(),
            audio_url: url.clone(),
            title: e.title.clone(),
            show_notes: e.description.clone(),
            artwork: None,
            published_at: e.published,
            duration_seconds: None,
            season: None,
            episode_number: None,
            link: None,
        });
        created_key[i] = Some(key);
    }
    if !created.is_empty() {
        let episodes: Vec<Episode> = created.into_values().collect();
        repo::upsert_episodes(database, feed.id, &episodes).await?;
    }
    let after = repo::list_episodes(database, feed.id).await?;
    let id_by_guid: HashMap<&str, i64> = after.iter().map(|e| (e.guid.as_str(), e.id)).collect();

    // Each row's ferrotune Episode, and how it was found.
    let mut sources: HashMap<i64, Source> = HashMap::new();
    let mut folds: HashMap<i64, Fold> = HashMap::new();
    for (i, e) in episodes.iter().enumerate() {
        let (id, source) = match (matched[i], &created_key[i]) {
            (Some((id, how)), _) => (id, Source::Matched(how)),
            (None, Some(key)) => {
                let id = *id_by_guid.get(key.as_str()).ok_or_else(|| {
                    Error::Database(format!(
                        "Audiobookshelf episode {} missing after upsert",
                        e.id
                    ))
                })?;
                (id, Source::Created)
            }
            (None, None) => continue,
        };
        sources.entry(id).or_insert(source);
        if let Some(listen) = progress.get(&e.id) {
            folds.entry(id).or_default().add(listen);
        }
    }

    for (id, source) in sources {
        let (played, position_ms) = folds.get(&id).map_or((None, None), Fold::state);
        let change = EpisodeStateChange {
            fetched: Some(true),
            discarded: Some(false),
            played,
            position_ms,
        };
        if !set_state(database, user.id, id, change).await? {
            continue;
        }
        match source {
            Source::Matched(Matched::Guid) => tally.by_guid += 1,
            Source::Matched(Matched::Url) => tally.by_url += 1,
            Source::Matched(Matched::Title) => tally.by_title += 1,
            Source::Created => tally.created += 1,
        }
        if played == Some(true) {
            tally.played += 1;
        } else if position_ms.is_some() {
            tally.positions += 1;
        }
    }
    crate::podcasts::refresh_wanted(database, feed.id).await?;
    Ok(())
}

/// The fields of an Audiobookshelf episode the import reads.
struct AbsEpisode {
    id: String,
    guid: Option<String>,
    audio_url: Option<String>,
    title: String,
    published: Option<DateTime<FixedOffset>>,
    description: Option<String>,
}

/// Writes `change` only when the user has no state for the Episode yet. A
/// state that exists was set by ferrotune, so a rerun leaves it alone.
/// Returns whether it wrote.
async fn set_state(
    database: &Database,
    user_id: i64,
    episode_id: i64,
    change: EpisodeStateChange,
) -> Result<bool> {
    if repo::get_episode_state(database, user_id, episode_id)
        .await?
        .is_some()
    {
        return Ok(false);
    }
    repo::update_episode_state(database, user_id, episode_id, change).await?;
    Ok(true)
}

/// Played as GLOSSARY.md defines it: finished, or within the last 30 seconds.
fn is_played(finished: bool, current_time: f64, duration: f64) -> bool {
    finished || (duration > 0.0 && duration - current_time <= 30.0)
}

/// The Audiobookshelf user whose progress to import: the named one, or the only
/// user. `None` when the database has no users.
async fn abs_user_id(pool: &SqlitePool, username: Option<&str>) -> Result<Option<String>> {
    let users: Vec<(String, String)> = sqlx::query_as("SELECT id, username FROM users")
        .fetch_all(pool)
        .await
        .map_err(abs_error)?;
    match username {
        Some(name) => match users.into_iter().find(|(_, seen)| seen == name) {
            Some((id, _)) => Ok(Some(id)),
            None => Err(Error::NotFound(format!(
                "Audiobookshelf user '{name}' not found"
            ))),
        },
        None => match users.as_slice() {
            [] => Ok(None),
            [(id, _)] => Ok(Some(id.clone())),
            _ => Err(Error::InvalidRequest(
                "The Audiobookshelf database has several users: pass --abs-user".to_string(),
            )),
        },
    }
}

/// Progress rows of one Audiobookshelf user.
async fn progress_rows(pool: &SqlitePool, abs_user_id: &str) -> Result<Progress> {
    let rows: Vec<ProgressRow> = sqlx::query_as(
        "SELECT mediaItemId, currentTime, duration, isFinished FROM mediaProgresses \
         WHERE userId = ? AND mediaItemType = 'podcastEpisode'",
    )
    .bind(abs_user_id)
    .fetch_all(pool)
    .await
    .map_err(abs_error)?;
    Ok(rows
        .into_iter()
        .map(|(id, current_time, duration, finished)| {
            (
                id,
                Listen {
                    current_time: current_time.unwrap_or(0.0),
                    duration: duration.unwrap_or(0.0),
                    finished: finished.unwrap_or(0) != 0,
                },
            )
        })
        .collect())
}

/// The guid Audiobookshelf keeps in `extraData` (`{"guid":"..."}`), if any.
fn abs_guid(extra_data: Option<&str>) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(extra_data?).ok()?;
    value
        .get("guid")?
        .as_str()
        .map(str::trim)
        .filter(|guid| !guid.is_empty())
        .map(str::to_string)
}

/// Audiobookshelf stores `publishedAt` as `2025-08-13 07:14:00.000 +00:00`;
/// `pubDate` is the feed's RFC 2822 date, used when that is missing.
fn parse_published(
    published_at: Option<&str>,
    pub_date: Option<&str>,
) -> Option<DateTime<FixedOffset>> {
    published_at
        .and_then(|text| DateTime::parse_from_str(text.trim(), "%Y-%m-%d %H:%M:%S%.f %:z").ok())
        .or_else(|| pub_date.and_then(|text| DateTime::parse_from_rfc2822(text.trim()).ok()))
}

fn abs_error(error: sqlx::Error) -> Error {
    Error::Database(format!("Audiobookshelf database: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_dates_read_audiobookshelf_then_feed_formats() {
        let expected = DateTime::parse_from_rfc3339("2025-08-13T07:14:00Z").unwrap();
        assert_eq!(
            parse_published(Some("2025-08-13 07:14:00.000 +00:00"), None),
            Some(expected)
        );
        assert_eq!(
            parse_published(None, Some("Wed, 13 Aug 2025 07:14:00 +0000")),
            Some(expected)
        );
        // An unparseable publishedAt falls back to pubDate.
        assert_eq!(
            parse_published(Some("soon"), Some("Wed, 13 Aug 2025 07:14:00 +0000")),
            Some(expected)
        );
        assert_eq!(parse_published(Some("garbage"), Some("garbage")), None);
        assert_eq!(parse_published(None, None), None);
    }

    #[test]
    fn guid_comes_from_extra_data_when_present() {
        assert_eq!(
            abs_guid(Some(r#"{"guid":"abc-1"}"#)),
            Some("abc-1".to_string())
        );
        assert_eq!(abs_guid(Some(r#"{"guid":" "}"#)), None);
        assert_eq!(abs_guid(Some(r#"{}"#)), None);
        assert_eq!(abs_guid(Some("not json")), None);
        assert_eq!(abs_guid(None), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_snapshot_file_is_created_private_and_exclusive() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!(
            "ferrotune-abs-test-{}.sqlite",
            uuid::Uuid::new_v4()
        ));
        create_private_file(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(create_private_file(&path).is_err());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn title_matches_take_the_closest_candidate_within_a_day_and_skip_taken_ones() {
        let day = 24 * 60 * 60;
        let noon = 1_764_756_000; // some instant; offsets are relative to it
        let none = HashSet::new();
        // Five minutes off is a match, and the closest of two wins.
        assert_eq!(
            pick_title_match(&[(noon + 300, 1), (noon + 60, 2)], noon, &none),
            Some(2)
        );
        assert_eq!(pick_title_match(&[(noon + 300, 1)], noon, &none), Some(1));
        // Beyond a day is no match.
        assert_eq!(pick_title_match(&[(noon + day + 1, 1)], noon, &none), None);
        // An episode already taken by another row is skipped for the next one.
        let taken = HashSet::from([2]);
        assert_eq!(
            pick_title_match(&[(noon + 60, 2), (noon + 300, 1)], noon, &taken),
            Some(1)
        );
    }

    #[test]
    fn duplicate_rows_fold_to_played_or_the_largest_position() {
        let listen = |current_time, finished| Listen {
            current_time,
            duration: 600.0,
            finished,
        };
        let mut fold = Fold::default();
        fold.add(&listen(42.5, false));
        fold.add(&listen(100.0, false));
        assert_eq!(fold.state(), (Some(false), Some(100_000)));
        fold.add(&listen(300.0, true));
        assert_eq!(fold.state(), (Some(true), None));
        assert_eq!(Fold::default().state(), (None, None));
    }

    #[test]
    fn played_is_finished_or_within_thirty_seconds_of_the_end() {
        assert!(is_played(true, 10.0, 0.0));
        assert!(is_played(false, 570.0, 600.0));
        assert!(is_played(false, 600.0, 600.0));
        assert!(!is_played(false, 569.0, 600.0));
        // Without a duration, only the finished flag counts.
        assert!(!is_played(false, 590.0, 0.0));
    }
}
