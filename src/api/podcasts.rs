//! Podcast subscription endpoints. Subscribing and changing a Subscription
//! need the Podcast Library to be chosen and accessible to the caller; listing
//! and unsubscribing do not. Other users' subscriptions read as missing.

use crate::api::auth::FerrotuneAuthenticatedUser as AuthenticatedUser;
use crate::api::server_config::podcast_library_folder;
use crate::api::AppState;
use crate::db::repo::podcasts::{
    self, EpisodeStateChange, EpisodeUserState, PodcastEpisode, PodcastFeed, PodcastSubscription,
};
use crate::db::repo::users as users_repo;
use crate::db::Database;
use crate::error::{Error, FerrotuneApiError, FerrotuneApiResult};
use crate::podcasts::PodcastIndexCredentials;
use axum::body::Body;
use axum::extract::Query;
use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::IntoResponse,
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub enum PodcastRetention {
    Archive,
    Rolling,
}

impl PodcastRetention {
    fn as_str(self) -> &'static str {
        match self {
            PodcastRetention::Archive => "archive",
            PodcastRetention::Rolling => "rolling",
        }
    }

    /// Reads the value `podcast_subscriptions.retention` stores.
    fn from_db(value: &str) -> Self {
        if value == "rolling" {
            PodcastRetention::Rolling
        } else {
            PodcastRetention::Archive
        }
    }
}

/// Whether the caller can subscribe: what `require_podcast_library` enforces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub enum PodcastLibraryState {
    Ready,
    NotChosen,
    NoAccess,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct PodcastSubscriptionsResponse {
    pub library: PodcastLibraryState,
    pub subscriptions: Vec<PodcastSubscriptionInfo>,
    /// The caller has Podcast Index credentials, so people search works.
    pub person_search: bool,
}

/// One of the caller's subscriptions, with its feed's metadata. The feed URL
/// appears only here, to its subscribers.
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct PodcastSubscriptionInfo {
    #[ts(type = "number")]
    pub id: i64,
    pub url: String,
    pub title: Option<String>,
    pub author: Option<String>,
    pub artwork: Option<String>,
    pub website: Option<String>,
    pub description: Option<String>,
    #[ts(type = "string | null")]
    pub last_checked_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub retention: PodcastRetention,
    #[ts(type = "number | null")]
    pub rolling_count: Option<i64>,
    /// `null` means All.
    #[ts(type = "number | null")]
    pub backlog_count: Option<i64>,
    pub paused: bool,
    /// Playback rate for the show's Episodes, between 0.5 and 3.0.
    pub playback_speed: f64,
    pub labels: Vec<String>,
    #[ts(type = "string")]
    pub subscribed_at: DateTime<Utc>,
}

impl PodcastSubscriptionInfo {
    fn new(subscription: PodcastSubscription, feed: PodcastFeed, labels: Vec<String>) -> Self {
        Self {
            id: subscription.id,
            url: feed.url,
            title: feed.title,
            author: feed.author,
            artwork: feed.artwork_url,
            website: feed.website,
            description: feed.description,
            last_checked_at: feed.last_checked_at.map(|at| at.with_timezone(&Utc)),
            last_error: feed.last_error,
            retention: PodcastRetention::from_db(&subscription.retention),
            rolling_count: subscription.rolling_count,
            backlog_count: subscription.backlog_count,
            paused: subscription.paused,
            playback_speed: subscription.playback_speed,
            labels,
            subscribed_at: subscription.subscribed_at.with_timezone(&Utc),
        }
    }
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct CreatePodcastSubscriptionRequest {
    pub url: String,
    pub retention: PodcastRetention,
    /// Required for rolling retention, forbidden for archive.
    #[ts(type = "number | null")]
    pub rolling_count: Option<i64>,
    /// The newest N episodes to download now; `null` means All.
    #[ts(type = "number | null")]
    pub backlog_count: Option<i64>,
    #[ts(optional)]
    pub labels: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct UpdatePodcastSubscriptionRequest {
    pub retention: Option<PodcastRetention>,
    #[ts(type = "number | null")]
    pub rolling_count: Option<i64>,
    pub paused: Option<bool>,
    /// Replaces the labels.
    pub labels: Option<Vec<String>>,
    /// The newest N older episodes to keep; `null` means All. Absent leaves it.
    #[serde(default, deserialize_with = "some_option")]
    #[ts(type = "number | null", optional)]
    pub backlog_count: Option<Option<i64>>,
    /// Playback rate for the show's Episodes, from 0.5 to 3.0.
    #[ts(optional)]
    pub playback_speed: Option<f64>,
}

/// The playback rates the server accepts.
const PLAYBACK_SPEED_RANGE: std::ops::RangeInclusive<f64> = 0.5..=3.0;

/// Reads a field that may be `null`: an absent field stays `None` (serde's
/// default), and `null` reads as `Some(None)`.
fn some_option<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<i64>>, D::Error> {
    Option::<i64>::deserialize(deserializer).map(Some)
}

/// The caller's standing with the Podcast Library.
async fn podcast_library_state(
    state: &AppState,
    user: &AuthenticatedUser,
) -> FerrotuneApiResult<PodcastLibraryState> {
    let Some(folder_id) = podcast_library_folder(&state.database).await else {
        return Ok(PodcastLibraryState::NotChosen);
    };
    let folder_ids =
        users_repo::get_enabled_accessible_music_folder_ids(&state.database, user.user_id).await?;
    Ok(if folder_ids.contains(&folder_id) {
        PodcastLibraryState::Ready
    } else {
        PodcastLibraryState::NoAccess
    })
}

/// Guards subscribing and changing subscriptions: 409 while no Podcast Library
/// is chosen, 403 when the caller cannot access it. Listing and unsubscribing
/// stay open, so a user who lost access can still manage what they have.
async fn require_podcast_library(
    state: &AppState,
    user: &AuthenticatedUser,
) -> FerrotuneApiResult<()> {
    match podcast_library_state(state, user).await? {
        PodcastLibraryState::Ready => Ok(()),
        PodcastLibraryState::NotChosen => {
            Err(Error::Conflict("The Podcast Library isn't chosen yet".to_string()).into())
        }
        PodcastLibraryState::NoAccess => {
            Err(Error::Forbidden("No access to the Podcast Library".to_string()).into())
        }
    }
}

/// Checks the retention combination and returns the rolling count to store.
fn retention_settings(
    retention: PodcastRetention,
    rolling_count: Option<i64>,
) -> Result<Option<i64>, Error> {
    match (retention, rolling_count) {
        (PodcastRetention::Archive, None) => Ok(None),
        (PodcastRetention::Archive, Some(_)) => Err(Error::InvalidRequest(
            "rollingCount applies only to rolling retention".to_string(),
        )),
        (PodcastRetention::Rolling, Some(count)) if count >= 1 => Ok(Some(count)),
        (PodcastRetention::Rolling, _) => Err(Error::InvalidRequest(
            "rolling retention needs a rollingCount of at least 1".to_string(),
        )),
    }
}

/// Trims labels, drops empty ones and repeats.
fn clean_labels(labels: Vec<String>) -> Vec<String> {
    crate::podcasts::dedupe(
        labels
            .into_iter()
            .map(|label| label.trim().to_string())
            .filter(|label| !label.is_empty())
            .collect(),
    )
}

async fn describe(
    database: &Database,
    subscription: PodcastSubscription,
) -> FerrotuneApiResult<PodcastSubscriptionInfo> {
    let feed = podcasts::find_feed_by_id(database, subscription.feed_id)
        .await?
        .ok_or_else(|| Error::Database(format!("feed {} missing", subscription.feed_id)))?;
    let labels = podcasts::list_labels(database, subscription.id).await?;
    Ok(PodcastSubscriptionInfo::new(subscription, feed, labels))
}

async fn find_own_subscription(
    database: &Database,
    user: &AuthenticatedUser,
    id: i64,
) -> FerrotuneApiResult<PodcastSubscription> {
    podcasts::find_subscription_for_user(database, user.user_id, id)
        .await?
        .ok_or_else(|| Error::NotFound(format!("Podcast subscription {id} not found")).into())
}

/// GET /api/podcasts/subscriptions
pub async fn list_subscriptions(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
) -> FerrotuneApiResult<Json<PodcastSubscriptionsResponse>> {
    let library = podcast_library_state(&state, &user).await?;
    let mut subscriptions = Vec::new();
    for subscription in podcasts::list_subscriptions_for_user(&state.database, user.user_id).await?
    {
        subscriptions.push(describe(&state.database, subscription).await?);
    }
    let person_search = caller_podcast_index_credentials(&state, &user)
        .await?
        .is_some();
    Ok(Json(PodcastSubscriptionsResponse {
        library,
        subscriptions,
        person_search,
    }))
}

/// The caller's Podcast Index credentials, when both are set.
async fn caller_podcast_index_credentials(
    state: &AppState,
    user: &AuthenticatedUser,
) -> FerrotuneApiResult<Option<PodcastIndexCredentials>> {
    let row = users_repo::get_podcastindex_config(&state.database, user.user_id).await?;
    Ok(row.and_then(|(key, secret)| {
        Some(PodcastIndexCredentials {
            key: key.filter(|key| !key.is_empty())?,
            secret: secret.filter(|secret| !secret.is_empty())?,
        })
    }))
}

/// Podcast Index API key and secret, as the caller's settings hold them.
#[derive(Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct PodcastIndexConfigResponse {
    pub api_key: String,
    pub api_secret: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePodcastIndexConfigRequest {
    pub api_key: String,
    pub api_secret: String,
}

/// GET /api/podcasts/podcastindex/config - the caller's Podcast Index credentials.
pub async fn get_podcastindex_config(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
) -> FerrotuneApiResult<Json<PodcastIndexConfigResponse>> {
    let row = users_repo::get_podcastindex_config(&state.database, user.user_id).await?;
    let (api_key, api_secret) = row.unwrap_or((None, None));
    Ok(Json(PodcastIndexConfigResponse {
        api_key: api_key.unwrap_or_default(),
        api_secret: api_secret.unwrap_or_default(),
    }))
}

/// PUT /api/podcasts/podcastindex/config - save the caller's Podcast Index credentials.
pub async fn save_podcastindex_config(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Json(req): Json<SavePodcastIndexConfigRequest>,
) -> FerrotuneApiResult<Json<PodcastIndexConfigResponse>> {
    let api_key = req.api_key.trim();
    let api_secret = req.api_secret.trim();
    users_repo::update_podcastindex_config(&state.database, user.user_id, api_key, api_secret)
        .await?;
    Ok(Json(PodcastIndexConfigResponse {
        api_key: api_key.to_string(),
        api_secret: api_secret.to_string(),
    }))
}

/// Subscribes `user_id` to a Show Link. Shared by the subscribe endpoint and
/// OPML import. The feed is fetched once to validate it, and its episodes are
/// stored from that fetch. A second Subscription to the same Feed is a Conflict.
async fn subscribe(
    state: &AppState,
    user_id: i64,
    show_link: &str,
    retention: PodcastRetention,
    rolling_count: Option<i64>,
    backlog_count: Option<i64>,
    labels: Vec<String>,
) -> FerrotuneApiResult<PodcastSubscription> {
    let database = &state.database;
    let http = crate::podcasts::http_client();
    let feed_url = crate::podcasts::resolve_show_link(&http, &state.config.podcasts, show_link)
        .await
        .map_err(Error::InvalidRequest)?;
    let feed = crate::podcasts::add_feed(database, &http, &feed_url)
        .await
        .map_err(Error::InvalidRequest)?;
    let subscription = crate::podcasts::subscribe_feed(
        database,
        &feed,
        user_id,
        retention.as_str(),
        rolling_count,
        backlog_count,
        &labels,
    )
    .await?
    .ok_or_else(|| Error::Conflict(format!("Already subscribed to {feed_url}")))?;
    crate::podcasts::spawn_reconcile(database.clone(), feed.id);
    Ok(subscription)
}

/// POST /api/podcasts/subscriptions - `url` is a Show Link (RSS, Apple Podcasts
/// or Yle Areena).
pub async fn create_subscription(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreatePodcastSubscriptionRequest>,
) -> FerrotuneApiResult<impl IntoResponse> {
    require_podcast_library(&state, &user).await?;
    let rolling_count = retention_settings(request.retention, request.rolling_count)?;
    if request.backlog_count.is_some_and(|count| count < 0) {
        return Err(Error::InvalidRequest("backlogCount must be 0 or more".to_string()).into());
    }
    let subscription = subscribe(
        &state,
        user.user_id,
        &request.url,
        request.retention,
        rolling_count,
        request.backlog_count,
        clean_labels(request.labels.unwrap_or_default()),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(describe(&state.database, subscription).await?),
    ))
}

/// The most OPML file the import reads.
const MAX_OPML_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub enum OpmlImportStatus {
    Subscribed,
    Already,
    Failed,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct OpmlImportResult {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
    pub status: OpmlImportStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct OpmlImportResponse {
    pub results: Vec<OpmlImportResult>,
}

/// Subscribes to one feed of an OPML import (Rolling 5, no backlog, no labels).
/// Reports `Already` for a Feed the user has, even one the URL redirects to.
async fn import_feed(state: &AppState, user_id: i64, url: &str) -> OpmlImportResult {
    let mut result = OpmlImportResult {
        url: url.to_string(),
        title: None,
        status: OpmlImportStatus::Failed,
        error: None,
    };
    let outcome: FerrotuneApiResult<OpmlImportStatus> = async {
        if let Some(feed) = podcasts::find_feed_by_url(&state.database, url).await? {
            result.title = feed.title.clone();
            if podcasts::find_subscription(&state.database, user_id, feed.id)
                .await?
                .is_some()
            {
                return Ok(OpmlImportStatus::Already);
            }
        }
        let subscription = subscribe(
            state,
            user_id,
            url,
            PodcastRetention::Rolling,
            Some(5),
            Some(0),
            Vec::new(),
        )
        .await?;
        result.title = podcasts::find_feed_by_id(&state.database, subscription.feed_id)
            .await?
            .and_then(|feed| feed.title);
        Ok(OpmlImportStatus::Subscribed)
    }
    .await;
    match outcome {
        Ok(status) => result.status = status,
        // The URL redirected to a Feed the user already has.
        Err(FerrotuneApiError(Error::Conflict(_))) => result.status = OpmlImportStatus::Already,
        Err(error) => result.error = Some(error.to_string()),
    }
    result
}

/// POST /api/podcasts/opml/import - The OPML file is the body. Feeds are
/// subscribed one at a time; one that fails is reported and the rest go on.
pub async fn import_opml(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    body: Body,
) -> FerrotuneApiResult<Json<OpmlImportResponse>> {
    require_podcast_library(&state, &user).await?;
    let file = axum::body::to_bytes(body, MAX_OPML_BYTES)
        .await
        .map_err(|_| {
            Error::InvalidRequest(format!(
                "The OPML file is larger than {} MB",
                MAX_OPML_BYTES / (1024 * 1024)
            ))
        })?;
    let urls = crate::podcasts::parse_opml(&file).map_err(Error::InvalidRequest)?;
    let mut results = Vec::with_capacity(urls.len());
    for url in urls {
        results.push(import_feed(&state, user.user_id, &url).await);
    }
    Ok(Json(OpmlImportResponse { results }))
}

/// GET /api/podcasts/opml/export - The caller's Subscriptions, Paused included,
/// as an OPML file that `import_opml` reads back.
pub async fn export_opml(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
) -> FerrotuneApiResult<impl IntoResponse> {
    let database = &state.database;
    let mut feeds = Vec::new();
    for subscription in podcasts::list_subscriptions_for_user(database, user.user_id).await? {
        let feed = podcasts::find_feed_by_id(database, subscription.feed_id)
            .await?
            .ok_or_else(|| Error::Database(format!("feed {} missing", subscription.feed_id)))?;
        feeds.push(feed);
    }
    let file = crate::podcasts::write_opml(&feeds)?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/x-opml; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"ferrotune-podcasts.opml\"",
            ),
        ],
        file,
    ))
}

/// PATCH /api/podcasts/subscriptions/{id} - Only the given fields change.
pub async fn update_subscription(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Json(request): Json<UpdatePodcastSubscriptionRequest>,
) -> FerrotuneApiResult<Json<PodcastSubscriptionInfo>> {
    require_podcast_library(&state, &user).await?;
    let database = &state.database;
    let current = find_own_subscription(database, &user, id).await?;

    let current_retention = PodcastRetention::from_db(&current.retention);
    let retention = request.retention.unwrap_or(current_retention);
    // A rolling count carries over only while the retention stays the same.
    let rolling_count = retention_settings(
        retention,
        request.rolling_count.or(current
            .rolling_count
            .filter(|_| retention == current_retention)),
    )?;

    if request
        .backlog_count
        .flatten()
        .is_some_and(|count| count < 0)
    {
        return Err(Error::InvalidRequest("backlogCount must be 0 or more".to_string()).into());
    }
    if request
        .playback_speed
        .is_some_and(|speed| !PLAYBACK_SPEED_RANGE.contains(&speed))
    {
        return Err(
            Error::InvalidRequest("playbackSpeed must be between 0.5 and 3.0".to_string()).into(),
        );
    }
    let labels = request.labels.map(clean_labels);
    podcasts::update_subscription(
        database,
        current.id,
        retention.as_str(),
        rolling_count,
        request.paused,
        labels.as_deref(),
        request.backlog_count,
        request.playback_speed,
    )
    .await?;
    crate::podcasts::refresh_wanted(database, current.feed_id).await?;
    crate::podcasts::spawn_reconcile(database.clone(), current.feed_id);
    let updated = find_own_subscription(database, &user, id).await?;
    Ok(Json(describe(database, updated).await?))
}

/// POST /api/podcasts/subscriptions/{id}/check - Checks the Feed now and
/// reconciles its downloads. Returns the caller's subscription, which may
/// have moved to another Feed if the Feed was merged.
pub async fn check_subscription(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> FerrotuneApiResult<Json<PodcastSubscriptionInfo>> {
    require_podcast_library(&state, &user).await?;
    let database = &state.database;
    let current = find_own_subscription(database, &user, id).await?;
    let http = crate::podcasts::http_client();
    let feed_id = crate::podcasts::sync_and_record(database, &http, current.feed_id).await;
    let updated = podcasts::find_subscription(database, user.user_id, feed_id)
        .await?
        .ok_or_else(|| Error::NotFound(format!("Podcast subscription {id} not found")))?;
    Ok(Json(describe(database, updated).await?))
}

/// DELETE /api/podcasts/subscriptions/{id} - Unsubscribes, discarding the
/// caller's episodes of the feed.
pub async fn delete_subscription(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> FerrotuneApiResult<StatusCode> {
    let subscription = find_own_subscription(&state.database, &user, id).await?;
    podcasts::unsubscribe(&state.database, &subscription).await?;
    crate::podcasts::spawn_reconcile(state.database.clone(), subscription.feed_id);
    Ok(StatusCode::NO_CONTENT)
}

/// One Episode as the caller sees it. `songId` is set only while the caller
/// Wants the Episode, so someone else's copy reads as not downloaded.
#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct PodcastEpisodeView {
    #[ts(type = "number")]
    pub id: i64,
    /// The caller's Subscription the Episode belongs to, for linking to its show.
    #[ts(type = "number")]
    pub subscription_id: i64,
    pub title: String,
    pub show_notes: Option<String>,
    pub artwork_url: Option<String>,
    #[ts(type = "string | null")]
    pub published_at: Option<DateTime<Utc>>,
    #[ts(type = "number | null")]
    pub duration_seconds: Option<i64>,
    #[ts(type = "number | null")]
    pub season: Option<i64>,
    #[ts(type = "number | null")]
    pub episode_number: Option<i64>,
    pub link: Option<String>,
    pub song_id: Option<String>,
    pub started: bool,
    pub played: bool,
    #[ts(type = "number")]
    pub position_ms: i64,
    pub discarded: bool,
    pub fetched: bool,
    /// The caller's Subscription's playback rate for the show.
    pub playback_speed: f64,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct PodcastEpisodesResponse {
    pub episodes: Vec<PodcastEpisodeView>,
    /// Episodes matching the filter, before `limit` and `offset`.
    #[ts(type = "number")]
    pub total: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListPodcastEpisodesParams {
    pub limit: Option<u32>,
    pub offset: Option<u32>,
    pub include_discarded: Option<bool>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct SavePodcastProgressRequest {
    #[ts(type = "number")]
    pub position_ms: i64,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct SetPodcastPlayedRequest {
    pub played: bool,
}

/// The 404 for an Episode the caller cannot see, and for one that does not
/// exist: the same text, so ids cannot be probed.
const EPISODE_NOT_FOUND: &str = "Podcast episode not found";

/// Whether a position is within the last 30 seconds of an Episode of this
/// length (GLOSSARY "Played"). Unknown or zero lengths never count as reached,
/// and nothing counts as listened to at position 0.
fn reaches_end(position_ms: i64, duration_ms: Option<i64>) -> bool {
    position_ms > 0
        && duration_ms.is_some_and(|duration| duration > 0 && position_ms >= duration - 30_000)
}

/// The caller's Subscription to a Feed, Paused included. Other users' read as missing.
async fn find_feed_subscription(
    database: &Database,
    user: &AuthenticatedUser,
    feed_id: i64,
) -> FerrotuneApiResult<PodcastSubscription> {
    podcasts::find_subscription(database, user.user_id, feed_id)
        .await?
        .ok_or_else(|| Error::NotFound(EPISODE_NOT_FOUND.to_string()).into())
}

/// An Episode and the caller's Subscription to its Feed. Without the
/// Subscription the Episode reads as missing.
async fn find_own_episode(
    database: &Database,
    user: &AuthenticatedUser,
    id: i64,
) -> FerrotuneApiResult<(PodcastEpisode, PodcastSubscription)> {
    let episode = podcasts::find_episode_by_id(database, id)
        .await?
        .ok_or_else(|| Error::NotFound(EPISODE_NOT_FOUND.to_string()))?;
    let subscription = find_feed_subscription(database, user, episode.feed_id).await?;
    Ok((episode, subscription))
}

/// Every Episode of the subscription's Feed as its user sees it, newest first.
/// Wanted is decided by the same rule the downloads follow.
async fn episode_views(
    database: &Database,
    subscription: &PodcastSubscription,
) -> FerrotuneApiResult<Vec<PodcastEpisodeView>> {
    let mut episodes = podcasts::list_episodes(database, subscription.feed_id).await?;
    episodes.sort_by_key(|episode| Reverse((crate::podcasts::order_key(episode), episode.id)));
    let states = podcasts::list_user_states_for_feed(database, subscription.feed_id).await?;
    let wanted =
        crate::podcasts::wanted_episode_ids(&episodes, std::slice::from_ref(subscription), &states);
    let own: HashMap<i64, &EpisodeUserState> = states
        .iter()
        .filter(|state| state.user_id == subscription.user_id)
        .map(|state| (state.episode_id, state))
        .collect();

    Ok(episodes
        .into_iter()
        .map(|episode| {
            let state = own.get(&episode.id).copied();
            let position_ms = state.and_then(|s| s.position_ms).unwrap_or(0);
            let played = state.is_some_and(|s| s.played);
            let is_wanted = wanted.contains(&episode.id);
            PodcastEpisodeView {
                id: episode.id,
                subscription_id: subscription.id,
                title: episode.title,
                show_notes: episode.show_notes,
                artwork_url: episode.artwork_url,
                published_at: episode.published_at.map(|at| at.with_timezone(&Utc)),
                duration_seconds: episode.duration_seconds,
                season: episode.season,
                episode_number: episode.episode_number,
                link: episode.link,
                song_id: if is_wanted { episode.song_id } else { None },
                started: !played && position_ms > 0,
                played,
                position_ms,
                discarded: state.is_some_and(|s| s.discarded),
                fetched: state.is_some_and(|s| s.fetched),
                playback_speed: subscription.playback_speed,
            }
        })
        .collect())
}

/// One Episode's view for its subscriber.
async fn episode_view(
    database: &Database,
    subscription: &PodcastSubscription,
    episode_id: i64,
) -> FerrotuneApiResult<PodcastEpisodeView> {
    episode_views(database, subscription)
        .await?
        .into_iter()
        .find(|view| view.id == episode_id)
        .ok_or_else(|| Error::NotFound(EPISODE_NOT_FOUND.to_string()).into())
}

/// GET /api/podcasts/subscriptions/{id}/episodes - Newest first. Discarded
/// Episodes are left out unless `includeDiscarded` is set.
pub async fn list_episodes(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Query(params): Query<ListPodcastEpisodesParams>,
) -> FerrotuneApiResult<Json<PodcastEpisodesResponse>> {
    let database = &state.database;
    let subscription = find_own_subscription(database, &user, id).await?;
    let include_discarded = params.include_discarded.unwrap_or(false);
    let visible: Vec<PodcastEpisodeView> = episode_views(database, &subscription)
        .await?
        .into_iter()
        .filter(|episode| include_discarded || !episode.discarded)
        .collect();
    let total = visible.len() as i64;
    let episodes = visible
        .into_iter()
        .skip(params.offset.unwrap_or(0) as usize)
        .take(params.limit.unwrap_or(50).min(500) as usize)
        .collect();
    Ok(Json(PodcastEpisodesResponse { episodes, total }))
}

/// How far back a New Episode's publish date may be (GLOSSARY "New Episode").
const NEW_EPISODE_DAYS: i64 = 30;

/// Whether the Episode counts as New for its subscriber: published within
/// `NEW_EPISODE_DAYS` of `now`, not Played and not Discarded.
fn is_new_episode(episode: &PodcastEpisodeView, now: DateTime<Utc>) -> bool {
    !episode.played
        && !episode.discarded
        && episode
            .published_at
            .is_some_and(|at| now - at <= chrono::Duration::days(NEW_EPISODE_DAYS))
}

/// GET /api/podcasts/new-episodes - The caller's New Episodes across all
/// their Subscriptions, newest first.
// shortcut: builds every Subscription's full Episode list per call, fine for tens of shows; move the filter into SQL if it gets slow.
pub async fn list_new_episodes(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Query(params): Query<ListPodcastEpisodesParams>,
) -> FerrotuneApiResult<Json<PodcastEpisodesResponse>> {
    let database = &state.database;
    let now = Utc::now();
    let mut new = Vec::new();
    for subscription in podcasts::list_subscriptions_for_user(database, user.user_id).await? {
        new.extend(
            episode_views(database, &subscription)
                .await?
                .into_iter()
                .filter(|episode| is_new_episode(episode, now)),
        );
    }
    new.sort_by_key(|episode| Reverse((episode.published_at, episode.id)));
    let total = new.len() as i64;
    let episodes = new
        .into_iter()
        .skip(params.offset.unwrap_or(0) as usize)
        .take(params.limit.unwrap_or(50).min(500) as usize)
        .collect();
    Ok(Json(PodcastEpisodesResponse { episodes, total }))
}

/// POST /api/podcasts/episodes/{id}/fetch - Lifts the caller's own Discard and
/// downloads the Episode now unless a copy exists. Returns once it is there.
pub async fn fetch_episode(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> FerrotuneApiResult<Json<PodcastEpisodeView>> {
    require_podcast_library(&state, &user).await?;
    let database = &state.database;
    let (episode, subscription) = find_own_episode(database, &user, id).await?;
    podcasts::update_episode_state(
        database,
        user.user_id,
        episode.id,
        EpisodeStateChange {
            fetched: Some(true),
            discarded: Some(false),
            ..Default::default()
        },
    )
    .await?;
    crate::podcasts::refresh_wanted(database, episode.feed_id).await?;
    if episode.song_id.is_some() {
        // A copy exists, so there is nothing to wait for.
        crate::podcasts::spawn_reconcile(database.clone(), episode.feed_id);
    } else {
        // A task of its own, so the download finishes even if the client stops waiting.
        let download = tokio::spawn({
            let database = database.clone();
            async move { crate::podcasts::fetch_now(&database, episode.id).await }
        });
        let failure = match download.await {
            Ok(Ok(())) => "the Episode was not stored".to_string(),
            Ok(Err(error)) => crate::podcasts::redact_urls(&error),
            Err(error) => error.to_string(),
        };
        let still_missing = podcasts::find_episode_by_id(database, episode.id)
            .await?
            .is_some_and(|episode| episode.song_id.is_none());
        if still_missing {
            tracing::warn!("Podcast episode {} download failed: {failure}", episode.id);
            // Subscribers can read the same text as the subscription's last error.
            return Err(Error::BadGateway(format!("Download failed: {failure}")).into());
        }
    }
    Ok(Json(
        episode_view(database, &subscription, episode.id).await?,
    ))
}

/// POST /api/podcasts/episodes/{id}/discard - Hides the Episode from the caller
/// and drops their fetch. The file goes once no subscriber Wants it.
pub async fn discard_episode(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> FerrotuneApiResult<StatusCode> {
    let database = &state.database;
    let (episode, _) = find_own_episode(database, &user, id).await?;
    podcasts::update_episode_state(
        database,
        user.user_id,
        episode.id,
        EpisodeStateChange {
            discarded: Some(true),
            fetched: Some(false),
            ..Default::default()
        },
    )
    .await?;
    crate::podcasts::refresh_wanted(database, episode.feed_id).await?;
    crate::podcasts::spawn_reconcile(database.clone(), episode.feed_id);
    Ok(StatusCode::NO_CONTENT)
}

/// PUT /api/podcasts/episodes/{id}/progress - Saves the resume position. Marks
/// the Episode played when the position is within its last 30 seconds.
pub async fn save_progress(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Json(request): Json<SavePodcastProgressRequest>,
) -> FerrotuneApiResult<Json<PodcastEpisodeView>> {
    let database = &state.database;
    let (episode, subscription) = find_own_episode(database, &user, id).await?;
    if request.position_ms < 0 {
        return Err(Error::InvalidRequest("positionMs must be 0 or more".to_string()).into());
    }
    // The Song's length counts when the feed gave none.
    let duration_seconds = match (episode.duration_seconds, &episode.song_id) {
        (Some(seconds), _) => Some(seconds),
        (None, Some(song_id)) => podcasts::find_song_duration_seconds(database, song_id).await?,
        (None, None) => None,
    };
    let duration_ms = duration_seconds.map(|seconds| seconds.saturating_mul(1000));
    let played = reaches_end(request.position_ms, duration_ms).then_some(true);
    podcasts::update_episode_state(
        database,
        user.user_id,
        episode.id,
        EpisodeStateChange {
            position_ms: Some(request.position_ms),
            played,
            ..Default::default()
        },
    )
    .await?;
    if played.is_some() {
        // A played Episode is no longer Started, so its file may now be unwanted.
        crate::podcasts::refresh_wanted(database, episode.feed_id).await?;
        crate::podcasts::spawn_reconcile(database.clone(), episode.feed_id);
    }
    Ok(Json(
        episode_view(database, &subscription, episode.id).await?,
    ))
}

/// PUT /api/podcasts/episodes/{id}/played - Marks or unmarks the Episode as
/// played. The resume position stays.
pub async fn set_played(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Json(request): Json<SetPodcastPlayedRequest>,
) -> FerrotuneApiResult<Json<PodcastEpisodeView>> {
    let database = &state.database;
    let (episode, subscription) = find_own_episode(database, &user, id).await?;
    podcasts::update_episode_state(
        database,
        user.user_id,
        episode.id,
        EpisodeStateChange {
            played: Some(request.played),
            ..Default::default()
        },
    )
    .await?;
    // Marking changes what the Episode's subscribers Want, so the file may go or come.
    crate::podcasts::refresh_wanted(database, episode.feed_id).await?;
    crate::podcasts::spawn_reconcile(database.clone(), episode.feed_id);
    Ok(Json(
        episode_view(database, &subscription, episode.id).await?,
    ))
}

/// GET /api/podcasts/songs/{song_id}/episode - The Episode behind a Podcast
/// Library Song, for a player to resume and report progress.
pub async fn get_song_episode(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(song_id): Path<String>,
) -> FerrotuneApiResult<Json<PodcastEpisodeView>> {
    let database = &state.database;
    let episode = podcasts::find_episode_by_song_id(database, &song_id)
        .await?
        .ok_or_else(|| Error::NotFound(EPISODE_NOT_FOUND.to_string()))?;
    let subscription = find_feed_subscription(database, &user, episode.feed_id).await?;
    Ok(Json(
        episode_view(database, &subscription, episode.id).await?,
    ))
}

#[derive(Debug, Deserialize)]
pub struct PodcastSearchParams {
    pub q: String,
}

/// GET /api/podcasts/directory/search?q= - Shows in the Podcast Directory.
pub async fn search_directory(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Query(params): Query<PodcastSearchParams>,
) -> FerrotuneApiResult<Json<Vec<crate::podcasts::DirectoryShow>>> {
    require_podcast_library(&state, &user).await?;
    let term = params.q.trim();
    if term.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let credentials = caller_podcast_index_credentials(&state, &user).await?;
    let http = crate::podcasts::http_client();
    let shows = crate::podcasts::search_directory(
        &http,
        &state.config.podcasts,
        credentials.as_ref(),
        term,
    )
    .await
    .map_err(Error::BadGateway)?;
    Ok(Json(shows))
}

/// GET /api/podcasts/directory/people?q= - Episodes featuring a person. Needs
/// the caller's Podcast Index credentials, so without them this is a 404 that
/// clients use to hide the feature (`personSearch` on the subscriptions listing).
pub async fn search_people(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Query(params): Query<PodcastSearchParams>,
) -> FerrotuneApiResult<Json<Vec<crate::podcasts::PersonEpisode>>> {
    let Some(credentials) = caller_podcast_index_credentials(&state, &user).await? else {
        return Err(Error::NotFound("Podcast person search isn't configured".to_string()).into());
    };
    require_podcast_library(&state, &user).await?;
    let term = params.q.trim();
    if term.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let http = crate::podcasts::http_client();
    let people = crate::podcasts::search_people(&http, &state.config.podcasts, &credentials, term)
        .await
        .map_err(Error::BadGateway)?;
    Ok(Json(people))
}

/// GET /api/podcasts/search?q= - Episodes of the caller's own Subscriptions
/// whose title or Show Notes contain `q`, newest first, at most 50.
pub async fn search_episodes(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Query(params): Query<PodcastSearchParams>,
) -> FerrotuneApiResult<Json<Vec<PodcastEpisodeView>>> {
    let database = &state.database;
    let term = params.q.trim();
    if term.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let matches =
        podcasts::search_episodes_for_user(database, user.user_id, term, SEARCH_LIMIT).await?;
    // shortcut: builds every episode view of each matched feed to pick out the matches; fine at current sizes, query the matches' state directly if feeds grow large.
    let matched: HashSet<i64> = matches.iter().map(|episode| episode.id).collect();
    let mut views: HashMap<i64, PodcastEpisodeView> = HashMap::new();
    let feed_ids: HashSet<i64> = matches.iter().map(|episode| episode.feed_id).collect();
    for feed_id in feed_ids {
        let subscription = find_feed_subscription(database, &user, feed_id).await?;
        for view in episode_views(database, &subscription).await? {
            if matched.contains(&view.id) {
                views.insert(view.id, view);
            }
        }
    }
    let episodes = matches
        .iter()
        .filter_map(|episode| views.remove(&episode.id))
        .collect();
    Ok(Json(episodes))
}

/// Most Episodes one Show Notes search returns.
const SEARCH_LIMIT: u64 = 50;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_needs_a_rolling_count_only_when_rolling() {
        use PodcastRetention::{Archive, Rolling};
        assert_eq!(retention_settings(Archive, None).unwrap(), None);
        assert!(retention_settings(Archive, Some(5)).is_err());
        assert_eq!(retention_settings(Rolling, Some(5)).unwrap(), Some(5));
        assert!(retention_settings(Rolling, None).is_err());
        assert!(retention_settings(Rolling, Some(0)).is_err());
    }

    #[test]
    fn new_episodes_are_recent_unplayed_and_kept() {
        let now = Utc::now();
        let episode = |days_ago: Option<i64>, played: bool, discarded: bool| PodcastEpisodeView {
            id: 1,
            subscription_id: 1,
            title: String::new(),
            show_notes: None,
            artwork_url: None,
            published_at: days_ago.map(|days| now - chrono::Duration::days(days)),
            duration_seconds: None,
            season: None,
            episode_number: None,
            link: None,
            song_id: None,
            started: false,
            played,
            position_ms: 0,
            discarded,
            fetched: false,
            playback_speed: 1.0,
        };
        assert!(is_new_episode(&episode(Some(0), false, false), now));
        assert!(is_new_episode(&episode(Some(30), false, false), now));
        assert!(!is_new_episode(&episode(Some(31), false, false), now));
        assert!(!is_new_episode(&episode(None, false, false), now));
        assert!(!is_new_episode(&episode(Some(1), true, false), now));
        assert!(!is_new_episode(&episode(Some(1), false, true), now));
    }

    #[test]
    fn played_is_marked_within_the_last_thirty_seconds() {
        assert!(reaches_end(90_000, Some(120_000)));
        assert!(!reaches_end(89_999, Some(120_000)));
        assert!(!reaches_end(0, None));
        assert!(!reaches_end(0, Some(0)));
        // A short Song's start is still not played.
        assert!(!reaches_end(0, Some(20_000)));
    }

    #[test]
    fn labels_are_trimmed_and_deduplicated() {
        let labels = clean_labels(vec![
            " news ".to_string(),
            "".to_string(),
            "tech".to_string(),
            "news".to_string(),
            "   ".to_string(),
        ]);
        assert_eq!(labels, ["news", "tech"]);
    }
}
