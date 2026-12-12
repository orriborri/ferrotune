//! Podcast subscription endpoints (admin only), prototype until the Podcast
//! Library and per-user subscriptions land. Feeds are stored, not downloaded.

use crate::api::auth::FerrotuneAuthenticatedUser as AuthenticatedUser;
use crate::api::users::require_admin;
use crate::api::AppState;
use crate::db::repo::podcasts::{self, PodcastFeed};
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

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct PodcastFeedsResponse {
    pub feeds: Vec<PodcastFeedInfo>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct PodcastFeedInfo {
    #[ts(type = "number")]
    pub id: i64,
    pub url: String,
    pub title: Option<String>,
    #[ts(type = "string | null")]
    pub last_checked_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
}

impl From<PodcastFeed> for PodcastFeedInfo {
    fn from(feed: PodcastFeed) -> Self {
        Self {
            id: feed.id,
            url: feed.url,
            title: feed.title,
            last_checked_at: feed.last_checked_at.map(|at| at.with_timezone(&Utc)),
            last_error: feed.last_error,
        }
    }
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../client/src/lib/api/generated/")]
pub struct CreatePodcastFeedRequest {
    pub url: String,
}

/// GET /api/podcasts/feeds
pub async fn list_feeds(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
) -> FerrotuneApiResult<Json<PodcastFeedsResponse>> {
    require_admin(&user)?;
    let feeds = podcasts::list_feeds(&state.database).await?;
    Ok(Json(PodcastFeedsResponse {
        feeds: feeds.into_iter().map(Into::into).collect(),
    }))
}

/// POST /api/podcasts/feeds - Subscribe; the feed is fetched once to validate
/// it, then its episodes are synced in the background.
pub async fn create_feed(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreatePodcastFeedRequest>,
) -> FerrotuneApiResult<impl IntoResponse> {
    require_admin(&user)?;
    let url = request.url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(Error::InvalidRequest("Feed URL must be http(s)".to_string()).into());
    }
    if podcasts::find_feed_by_url(&state.database, url)
        .await?
        .is_some()
    {
        return Err(Error::Conflict(format!("Already subscribed to {url}")).into());
    }

    let http = crate::podcasts::http_client();
    let parsed = crate::podcasts::fetch_feed(&http, url)
        .await
        .map_err(Error::InvalidRequest)?;
    let feed = podcasts::upsert_feed_metadata(&state.database, url, &parsed).await?;

    let database = state.database.clone();
    let background_feed = feed.clone();
    tokio::spawn(async move {
        crate::podcasts::sync_and_record(&database, &http, &background_feed).await;
    });

    Ok((StatusCode::CREATED, Json(PodcastFeedInfo::from(feed))))
}

/// DELETE /api/podcasts/feeds/{id}
pub async fn delete_feed(
    user: AuthenticatedUser,
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> FerrotuneApiResult<StatusCode> {
    require_admin(&user)?;
    if !podcasts::delete_feed(&state.database, id).await? {
        return Err(Error::NotFound(format!("Podcast feed {id} not found")).into());
    }
    Ok(StatusCode::NO_CONTENT)
}
