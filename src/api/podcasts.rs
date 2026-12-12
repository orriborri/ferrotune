//! Podcast subscription endpoints. Subscribing and changing a Subscription
//! need the Podcast Library to be chosen and accessible to the caller; listing
//! and unsubscribing do not. Other users' subscriptions read as missing.

use crate::api::auth::FerrotuneAuthenticatedUser as AuthenticatedUser;
use crate::api::server_config::podcast_library_folder;
use crate::api::AppState;
use crate::db::repo::podcasts::{self, PodcastFeed, PodcastSubscription};
use crate::db::repo::users as users_repo;
use crate::db::Database;
use crate::error::{Error, FerrotuneApiResult};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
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

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct PodcastSubscriptionsResponse {
    pub subscriptions: Vec<PodcastSubscriptionInfo>,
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
}

/// Guards subscribing and changing subscriptions: 409 while no Podcast Library
/// is chosen, 403 when the caller cannot access it. Listing and unsubscribing
/// stay open, so a user who lost access can still manage what they have.
async fn require_podcast_library(
    state: &AppState,
    user: &AuthenticatedUser,
) -> FerrotuneApiResult<()> {
    let Some(folder_id) = podcast_library_folder(&state.database).await else {
        return Err(Error::Conflict("The Podcast Library isn't chosen yet".to_string()).into());
    };
    let folder_ids =
        users_repo::get_enabled_accessible_music_folder_ids(&state.database, user.user_id).await?;
    if !folder_ids.contains(&folder_id) {
        return Err(Error::Forbidden("No access to the Podcast Library".to_string()).into());
    }
    Ok(())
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
    let mut subscriptions = Vec::new();
    for subscription in podcasts::list_subscriptions_for_user(&state.database, user.user_id).await?
    {
        subscriptions.push(describe(&state.database, subscription).await?);
    }
    Ok(Json(PodcastSubscriptionsResponse { subscriptions }))
}

/// POST /api/podcasts/subscriptions - The feed is fetched once to validate it,
/// and its episodes are stored from that fetch.
pub async fn create_subscription(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreatePodcastSubscriptionRequest>,
) -> FerrotuneApiResult<impl IntoResponse> {
    require_podcast_library(&state, &user).await?;
    let database = &state.database;
    let url = request.url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(Error::InvalidRequest("Feed URL must be http(s)".to_string()).into());
    }
    let rolling_count = retention_settings(request.retention, request.rolling_count)?;
    if request.backlog_count.is_some_and(|count| count < 0) {
        return Err(Error::InvalidRequest("backlogCount must be 0 or more".to_string()).into());
    }

    let http = crate::podcasts::http_client();
    let feed = crate::podcasts::add_feed(database, &http, url)
        .await
        .map_err(Error::InvalidRequest)?;
    if podcasts::find_subscription(database, user.user_id, feed.id)
        .await?
        .is_some()
    {
        return Err(Error::Conflict(format!("Already subscribed to {url}")).into());
    }
    podcasts::record_check(database, feed.id, None).await?;
    let subscription = podcasts::create_subscription(
        database,
        user.user_id,
        feed.id,
        request.retention.as_str(),
        rolling_count,
        request.backlog_count,
        &clean_labels(request.labels.unwrap_or_default()),
    )
    .await?;
    crate::podcasts::spawn_reconcile(database.clone(), feed.id);

    Ok((
        StatusCode::CREATED,
        Json(describe(database, subscription).await?),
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

    let labels = request.labels.map(clean_labels);
    podcasts::update_subscription(
        database,
        current.id,
        retention.as_str(),
        rolling_count,
        request.paused,
        labels.as_deref(),
    )
    .await?;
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
