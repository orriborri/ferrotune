//! Podcast subscriptions end to end: a local HTTP server serves RSS feeds;
//! subscribing stores the feed and its episodes, and the background check
//! records when it ran.

mod common;

use common::{TestServer, TestServerConfig};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Feeds and redirects the local feed server serves, by path. Tests change them
/// to publish episodes or move a feed.
#[derive(Default)]
struct Routes {
    feeds: HashMap<String, String>,
    /// Status line and target, by path.
    redirects: HashMap<String, (&'static str, String)>,
    /// JSON bodies, by path and query as the request line has them.
    json: HashMap<String, String>,
    /// Audio bodies, by path; served as `audio/mpeg`.
    audio: HashMap<String, Vec<u8>>,
}

/// A request's path (with query) and its headers.
type RequestHead = (String, Vec<(String, String)>);

/// A local HTTP server for feeds and the podcast directories. Serves published
/// feeds, redirects, JSON responses, `.mp3` paths (the `simple.mp3` fixture),
/// `/huge` (over the feed size cap), `/stuck.mp3` (a download that never ends)
/// and 404s for anything else.
struct FeedServer {
    base: String,
    routes: Arc<Mutex<Routes>>,
    /// Each request's path (with query) and headers, in arrival order.
    requests: Arc<Mutex<Vec<RequestHead>>>,
}

impl FeedServer {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn publish(&self, path: &str, xml: String) {
        self.routes
            .lock()
            .unwrap()
            .feeds
            .insert(path.to_string(), xml);
    }

    fn unpublish(&self, path: &str) {
        self.routes.lock().unwrap().feeds.remove(path);
    }

    fn respond_json(&self, path: &str, body: Value) {
        self.routes
            .lock()
            .unwrap()
            .json
            .insert(path.to_string(), body.to_string());
    }

    fn was_asked_for(&self, path: &str) -> bool {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .any(|(seen, _)| seen == path)
    }

    /// The headers of the latest request for `path` (with query), by lowercase name.
    fn last_headers(&self, path: &str) -> HashMap<String, String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(seen, _)| seen == path)
            .expect("the request reached the feed server")
            .1
            .iter()
            .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
            .collect()
    }

    fn redirect(&self, from: &str, to: &str) {
        self.redirect_with(from, to, "301 Moved Permanently");
    }

    fn redirect_with(&self, from: &str, to: &str, status: &'static str) {
        self.routes
            .lock()
            .unwrap()
            .redirects
            .insert(from.to_string(), (status, self.url(to)));
    }
}

/// An RSS feed for `show` by "Test Author", with `(title, day of December 2025,
/// audio path)` episodes. Each episode's guid is its audio URL, so the same
/// audio path in two feeds is the same episode.
fn show_xml(
    base: &str,
    show: &str,
    episodes: &[(&str, u32, &str)],
    new_feed_url: Option<&str>,
) -> String {
    let items: String = episodes
        .iter()
        .map(|(title, day, path)| {
            format!(
                r#"<item><title>{title}</title><pubDate>{day:02} Dec 2025 10:00:00 GMT</pubDate><enclosure url="{base}{path}" type="audio/mpeg" length="1"/></item>"#
            )
        })
        .collect();
    let new_feed = new_feed_url
        .map(|url| format!("<itunes:new-feed-url>{url}</itunes:new-feed-url>"))
        .unwrap_or_default();
    format!(
        r#"<?xml version="1.0"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
  <channel>
    <title>{show}</title>
    <itunes:author>Test Author</itunes:author>
    {new_feed}
    {items}
  </channel>
</rss>"#
    )
}

/// The two-episode show served at `/feed.xml` from the start.
fn default_show(base: &str) -> String {
    show_xml(
        base,
        "Test Show",
        &[
            ("Episode One", 1, "/episode-1.mp3"),
            ("Episode Two", 2, "/episode-2.mp3"),
        ],
        None,
    )
}

fn spawn_feed_server() -> FeedServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let routes = Arc::new(Mutex::new(Routes::default()));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let server = FeedServer {
        base: base.clone(),
        routes: routes.clone(),
        requests: requests.clone(),
    };
    server.publish("/feed.xml", default_show(&base));
    let audio = std::fs::read(common::fixtures_dir().join("music/simple.mp3")).unwrap();
    let huge = vec![b'x'; 21 * 1024 * 1024];
    std::thread::spawn(move || {
        let mut stuck = Vec::new();
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(&stream);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let path = request_line.split(' ').nth(1).unwrap_or("").to_string();
            let mut request_headers = Vec::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line.trim_end().is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    request_headers.push((name.trim().to_string(), value.trim().to_string()));
                }
            }
            requests
                .lock()
                .unwrap()
                .push((path.clone(), request_headers));
            if path == "/stuck.mp3" {
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: 1000000\r\n\r\n"
                );
                stuck.push(stream);
                continue;
            }
            let (status, headers, content_type, body): (&str, String, &str, Vec<u8>) = {
                let routes = routes.lock().unwrap();
                if let Some((status, to)) = routes.redirects.get(&path) {
                    (
                        *status,
                        format!("Location: {to}\r\n"),
                        "text/html",
                        Vec::new(),
                    )
                } else if let Some(json) = routes.json.get(&path) {
                    (
                        "200 OK",
                        String::new(),
                        "application/json",
                        json.clone().into_bytes(),
                    )
                } else if let Some(xml) = routes.feeds.get(&path) {
                    (
                        "200 OK",
                        String::new(),
                        "application/rss+xml",
                        xml.clone().into_bytes(),
                    )
                } else if path == "/huge" {
                    ("200 OK", String::new(), "application/rss+xml", huge.clone())
                } else if let Some(audio) = routes.audio.get(&path) {
                    ("200 OK", String::new(), "audio/mpeg", audio.clone())
                } else if path.ends_with(".mp3") {
                    ("200 OK", String::new(), "audio/mpeg", audio.clone())
                } else {
                    (
                        "404 Not Found",
                        String::new(),
                        "text/html",
                        b"<html>nope</html>".to_vec(),
                    )
                }
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\n{headers}Content-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    server
}

/// A JSON API client for one user of the server.
struct Api<'a> {
    server: &'a TestServer,
    client: reqwest::blocking::Client,
    username: String,
    password: String,
}

impl Api<'_> {
    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::blocking::RequestBuilder {
        self.client
            .request(method, self.server.api_url(path))
            .basic_auth(&self.username, Some(&self.password))
    }

    fn get(&self, path: &str) -> reqwest::blocking::Response {
        self.request(reqwest::Method::GET, path).send().unwrap()
    }

    fn post(&self, path: &str, body: Value) -> reqwest::blocking::Response {
        self.request(reqwest::Method::POST, path)
            .json(&body)
            .send()
            .unwrap()
    }

    fn patch(&self, path: &str, body: Value) -> reqwest::blocking::Response {
        self.request(reqwest::Method::PATCH, path)
            .json(&body)
            .send()
            .unwrap()
    }

    fn put(&self, path: &str, body: Value) -> reqwest::blocking::Response {
        self.request(reqwest::Method::PUT, path)
            .json(&body)
            .send()
            .unwrap()
    }

    fn delete(&self, path: &str) -> reqwest::blocking::Response {
        self.request(reqwest::Method::DELETE, path).send().unwrap()
    }

    /// Creates a user with access to every music folder and returns its id.
    fn create_user(&self, username: &str) -> i64 {
        let created = self.post(
            "users",
            json!({ "username": username, "password": "secret-pass", "isAdmin": false, "libraryAccess": [] }),
        );
        assert_eq!(created.status(), 201);
        created.json::<Value>().unwrap()["id"].as_i64().unwrap()
    }

    fn as_user(&self, username: &str) -> Api<'_> {
        Api {
            server: self.server,
            client: self.client.clone(),
            username: username.to_string(),
            password: "secret-pass".to_string(),
        }
    }
}

fn admin_api(server: &TestServer) -> Api<'_> {
    Api {
        server,
        client: reqwest::blocking::Client::new(),
        username: server.admin_user.clone(),
        password: server.admin_password.clone(),
    }
}

/// Runs a SQL query against the test database and returns its first column of
/// the first row as an integer, or `None` for no rows.
fn sql_scalar(server: &TestServer, sql: &str) -> Option<i64> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", server.db_path.display()))
                .await
                .unwrap();
            let row: Option<(i64,)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
                .fetch_optional(&pool)
                .await
                .unwrap();
            pool.close().await;
            row.map(|(value,)| value)
        })
}

fn sql_execute(server: &TestServer, sql: &str) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", server.db_path.display()))
                .await
                .unwrap();
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(&pool)
                .await
                .unwrap();
            pool.close().await;
        });
}

/// A new, empty music folder in the temp dir, so downloads never land in tests/fixtures.
fn temp_music_folder(api: &Api, name: &str) -> i64 {
    let dir = std::env::temp_dir().join(format!("podcast-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let folder: Value = api
        .post(
            "music-folders",
            json!({ "name": "Podcasts", "path": dir.display().to_string() }),
        )
        .json()
        .unwrap();
    folder["id"].as_i64().unwrap()
}

fn choose_podcast_library(api: &Api, folder_id: i64) {
    let updated = api.put("config", json!({ "podcastLibraryFolderId": folder_id }));
    assert_eq!(updated.status(), 200);
}

#[test]
fn podcasts_are_off_until_an_admin_chooses_a_library_the_user_can_access() {
    let feed_url = spawn_feed_server().url("/feed.xml");
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let folder_id = temp_music_folder(&admin, "off-until-chosen");
    let user_id = admin.create_user("podcast-listener");
    let listener = admin.as_user("podcast-listener");
    let admin_id = sql_scalar(
        &server,
        &format!(
            "SELECT id FROM users WHERE username = '{}'",
            server.admin_user
        ),
    )
    .unwrap();

    // Unset: subscribing says so, for admins and users alike.
    assert_eq!(admin.get("podcasts/subscriptions").status(), 200);
    assert_eq!(
        admin
            .post(
                "podcasts/subscriptions",
                json!({ "url": feed_url, "retention": "archive" })
            )
            .status(),
        409
    );
    assert_eq!(
        listener
            .post(
                "podcasts/subscriptions",
                json!({ "url": feed_url, "retention": "archive" })
            )
            .status(),
        409
    );

    // Only an admin chooses it, and it must be an existing music folder.
    assert_eq!(
        listener
            .put("config", json!({ "podcastLibraryFolderId": folder_id }))
            .status(),
        403
    );
    assert_eq!(
        admin
            .put("config", json!({ "podcastLibraryFolderId": 999_999 }))
            .status(),
        400
    );
    let config: Value = admin.get("config").json().unwrap();
    assert!(config["podcastLibraryFolderId"].is_null());
    choose_podcast_library(&admin, folder_id);
    let config: Value = admin.get("config").json().unwrap();
    assert_eq!(config["podcastLibraryFolderId"], folder_id);

    // Both subscribe while they have access.
    let listener_sub = listener
        .post(
            "podcasts/subscriptions",
            json!({ "url": feed_url, "retention": "archive" }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let admin_sub = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feed_url, "retention": "archive" }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();

    // Lost access: subscribing and changing are refused, but listing and
    // unsubscribing their own still work.
    assert!(admin
        .put(
            &format!("users/{user_id}/library-access"),
            json!({ "folderIds": [] })
        )
        .status()
        .is_success());
    assert_eq!(
        listener
            .post(
                "podcasts/subscriptions",
                json!({ "url": feed_url, "retention": "archive" })
            )
            .status(),
        403
    );
    let listed: Value = listener.get("podcasts/subscriptions").json().unwrap();
    assert_eq!(listed["subscriptions"][0]["id"], listener_sub);
    assert_eq!(
        listener
            .patch(
                &format!("podcasts/subscriptions/{listener_sub}"),
                json!({ "paused": true })
            )
            .status(),
        403
    );
    assert_eq!(
        listener
            .delete(&format!("podcasts/subscriptions/{listener_sub}"))
            .status(),
        204
    );

    // An admin without an access row is held to the same rule.
    assert!(admin
        .put(
            &format!("users/{admin_id}/library-access"),
            json!({ "folderIds": [] })
        )
        .status()
        .is_success());
    assert_eq!(
        admin
            .post(
                "podcasts/subscriptions",
                json!({ "url": feed_url, "retention": "archive" })
            )
            .status(),
        403
    );
    assert_eq!(
        admin
            .patch(
                &format!("podcasts/subscriptions/{admin_sub}"),
                json!({ "paused": true })
            )
            .status(),
        403
    );
}

#[test]
fn a_podcast_library_that_is_deleted_or_disabled_counts_as_unset() {
    let feed_url = spawn_feed_server().url("/feed.xml");
    let temp_library = std::env::temp_dir().join(format!("podcast-library-{}", std::process::id()));
    std::fs::create_dir_all(&temp_library).unwrap();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let folder: Value = admin
        .post(
            "music-folders",
            json!({ "name": "Podcasts", "path": temp_library.display().to_string() }),
        )
        .json()
        .unwrap();
    let folder_id = folder["id"].as_i64().unwrap();
    choose_podcast_library(&admin, folder_id);
    let subscription = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feed_url, "retention": "archive" }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();

    // Disabled: 409 for everything that needs the library, and the setting reads as unset.
    let disabled = admin.patch(
        &format!("music-folders/{folder_id}"),
        json!({ "enabled": false }),
    );
    assert!(disabled.status().is_success());
    let config: Value = admin.get("config").json().unwrap();
    assert!(config["podcastLibraryFolderId"].is_null());
    assert_eq!(
        admin
            .post(
                "podcasts/subscriptions",
                json!({ "url": feed_url, "retention": "archive" })
            )
            .status(),
        409
    );
    assert_eq!(
        admin
            .patch(
                &format!("podcasts/subscriptions/{subscription}"),
                json!({ "paused": true })
            )
            .status(),
        409
    );
    // Listing and unsubscribing still work while it is unset.
    let listed: Value = admin.get("podcasts/subscriptions").json().unwrap();
    assert_eq!(listed["subscriptions"][0]["id"], subscription);
    assert_eq!(
        admin
            .put("config", json!({ "podcastLibraryFolderId": folder_id }))
            .status(),
        400
    );

    // Enabled again: the same setting works again.
    assert!(admin
        .patch(
            &format!("music-folders/{folder_id}"),
            json!({ "enabled": true })
        )
        .status()
        .is_success());
    let config: Value = admin.get("config").json().unwrap();
    assert_eq!(config["podcastLibraryFolderId"], folder_id);

    // Deleted: unset again, and the subscription can still be removed.
    assert!(admin
        .delete(&format!("music-folders/{folder_id}"))
        .status()
        .is_success());
    let config: Value = admin.get("config").json().unwrap();
    assert!(config["podcastLibraryFolderId"].is_null());
    assert_eq!(
        admin
            .post(
                "podcasts/subscriptions",
                json!({ "url": feed_url, "retention": "archive" })
            )
            .status(),
        409
    );
    assert_eq!(
        admin
            .delete(&format!("podcasts/subscriptions/{subscription}"))
            .status(),
        204
    );
    let _ = std::fs::remove_dir_all(&temp_library);
}

#[test]
fn subscriptions_validate_retention_and_stay_per_user() {
    let feed_base = spawn_feed_server().base;
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    choose_podcast_library(&admin, temp_music_folder(&admin, "subscriptions"));
    admin.create_user("subscriber-b");
    let user_b = admin.as_user("subscriber-b");
    let feed_url = format!("{feed_base}/feed.xml");

    assert_eq!(
        admin
            .post(
                "podcasts/subscriptions",
                json!({ "url": format!("{feed_base}/nope"), "retention": "archive" })
            )
            .status(),
        400
    );
    // Over the feed size cap: refused with the cap's own message, not parsed.
    let huge = admin.post(
        "podcasts/subscriptions",
        json!({ "url": format!("{feed_base}/huge"), "retention": "archive" }),
    );
    assert_eq!(huge.status(), 400);
    let message: Value = huge.json().unwrap();
    assert!(
        message["error"].as_str().unwrap().contains("larger than"),
        "{message}"
    );
    assert_eq!(
        admin
            .post(
                "podcasts/subscriptions",
                json!({ "url": "ftp://example.com/feed.xml", "retention": "archive" })
            )
            .status(),
        400
    );
    for body in [
        json!({ "url": feed_url, "retention": "rolling" }),
        json!({ "url": feed_url, "retention": "rolling", "rollingCount": 0 }),
        json!({ "url": feed_url, "retention": "archive", "rollingCount": 3 }),
        json!({ "url": feed_url, "retention": "archive", "backlogCount": -1 }),
    ] {
        assert_eq!(admin.post("podcasts/subscriptions", body).status(), 400);
    }

    let created = admin.post(
        "podcasts/subscriptions",
        json!({
            "url": feed_url,
            "retention": "archive",
            "backlogCount": null,
            "labels": [" news ", "news", ""],
        }),
    );
    assert_eq!(created.status(), 201);
    let created: Value = created.json().unwrap();
    assert_eq!(created["url"], feed_url);
    assert_eq!(created["title"], "Test Show");
    assert_eq!(created["author"], "Test Author");
    assert_eq!(created["retention"], "archive");
    assert!(created["rollingCount"].is_null());
    assert!(created["backlogCount"].is_null());
    assert_eq!(created["labels"], json!(["news"]));
    assert_eq!(created["paused"], false);
    // The check is recorded by the create itself, with no error.
    assert!(!created["lastCheckedAt"].is_null());
    assert!(created["lastError"].is_null());
    let subscription_a = created["id"].as_i64().unwrap();

    // Both episodes are stored with the feed.
    assert_eq!(
        sql_scalar(&server, "SELECT COUNT(*) FROM podcast_episodes"),
        Some(2)
    );

    assert_eq!(
        admin
            .post(
                "podcasts/subscriptions",
                json!({ "url": feed_url, "retention": "archive" })
            )
            .status(),
        409
    );

    // User B may follow the same feed with their own subscription and retention.
    let b_created = user_b.post(
        "podcasts/subscriptions",
        json!({ "url": feed_url, "retention": "rolling", "rollingCount": 5, "backlogCount": 1 }),
    );
    assert_eq!(b_created.status(), 201);
    let subscription_b = b_created.json::<Value>().unwrap()["id"].as_i64().unwrap();
    assert_ne!(subscription_a, subscription_b);
    let b_list: Value = user_b.get("podcasts/subscriptions").json().unwrap();
    assert_eq!(b_list["subscriptions"].as_array().unwrap().len(), 1);
    assert_eq!(b_list["subscriptions"][0]["id"], subscription_b);
    assert_eq!(b_list["subscriptions"][0]["rollingCount"], 5);
    assert_eq!(b_list["subscriptions"][0]["backlogCount"], 1);

    // User B can neither see nor change user A's subscription.
    assert_eq!(
        user_b
            .patch(
                &format!("podcasts/subscriptions/{subscription_a}"),
                json!({ "paused": true })
            )
            .status(),
        404
    );
    assert_eq!(
        user_b
            .delete(&format!("podcasts/subscriptions/{subscription_a}"))
            .status(),
        404
    );

    // PATCH changes only the fields it is given, and checks the retention.
    let path = format!("podcasts/subscriptions/{subscription_a}");
    let paused: Value = admin
        .patch(&path, json!({ "paused": true }))
        .json()
        .unwrap();
    assert_eq!(paused["paused"], true);
    assert_eq!(paused["labels"], json!(["news"]));
    let labelled: Value = admin
        .patch(&path, json!({ "labels": ["tech", " tech "] }))
        .json()
        .unwrap();
    assert_eq!(labelled["labels"], json!(["tech"]));
    assert_eq!(labelled["paused"], true);
    assert_eq!(
        admin
            .patch(&path, json!({ "retention": "rolling" }))
            .status(),
        400
    );
    assert_eq!(
        admin.patch(&path, json!({ "rollingCount": 2 })).status(),
        400
    );
    // A refused PATCH leaves the labels alone.
    let unchanged: Value = admin.get("podcasts/subscriptions").json().unwrap();
    assert_eq!(unchanged["subscriptions"][0]["labels"], json!(["tech"]));
    let rolling: Value = admin
        .patch(&path, json!({ "retention": "rolling", "rollingCount": 3 }))
        .json()
        .unwrap();
    assert_eq!(rolling["retention"], "rolling");
    assert_eq!(rolling["rollingCount"], 3);
    let archived: Value = admin
        .patch(&path, json!({ "retention": "archive" }))
        .json()
        .unwrap();
    assert_eq!(archived["retention"], "archive");
    assert!(archived["rollingCount"].is_null());
    assert_eq!(archived["paused"], true);
}

#[test]
fn unsubscribing_discards_only_the_users_episodes_and_keeps_their_progress() {
    let feed_base = spawn_feed_server().base;
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    choose_podcast_library(&admin, temp_music_folder(&admin, "unsubscribing"));
    admin.create_user("subscriber-b");
    let user_b = admin.as_user("subscriber-b");
    let feed_url = format!("{feed_base}/feed.xml");

    let subscription_a = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feed_url, "retention": "archive" }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();

    // A has listened to one episode; neither discarding nor B's subscribing may change it.
    let admin_id = sql_scalar(
        &server,
        &format!(
            "SELECT id FROM users WHERE username = '{}'",
            server.admin_user
        ),
    )
    .unwrap();
    let b_id = sql_scalar(
        &server,
        "SELECT id FROM users WHERE username = 'subscriber-b'",
    )
    .unwrap();
    let episode_id = sql_scalar(&server, "SELECT MIN(id) FROM podcast_episodes").unwrap();
    sql_execute(
        &server,
        &format!(
            "INSERT INTO podcast_episode_user_states (user_id, episode_id, discarded, fetched, played, position_ms, updated_at) \
             VALUES ({admin_id}, {episode_id}, 0, 0, 1, 5000, CURRENT_TIMESTAMP)"
        ),
    );
    let b_subscribed = user_b.post(
        "podcasts/subscriptions",
        json!({ "url": feed_url, "retention": "archive" }),
    );
    assert_eq!(b_subscribed.status(), 201);
    let a_state = format!(
        "SELECT discarded * 1000000 + played * 100000 + position_ms FROM podcast_episode_user_states WHERE user_id = {admin_id} AND episode_id = {episode_id}"
    );
    assert_eq!(sql_scalar(&server, &a_state), Some(105_000));
    assert_eq!(
        sql_scalar(
            &server,
            &format!("SELECT COUNT(*) FROM podcast_episode_user_states WHERE user_id = {b_id}")
        ),
        Some(0)
    );

    let deleted = admin.delete(&format!("podcasts/subscriptions/{subscription_a}"));
    assert_eq!(deleted.status(), 204);
    assert_eq!(
        admin
            .delete(&format!("podcasts/subscriptions/{subscription_a}"))
            .status(),
        404
    );

    let a_list: Value = admin.get("podcasts/subscriptions").json().unwrap();
    assert!(a_list["subscriptions"].as_array().unwrap().is_empty());
    let b_list: Value = user_b.get("podcasts/subscriptions").json().unwrap();
    assert_eq!(b_list["subscriptions"].as_array().unwrap().len(), 1);

    // A's episodes are discarded and the played progress survives; B has no state rows.
    assert_eq!(
        sql_scalar(
            &server,
            &format!("SELECT COUNT(*) FROM podcast_episode_user_states WHERE user_id = {admin_id} AND discarded = 1"),
        ),
        Some(2)
    );
    assert_eq!(sql_scalar(&server, &a_state), Some(1_105_000));
    assert_eq!(
        sql_scalar(
            &server,
            &format!("SELECT COUNT(*) FROM podcast_episode_user_states WHERE user_id = {b_id}")
        ),
        Some(0)
    );
    assert_eq!(
        sql_scalar(&server, "SELECT COUNT(*) FROM podcast_episodes"),
        Some(2),
        "episodes stay known after unsubscribing"
    );
}

/// Creates a Podcast Library in a fresh folder named after the test and chooses it.
fn podcast_library(admin: &Api, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("podcast-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let folder: Value = admin
        .post(
            "music-folders",
            json!({ "name": "Podcasts", "path": dir.display().to_string() }),
        )
        .json()
        .unwrap();
    choose_podcast_library(admin, folder["id"].as_i64().unwrap());
    dir
}

/// The text of the first column of the first row, or `None` for no rows.
fn sql_text(server: &TestServer, sql: &str) -> Option<String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", server.db_path.display()))
                .await
                .unwrap();
            let row: Option<(String,)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
                .fetch_optional(&pool)
                .await
                .unwrap();
            pool.close().await;
            row.map(|(value,)| value)
        })
}

/// Polls until `done` holds. Used only where the server works in the background
/// and no response waits for it (unsubscribing).
fn eventually(mut done: impl FnMut() -> bool) {
    for _ in 0..200 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("condition not met within 10 seconds");
}

/// Runs a check of subscription `id` and returns the subscription it leaves.
fn check_now(api: &Api, id: i64) -> Value {
    let response = api.post(&format!("podcasts/subscriptions/{id}/check"), json!({}));
    let status = response.status();
    let body = response.text().unwrap();
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

/// The number of audio files under `dir`, at any depth.
fn audio_file_count(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                audio_file_count(&path)
            } else {
                usize::from(path.extension().is_some_and(|ext| ext == "mp3"))
            }
        })
        .sum()
}

fn show_file(library: &Path, name: &str) -> PathBuf {
    library.join("Test Show").join(name)
}

#[test]
fn backlog_downloads_episodes_and_indexes_them_with_the_feed_tags() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "backlog");
    let created: Value = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/feed.xml"), "retention": "archive" }),
        )
        .json()
        .unwrap();
    let subscription = created["id"].as_i64().unwrap();
    let checked = check_now(&admin, subscription);
    assert!(checked["lastError"].is_null(), "{checked}");

    assert!(show_file(&library, "2025-12-01 Episode One.mp3").exists());
    assert!(show_file(&library, "2025-12-02 Episode Two.mp3").exists());
    assert_eq!(
        sql_scalar(
            &server,
            "SELECT COUNT(*) FROM podcast_episodes WHERE song_id IS NOT NULL"
        ),
        Some(2)
    );
    // The Song carries the feed's title, show and author rather than anything from the file.
    assert_eq!(
        sql_text(
            &server,
            "SELECT s.title || '|' || al.name || '|' || ar.name FROM songs s \
             JOIN albums al ON al.id = s.album_id JOIN artists ar ON ar.id = s.artist_id \
             WHERE s.file_path = 'Test Show/2025-12-01 Episode One.mp3'"
        ),
        Some("Episode One|Test Show|Test Author".to_string())
    );
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn rolling_keeps_the_newest_episodes_and_deletes_the_rest() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "rolling");
    let subscription = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/feed.xml"), "retention": "rolling", "rollingCount": 1 }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    check_now(&admin, subscription);
    assert!(show_file(&library, "2025-12-02 Episode Two.mp3").exists());
    assert!(!show_file(&library, "2025-12-01 Episode One.mp3").exists());

    feeds.publish(
        "/feed.xml",
        show_xml(
            &feeds.base,
            "Test Show",
            &[
                ("Episode One", 1, "/episode-1.mp3"),
                ("Episode Two", 2, "/episode-2.mp3"),
                ("Episode Three", 3, "/episode-3.mp3"),
            ],
            None,
        ),
    );
    check_now(&admin, subscription);
    assert!(show_file(&library, "2025-12-03 Episode Three.mp3").exists());
    assert!(!show_file(&library, "2025-12-02 Episode Two.mp3").exists());
    assert_eq!(
        sql_scalar(
            &server,
            "SELECT COUNT(*) FROM songs WHERE file_path LIKE 'Test Show/%'"
        ),
        Some(1)
    );
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn a_file_stays_while_any_subscriber_wants_it() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "two-users");
    admin.create_user("archive-listener");
    let listener = admin.as_user("archive-listener");
    let rolling = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/feed.xml"), "retention": "rolling", "rollingCount": 1 }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    check_now(&admin, rolling);
    let archive = listener
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/feed.xml"), "retention": "archive" }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    check_now(&listener, archive);

    feeds.publish(
        "/feed.xml",
        show_xml(
            &feeds.base,
            "Test Show",
            &[
                ("Episode One", 1, "/episode-1.mp3"),
                ("Episode Two", 2, "/episode-2.mp3"),
                ("Episode Three", 3, "/episode-3.mp3"),
            ],
            None,
        ),
    );
    // The rolling subscriber wants only Three now, but the archive subscriber still wants One and Two.
    check_now(&admin, rolling);
    assert!(show_file(&library, "2025-12-01 Episode One.mp3").exists());
    assert!(show_file(&library, "2025-12-02 Episode Two.mp3").exists());
    assert!(show_file(&library, "2025-12-03 Episode Three.mp3").exists());
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn unsubscribing_the_last_subscriber_who_wants_an_episode_deletes_its_file_and_song() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "unsubscribe");
    let subscription = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/feed.xml"), "retention": "archive" }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    check_now(&admin, subscription);
    assert_eq!(audio_file_count(&library.join("Test Show")), 2);

    assert_eq!(
        admin
            .delete(&format!("podcasts/subscriptions/{subscription}"))
            .status(),
        204
    );
    // The reconcile after an unsubscribe runs in the background.
    eventually(|| {
        sql_scalar(
            &server,
            "SELECT COUNT(*) FROM songs WHERE file_path LIKE 'Test Show/%'",
        ) == Some(0)
    });
    assert_eq!(audio_file_count(&library.join("Test Show")), 0);
    assert_eq!(
        sql_scalar(
            &server,
            "SELECT COUNT(*) FROM podcast_episodes WHERE song_id IS NOT NULL"
        ),
        Some(0)
    );

    // Subscribing again starts a fresh backlog, despite the discards left behind.
    let again = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/feed.xml"), "retention": "archive" }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    check_now(&admin, again);
    assert_eq!(audio_file_count(&library.join("Test Show")), 2);
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn a_started_episode_survives_rolling_eviction_until_played_or_discarded() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "started");
    feeds.publish(
        "/feed.xml",
        show_xml(
            &feeds.base,
            "Test Show",
            &[("Episode One", 1, "/episode-1.mp3")],
            None,
        ),
    );
    let subscription = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/feed.xml"), "retention": "rolling", "rollingCount": 1 }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    check_now(&admin, subscription);
    let admin_id = sql_scalar(
        &server,
        &format!(
            "SELECT id FROM users WHERE username = '{}'",
            server.admin_user
        ),
    )
    .unwrap();
    let episode_one = sql_scalar(
        &server,
        "SELECT id FROM podcast_episodes WHERE title = 'Episode One'",
    )
    .unwrap();
    // Listening has started on One, so it is protected even once it is no longer the newest.
    sql_execute(
        &server,
        &format!(
            "INSERT INTO podcast_episode_user_states (user_id, episode_id, discarded, fetched, played, position_ms, updated_at) \
             VALUES ({admin_id}, {episode_one}, 0, 0, 0, 5000, CURRENT_TIMESTAMP)"
        ),
    );

    feeds.publish(
        "/feed.xml",
        show_xml(
            &feeds.base,
            "Test Show",
            &[
                ("Episode One", 1, "/episode-1.mp3"),
                ("Episode Two", 2, "/episode-2.mp3"),
            ],
            None,
        ),
    );
    check_now(&admin, subscription);
    assert!(show_file(&library, "2025-12-02 Episode Two.mp3").exists());
    assert!(show_file(&library, "2025-12-01 Episode One.mp3").exists());

    feeds.publish(
        "/feed.xml",
        show_xml(
            &feeds.base,
            "Test Show",
            &[
                ("Episode One", 1, "/episode-1.mp3"),
                ("Episode Two", 2, "/episode-2.mp3"),
                ("Episode Three", 3, "/episode-3.mp3"),
            ],
            None,
        ),
    );
    check_now(&admin, subscription);
    assert!(show_file(&library, "2025-12-01 Episode One.mp3").exists());
    assert!(!show_file(&library, "2025-12-02 Episode Two.mp3").exists());
    assert!(show_file(&library, "2025-12-03 Episode Three.mp3").exists());
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn a_permanent_redirect_moves_the_feed_to_its_new_url() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "redirect");
    feeds.publish("/feed-moved.xml", default_show(&feeds.base));
    feeds.redirect("/feed.xml", "/feed-moved.xml");

    let created = admin.post(
        "podcasts/subscriptions",
        json!({ "url": feeds.url("/feed.xml"), "retention": "archive" }),
    );
    assert_eq!(created.status(), 201);
    let created: Value = created.json().unwrap();
    assert_eq!(created["url"], feeds.url("/feed-moved.xml"));

    let checked = check_now(&admin, created["id"].as_i64().unwrap());
    assert_eq!(checked["url"], feeds.url("/feed-moved.xml"));
    assert_eq!(
        sql_scalar(&server, "SELECT COUNT(*) FROM podcast_feeds"),
        Some(1)
    );
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn a_new_feed_url_that_is_another_feed_merges_the_two() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "merge");
    let old_episodes = [
        ("Episode One", 1, "/episode-1.mp3"),
        ("Episode Two", 2, "/episode-2.mp3"),
    ];
    let new_episodes = [
        ("Episode Two", 2, "/episode-2.mp3"),
        ("Episode Three", 3, "/episode-3.mp3"),
    ];
    feeds.publish(
        "/old.xml",
        show_xml(&feeds.base, "Test Show", &old_episodes, None),
    );
    feeds.publish(
        "/new.xml",
        show_xml(&feeds.base, "Test Show", &new_episodes, None),
    );

    // Both feeds exist before the old one announces its move.
    let old_sub = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/old.xml"), "retention": "archive", "labels": ["news"] }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    check_now(&admin, old_sub);
    let new_sub = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/new.xml"), "retention": "rolling", "rollingCount": 2, "labels": ["tech"] }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    check_now(&admin, new_sub);
    // Episode Two is now downloaded twice: once per feed.
    assert_eq!(audio_file_count(&library.join("Test Show")), 4);

    feeds.publish(
        "/old.xml",
        show_xml(
            &feeds.base,
            "Test Show",
            &old_episodes,
            Some(&feeds.url("/new.xml")),
        ),
    );
    let merged = check_now(&admin, old_sub);
    assert_eq!(
        merged["id"], new_sub,
        "the surviving subscription is the new feed's"
    );
    assert_eq!(merged["url"], feeds.url("/new.xml"));
    // Archive beats rolling, and the labels of both remain.
    assert_eq!(merged["retention"], "archive");
    assert_eq!(merged["labels"], json!(["news", "tech"]));

    let listed: Value = admin.get("podcasts/subscriptions").json().unwrap();
    assert_eq!(listed["subscriptions"].as_array().unwrap().len(), 1);
    assert_eq!(
        sql_scalar(&server, "SELECT COUNT(*) FROM podcast_feeds"),
        Some(1)
    );
    assert_eq!(
        sql_scalar(&server, "SELECT COUNT(*) FROM podcast_episodes"),
        Some(3)
    );
    // One episode per guid, each with one Song; the duplicate Song of Two is gone.
    assert_eq!(
        sql_scalar(
            &server,
            "SELECT COUNT(*) FROM podcast_episodes WHERE song_id IS NOT NULL"
        ),
        Some(3)
    );
    assert_eq!(audio_file_count(&library.join("Test Show")), 3);
    assert!(!show_file(&library, "2025-12-02 Episode Two.mp3").exists());
    assert!(show_file(&library, "2025-12-02 Episode Two (2).mp3").exists());
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn check_now_is_for_the_owner_and_the_library_stays_put_while_downloads_exist() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "check");
    let other_library =
        std::env::temp_dir().join(format!("podcast-check-other-{}", std::process::id()));
    std::fs::create_dir_all(&other_library).unwrap();
    let other_folder: Value = admin
        .post(
            "music-folders",
            json!({ "name": "Other", "path": other_library.display().to_string() }),
        )
        .json()
        .unwrap();
    let other_folder = other_folder["id"].as_i64().unwrap();
    admin.create_user("other-listener");
    let other = admin.as_user("other-listener");

    let subscription = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/feed.xml"), "retention": "archive" }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    check_now(&admin, subscription);
    assert_eq!(
        other
            .post(
                &format!("podcasts/subscriptions/{subscription}/check"),
                json!({})
            )
            .status(),
        404
    );

    // Downloaded Episodes keep the Podcast Library where it is; choosing it again is fine.
    let moved = admin.put("config", json!({ "podcastLibraryFolderId": other_folder }));
    assert_eq!(moved.status(), 400);
    let message: Value = moved.json().unwrap();
    assert!(
        message["error"].as_str().unwrap().contains("downloaded"),
        "{message}"
    );
    let current_library =
        admin.get("config").json::<Value>().unwrap()["podcastLibraryFolderId"].clone();
    assert_eq!(
        admin
            .put(
                "config",
                json!({ "podcastLibraryFolderId": current_library })
            )
            .status(),
        200
    );

    // A feed that stops answering is reported on the subscription, which stays.
    feeds.unpublish("/feed.xml");
    let failed = check_now(&admin, subscription);
    assert!(!failed["lastError"].is_null());

    assert_eq!(
        admin
            .delete(&format!("podcasts/subscriptions/{subscription}"))
            .status(),
        204
    );
    eventually(|| {
        sql_scalar(
            &server,
            "SELECT COUNT(*) FROM songs WHERE file_path LIKE 'Test Show/%'",
        ) == Some(0)
    });
    assert_eq!(
        admin
            .put("config", json!({ "podcastLibraryFolderId": other_folder }))
            .status(),
        200
    );
    let _ = std::fs::remove_dir_all(&library);
    let _ = std::fs::remove_dir_all(&other_library);
}

#[test]
fn a_chain_with_a_temporary_hop_is_not_a_move() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "chain");
    feeds.publish("/b.xml", default_show(&feeds.base));
    feeds.redirect_with("/old.xml", "/a.xml", "302 Found");
    feeds.redirect("/a.xml", "/b.xml");
    let created: Value = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/old.xml"), "retention": "archive" }),
        )
        .json()
        .unwrap();
    // A permanent hop after a temporary one does not move the feed.
    assert_eq!(created["url"], feeds.url("/old.xml"));
    let _ = std::fs::remove_dir_all(&library);
}

/// The episodes a subscription lists with the default filter, newest first.
fn episodes_of(api: &Api, subscription: i64) -> Value {
    let response = api.get(&format!("podcasts/subscriptions/{subscription}/episodes"));
    assert_eq!(response.status(), 200);
    response.json().unwrap()
}

/// The view of the episode titled `title` in a listing.
fn episode_titled<'a>(listing: &'a Value, title: &str) -> &'a Value {
    listing["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|episode| episode["title"] == title)
        .unwrap_or_else(|| panic!("no episode {title} in {listing}"))
}

/// Subscribes `api` to the feed at `path` and checks it, returning the subscription id.
fn subscribe_and_check(api: &Api, url: &str, retention: &str, rolling_count: Option<i64>) -> i64 {
    let mut body = json!({ "url": url, "retention": retention });
    if let Some(count) = rolling_count {
        body["rollingCount"] = json!(count);
    }
    let subscription = api
        .post("podcasts/subscriptions", body)
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    check_now(api, subscription);
    subscription
}

#[test]
fn episodes_list_a_song_only_to_users_who_want_it() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "list-wanted");
    admin.create_user("archive-listener");
    let listener = admin.as_user("archive-listener");
    let url = feeds.url("/feed.xml");

    let archive = subscribe_and_check(&listener, &url, "archive", None);
    let rolling = subscribe_and_check(&admin, &url, "rolling", Some(1));

    // The rolling user keeps only Two; One is someone else's copy, so it reads as not downloaded.
    let listing = episodes_of(&admin, rolling);
    assert_eq!(listing["total"], 2);
    let two = episode_titled(&listing, "Episode Two");
    let one = episode_titled(&listing, "Episode One");
    assert!(one["songId"].is_null());
    assert_eq!(one["fetched"], false);
    assert_eq!(one["discarded"], false);
    assert!(two["songId"].is_string());
    assert_eq!(
        listing["episodes"][0]["title"], "Episode Two",
        "newest first"
    );

    let listing = episodes_of(&listener, archive);
    assert!(episode_titled(&listing, "Episode One")["songId"].is_string());
    assert!(episode_titled(&listing, "Episode Two")["songId"].is_string());

    let page: Value = admin
        .get(&format!(
            "podcasts/subscriptions/{rolling}/episodes?limit=1&offset=1"
        ))
        .json()
        .unwrap();
    assert_eq!(page["total"], 2);
    assert_eq!(page["episodes"][0]["title"], "Episode One");
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn fetch_is_instant_when_the_file_exists_and_lifts_the_callers_discard() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "fetch");
    admin.create_user("archive-listener");
    let listener = admin.as_user("archive-listener");
    let url = feeds.url("/feed.xml");
    subscribe_and_check(&listener, &url, "archive", None);
    let rolling = subscribe_and_check(&admin, &url, "rolling", Some(1));
    assert_eq!(audio_file_count(&library.join("Test Show")), 2);

    let one = episode_titled(&episodes_of(&admin, rolling), "Episode One")["id"]
        .as_i64()
        .unwrap();
    let fetched = admin.post(&format!("podcasts/episodes/{one}/fetch"), json!({}));
    assert_eq!(fetched.status(), 200);
    let fetched: Value = fetched.json().unwrap();
    assert!(fetched["songId"].is_string(), "{fetched}");
    assert_eq!(fetched["fetched"], true);
    // The copy existed, so nothing was downloaded again.
    assert_eq!(audio_file_count(&library.join("Test Show")), 2);

    // Discard hides it, then fetching lifts the caller's own discard.
    assert_eq!(
        admin
            .post(&format!("podcasts/episodes/{one}/discard"), json!({}))
            .status(),
        204
    );
    assert_eq!(episodes_of(&admin, rolling)["total"], 1);
    let hidden = episode_titled(
        &admin
            .get(&format!(
                "podcasts/subscriptions/{rolling}/episodes?includeDiscarded=true"
            ))
            .json()
            .unwrap(),
        "Episode One",
    )
    .clone();
    assert_eq!(hidden["discarded"], true);
    assert_eq!(hidden["fetched"], false);
    assert!(hidden["songId"].is_null());

    let refetched: Value = admin
        .post(&format!("podcasts/episodes/{one}/fetch"), json!({}))
        .json()
        .unwrap();
    assert_eq!(refetched["discarded"], false);
    assert!(refetched["songId"].is_string());
    assert_eq!(episodes_of(&admin, rolling)["total"], 2);
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn discarding_the_last_wanted_copy_deletes_its_file() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "discard");
    let archive = subscribe_and_check(&admin, &feeds.url("/feed.xml"), "archive", None);
    assert_eq!(audio_file_count(&library.join("Test Show")), 2);

    let two = episode_titled(&episodes_of(&admin, archive), "Episode Two")["id"]
        .as_i64()
        .unwrap();
    assert_eq!(
        admin
            .post(&format!("podcasts/episodes/{two}/discard"), json!({}))
            .status(),
        204
    );
    eventually(|| !show_file(&library, "2025-12-02 Episode Two.mp3").exists());
    assert!(show_file(&library, "2025-12-01 Episode One.mp3").exists());
    assert_eq!(
        sql_scalar(
            &server,
            &format!("SELECT COUNT(*) FROM podcast_episodes WHERE id = {two} AND song_id IS NULL")
        ),
        Some(1)
    );
    let _ = std::fs::remove_dir_all(&library);
}

/// A feed of one timed episode (120 seconds) and one with no duration.
fn timed_show(base: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
  <channel>
    <title>Timed Show</title>
    <item><title>Timed</title><pubDate>01 Dec 2025 10:00:00 GMT</pubDate><itunes:duration>120</itunes:duration><enclosure url="{base}/episode-1.mp3" type="audio/mpeg" length="1"/></item>
    <item><title>Untimed</title><pubDate>02 Dec 2025 10:00:00 GMT</pubDate><enclosure url="{base}/episode-2.mp3" type="audio/mpeg" length="1"/></item>
  </channel>
</rss>"#
    )
}

/// The id of the episode titled `title` in the caller's listing of a subscription.
fn episode_id(api: &Api, subscription: i64, title: &str) -> i64 {
    episode_titled(&episodes_of(api, subscription), title)["id"]
        .as_i64()
        .unwrap()
}

#[test]
fn progress_marks_played_near_the_end_and_played_keeps_the_position() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "progress");
    feeds.publish("/timed.xml", timed_show(&feeds.base));
    let subscription = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/timed.xml"), "retention": "archive" }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let timed = episode_id(&admin, subscription, "Timed");
    let untimed = episode_id(&admin, subscription, "Untimed");

    let saved: Value = admin
        .put(
            &format!("podcasts/episodes/{timed}/progress"),
            json!({ "positionMs": 10_000 }),
        )
        .json()
        .unwrap();
    assert_eq!(saved["started"], true);
    assert_eq!(saved["played"], false);

    // 90 seconds of 120 is within the last 30 seconds.
    let near_end: Value = admin
        .put(
            &format!("podcasts/episodes/{timed}/progress"),
            json!({ "positionMs": 90_000 }),
        )
        .json()
        .unwrap();
    assert_eq!(near_end["played"], true);
    assert_eq!(near_end["started"], false);
    assert_eq!(near_end["positionMs"], 90_000);

    // Without a known duration, no position counts as the end.
    let untimed_view: Value = admin
        .put(
            &format!("podcasts/episodes/{untimed}/progress"),
            json!({ "positionMs": 999_000_000 }),
        )
        .json()
        .unwrap();
    // The feed gives no length, so the Song's length decides: this is past its end.
    assert_eq!(untimed_view["played"], true);
    assert_eq!(untimed_view["started"], false);

    // Unmarking keeps the position, and marking keeps it too.
    let unmarked: Value = admin
        .put(
            &format!("podcasts/episodes/{timed}/played"),
            json!({ "played": false }),
        )
        .json()
        .unwrap();
    assert_eq!(unmarked["played"], false);
    assert_eq!(unmarked["positionMs"], 90_000);
    assert_eq!(unmarked["started"], true);
    let marked: Value = admin
        .put(
            &format!("podcasts/episodes/{timed}/played"),
            json!({ "played": true }),
        )
        .json()
        .unwrap();
    assert_eq!(marked["played"], true);
    assert_eq!(marked["positionMs"], 90_000);

    assert_eq!(
        admin
            .put(
                &format!("podcasts/episodes/{timed}/progress"),
                json!({ "positionMs": -1 })
            )
            .status(),
        400
    );
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn progress_and_played_never_undo_a_discard() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "discard-state");
    feeds.publish("/timed.xml", timed_show(&feeds.base));
    let subscription = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/timed.xml"), "retention": "archive" }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let timed = episode_id(&admin, subscription, "Timed");
    admin.post(&format!("podcasts/episodes/{timed}/discard"), json!({}));

    let saved: Value = admin
        .put(
            &format!("podcasts/episodes/{timed}/progress"),
            json!({ "positionMs": 90_000 }),
        )
        .json()
        .unwrap();
    assert_eq!(saved["discarded"], true);
    let played: Value = admin
        .put(
            &format!("podcasts/episodes/{timed}/played"),
            json!({ "played": true }),
        )
        .json()
        .unwrap();
    assert_eq!(played["discarded"], true);
    assert_eq!(played["positionMs"], 90_000);
    assert_eq!(episodes_of(&admin, subscription)["total"], 1);
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn episode_endpoints_read_as_missing_without_a_subscription() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "non-subscriber");
    admin.create_user("stranger");
    let stranger = admin.as_user("stranger");
    let subscription = subscribe_and_check(&admin, &feeds.url("/feed.xml"), "archive", None);
    let one = episode_id(&admin, subscription, "Episode One");
    let song_id = episode_titled(&episodes_of(&admin, subscription), "Episode One")["songId"]
        .as_str()
        .unwrap()
        .to_string();

    assert_eq!(
        stranger
            .get(&format!("podcasts/subscriptions/{subscription}/episodes"))
            .status(),
        404
    );
    assert_eq!(
        stranger
            .post(&format!("podcasts/episodes/{one}/fetch"), json!({}))
            .status(),
        404
    );
    assert_eq!(
        stranger
            .post(&format!("podcasts/episodes/{one}/discard"), json!({}))
            .status(),
        404
    );
    assert_eq!(
        stranger
            .put(
                &format!("podcasts/episodes/{one}/progress"),
                json!({ "positionMs": 5 })
            )
            .status(),
        404
    );
    assert_eq!(
        stranger
            .put(
                &format!("podcasts/episodes/{one}/played"),
                json!({ "played": true })
            )
            .status(),
        404
    );
    assert_eq!(
        stranger
            .get(&format!("podcasts/songs/{song_id}/episode"))
            .status(),
        404
    );
    assert_eq!(
        admin
            .post("podcasts/episodes/999999/fetch", json!({}))
            .status(),
        404
    );

    // The subscriber gets the Episode for its Song; a paused subscription still counts.
    let song: Value = admin
        .get(&format!("podcasts/songs/{song_id}/episode"))
        .json()
        .unwrap();
    assert_eq!(song["id"], one);
    admin.patch(
        &format!("podcasts/subscriptions/{subscription}"),
        json!({ "paused": true }),
    );
    assert_eq!(
        admin
            .put(
                &format!("podcasts/episodes/{one}/progress"),
                json!({ "positionMs": 5 })
            )
            .status(),
        200
    );
    assert_eq!(
        admin
            .get(&format!("podcasts/songs/{song_id}/episode"))
            .status(),
        200
    );
    assert_eq!(
        admin.get("podcasts/songs/no-such-song/episode").status(),
        404
    );
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn fetch_downloads_an_older_episode_and_keeps_it_through_a_check() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "fetch-download");
    let rolling = subscribe_and_check(&admin, &feeds.url("/feed.xml"), "rolling", Some(1));
    assert_eq!(audio_file_count(&library.join("Test Show")), 1);

    let one = episode_id(&admin, rolling, "Episode One");
    let fetched = admin.post(&format!("podcasts/episodes/{one}/fetch"), json!({}));
    assert_eq!(fetched.status(), 200);
    let fetched: Value = fetched.json().unwrap();
    assert!(fetched["songId"].is_string(), "{fetched}");
    assert_eq!(audio_file_count(&library.join("Test Show")), 2);

    // The fetched copy is Wanted, so a check keeps it.
    check_now(&admin, rolling);
    assert_eq!(audio_file_count(&library.join("Test Show")), 2);
    assert!(episode_titled(&episodes_of(&admin, rolling), "Episode One")["songId"].is_string());
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn fetch_does_not_wait_for_the_shows_other_downloads() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "fetch-first");
    let episodes = [("Stuck", 2, "/stuck.mp3"), ("Tapped", 1, "/tapped.mp3")];
    feeds.publish("/busy.xml", show_xml(&feeds.base, "Busy", &episodes, None));
    let created: Value = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/busy.xml"), "retention": "rolling", "rollingCount": 1 }),
        )
        .json()
        .unwrap();
    let subscription = created["id"].as_i64().unwrap();
    // The background sync is now busy with the newest episode, and stays so.
    eventually(|| feeds.was_asked_for("/stuck.mp3"));

    let tapped = episode_id(&admin, subscription, "Tapped");
    let started = std::time::Instant::now();
    let fetched: Value = admin
        .post(&format!("podcasts/episodes/{tapped}/fetch"), json!({}))
        .json()
        .unwrap();
    assert!(fetched["songId"].is_string(), "{fetched}");
    assert!(started.elapsed() < Duration::from_secs(20));
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn fetch_works_on_a_paused_subscription() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "fetch-paused");
    let rolling = subscribe_and_check(&admin, &feeds.url("/feed.xml"), "rolling", Some(1));
    assert_eq!(
        admin
            .patch(
                &format!("podcasts/subscriptions/{rolling}"),
                json!({ "paused": true })
            )
            .status(),
        200
    );

    let one = episode_id(&admin, rolling, "Episode One");
    let fetched: Value = admin
        .post(&format!("podcasts/episodes/{one}/fetch"), json!({}))
        .json()
        .unwrap();
    assert!(fetched["songId"].is_string(), "{fetched}");
    assert_eq!(audio_file_count(&library.join("Test Show")), 2);
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn marking_a_started_episode_played_deletes_it_once_it_leaves_retention() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "played-deletes");
    feeds.publish("/timed.xml", timed_show(&feeds.base));
    let url = feeds.url("/timed.xml");
    admin.create_user("archive-listener");
    let listener = admin.as_user("archive-listener");
    // The archive listener downloads both episodes, so the file outlives the rolling user's retention.
    let archive = subscribe_and_check(&listener, &url, "archive", None);
    let rolling = subscribe_and_check(&admin, &url, "rolling", Some(1));
    let timed = episode_id(&admin, rolling, "Timed");
    let timed_file = library.join("Timed Show").join("2025-12-01 Timed.mp3");
    assert!(timed_file.exists());
    assert_eq!(
        admin
            .put(
                &format!("podcasts/episodes/{timed}/progress"),
                json!({ "positionMs": 10_000 })
            )
            .status(),
        200
    );

    // Timed is out of the rolling Retention but Started, and the archive copy goes too.
    assert_eq!(
        listener
            .delete(&format!("podcasts/subscriptions/{archive}"))
            .status(),
        204
    );
    check_now(&admin, rolling);
    assert!(timed_file.exists());

    // Playing it ends the Started state, and nobody wants the file any more.
    assert_eq!(
        admin
            .put(
                &format!("podcasts/episodes/{timed}/played"),
                json!({ "played": true })
            )
            .status(),
        200
    );
    eventually(|| !timed_file.exists());
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn a_failed_download_is_a_bad_gateway_naming_the_failure() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "fetch-fails");
    // The enclosure is not served, so the download gets a 404.
    feeds.publish(
        "/broken.xml",
        show_xml(&feeds.base, "Broken Show", &[("Missing", 1, "/gone")], None),
    );
    let subscription = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/broken.xml"), "retention": "rolling", "rollingCount": 1 }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let missing = episode_id(&admin, subscription, "Missing");
    let response = admin.post(&format!("podcasts/episodes/{missing}/fetch"), json!({}));
    assert_eq!(response.status(), 502);
    let body = response.text().unwrap();
    assert!(body.contains("Download failed"), "{body}");
    // The reason is there, without the enclosure's path, which can hold a token.
    assert!(body.contains("404"), "{body}");
    assert!(!body.contains("/gone"), "{body}");
    let _ = std::fs::remove_dir_all(&library);
}

/// Hosts serve MP3s that start with padding or mid-frame, and files whose
/// extension names another format. All of them play, so all must be kept.
#[test]
fn odd_audio_files_are_downloaded_and_indexed() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "odd-audio");
    let mp3 = std::fs::read(common::fixtures_dir().join("music/simple.mp3")).unwrap();
    let size = mp3[6..10]
        .iter()
        .fold(0, |size, byte| size << 7 | usize::from(*byte));
    assert!(mp3.starts_with(b"ID3"));
    let (tag, frames) = mp3.split_at(10 + size);
    let samples = [
        ("Padded", "/padded.mp3", [&[0; 2000], frames].concat()),
        ("Gap", "/gap.mp3", [tag, &[0; 4000], frames].concat()),
        ("Midframe", "/midframe.mp3", frames[150..].to_vec()),
        ("Doubletag", "/doubletag.mp3", [tag, &mp3].concat()),
        ("Misnamed", "/misnamed.m4a", mp3.clone()),
    ];
    for (title, path, audio) in samples {
        let route = format!("/{title}.xml");
        let xml = show_xml(&feeds.base, title, &[(title, 1, path)], None);
        feeds.publish(&route, xml);
        let audio = (path.to_string(), audio);
        feeds.routes.lock().unwrap().audio.extend([audio]);
        let id = subscribe_and_check(&admin, &feeds.url(&route), "rolling", Some(1));
        let subscription = check_now(&admin, id);
        assert!(subscription["lastError"].is_null(), "{subscription}");
        let episodes = episodes_of(&admin, id);
        let song = episode_titled(&episodes, title)["songId"]
            .as_str()
            .expect("downloaded");
        let stream = admin.get(&format!("stream?id={song}"));
        assert_eq!(stream.status(), 200, "{title}");
    }
    assert!(library.join("Misnamed/2025-12-01 Misnamed.mp3").exists());
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn every_missing_episode_answers_with_the_same_404() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "same-404");
    admin.create_user("stranger");
    let stranger = admin.as_user("stranger");
    let subscription = subscribe_and_check(&admin, &feeds.url("/feed.xml"), "archive", None);
    let one = episode_id(&admin, subscription, "Episode One");
    let song_id = episode_titled(&episodes_of(&admin, subscription), "Episode One")["songId"]
        .as_str()
        .unwrap()
        .to_string();

    let unknown_episode = admin
        .post("podcasts/episodes/999999/fetch", json!({}))
        .text()
        .unwrap();
    let not_subscribed = [
        stranger
            .post(&format!("podcasts/episodes/{one}/fetch"), json!({}))
            .text(),
        stranger
            .post(&format!("podcasts/episodes/{one}/discard"), json!({}))
            .text(),
        stranger
            .put(
                &format!("podcasts/episodes/{one}/played"),
                json!({ "played": true }),
            )
            .text(),
        stranger
            .get(&format!("podcasts/songs/{song_id}/episode"))
            .text(),
    ];
    let no_song = admin.get("podcasts/songs/no-such-song/episode").text();
    for body in not_subscribed.into_iter().chain([no_song]) {
        assert_eq!(body.unwrap(), unknown_episode);
    }
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn a_feed_without_a_length_takes_the_songs_length() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "song-length");
    let archive = subscribe_and_check(&admin, &feeds.url("/feed.xml"), "archive", None);
    let one = episode_id(&admin, archive, "Episode One");
    // The feed has no itunes:duration, so the downloaded Song's length (seconds) decides.
    let seconds = sql_scalar(
        &server,
        "SELECT duration FROM songs WHERE file_path = 'Test Show/2025-12-01 Episode One.mp3'",
    )
    .expect("the episode is downloaded");
    assert!(seconds > 0, "the fixture has a length");

    let at_start: Value = admin
        .put(
            &format!("podcasts/episodes/{one}/progress"),
            json!({ "positionMs": 0 }),
        )
        .json()
        .unwrap();
    assert_eq!(at_start["played"], false, "{at_start}");

    let at_end: Value = admin
        .put(
            &format!("podcasts/episodes/{one}/progress"),
            json!({ "positionMs": seconds * 1000 }),
        )
        .json()
        .unwrap();
    assert_eq!(at_end["played"], true, "{at_end}");
    let _ = std::fs::remove_dir_all(&library);
}

/// The titles of the songs in a search or random-song response's `song` list.
fn song_titles(body: &Value, key: &str) -> Vec<String> {
    body[key]
        .as_array()
        .map(|songs| {
            songs
                .iter()
                .map(|song| song["title"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn search_titles(api: &Api, query: &str) -> Vec<String> {
    let body: Value = api
        .get(&format!("search?query={query}&songCount=50"))
        .json()
        .unwrap();
    song_titles(&body["searchResult"], "song")
}

/// Podcasts stay out of every music view, even for a user who subscribes to the show. Episodes are
/// reached through the Podcasts section; by id (song, stream) and in queues and playlists the
/// visibility rule still applies. The fixtures' own music is the control that the views work.
#[test]
fn podcast_episodes_never_appear_in_music_views() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    // Index the fixtures' music first, so the views have real music to list beside the podcast.
    server.scan_library().expect("scan");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "music-views");
    admin.create_user("listener");
    let listener = admin.as_user("listener");
    subscribe_and_check(&listener, &feeds.url("/feed.xml"), "archive", None);
    let song_one = sql_text(
        &server,
        "SELECT song_id FROM podcast_episodes WHERE title = 'Episode One'",
    )
    .unwrap();
    let song_of = |column: &str| {
        sql_text(
            &server,
            &format!(
                "SELECT COALESCE(CAST({column} AS TEXT), '') FROM songs WHERE id = '{song_one}'"
            ),
        )
        .unwrap_or_default()
    };
    let (album, artist, folder, genre) = (
        song_of("album_id"),
        song_of("artist_id"),
        song_of("music_folder_id"),
        song_of("genre"),
    );
    assert!(
        !album.is_empty() && !artist.is_empty(),
        "the episode has an album and an artist"
    );
    // A star on an episode must not put it in the starred views either.
    listener.post("star", json!({ "id": [song_one] }));

    let mut views: Vec<String> = [
        "artists",
        "indexes",
        "genres",
        "starred",
        "songs/random?size=500",
        "songs/most-liked",
        "search?query=Test%20Show",
        "search?query=Test%20Author",
        "search?query=Episode",
        "home",
        "history",
        "stats",
    ]
    .map(String::from)
    .to_vec();
    for kind in [
        "alphabeticalByName",
        "alphabeticalByArtist",
        "newest",
        "recent",
        "frequent",
        "random",
        "highest",
        "starred",
    ] {
        views.push(format!("albums?type={kind}&size=500"));
    }
    views.extend([
        format!("artists/{artist}"),
        format!("artists/{artist}/albums"),
        format!("artists/{artist}/songs"),
        format!("albums/{album}"),
        format!("albums/{album}/songs"),
        format!("songs/{song_one}/similar"),
        format!("directory?libraryId={folder}"),
    ]);
    if !genre.is_empty() {
        views.push(format!("songs/by-genre?genre={genre}"));
    }

    let markers = [
        "Episode One",
        "Episode Two",
        "Test Show",
        "Test Author",
        &song_one,
    ];
    let mut leaks = Vec::new();
    for api in [&listener, &admin] {
        for view in &views {
            let response = api.get(view);
            let status = response.status();
            let body = response.text().unwrap();
            if !(status.is_success() || status == 404) {
                leaks.push(format!(
                    "{} {view}: unexpected status {status}: {body}",
                    api.username
                ));
            }
            for marker in markers {
                // A path naming the song may be echoed in its own error; that is not a listing.
                if body.contains(marker) && !(marker == song_one && view.contains(marker)) {
                    leaks.push(format!(
                        "{} sees {marker:?} in {view}: {}",
                        api.username,
                        &body[..body.len().min(160)]
                    ));
                }
            }
        }
    }
    assert!(
        leaks.is_empty(),
        "podcast episodes show up in music views:\n{}",
        leaks.join("\n")
    );
    // The control: the fixtures' music is there, so a view that shows nothing is not just broken.
    assert!(listener
        .get("artists")
        .text()
        .unwrap()
        .contains("Test Artist"));
    assert!(listener
        .get("search?query=Test%20Artist")
        .text()
        .unwrap()
        .contains("Test Artist"));
    // By id the episode is still reachable for the user who Wants it: the Podcasts section plays it so.
    assert_eq!(listener.get(&format!("songs/{song_one}")).status(), 200);
    assert_eq!(listener.get(&format!("stream?id={song_one}")).status(), 200);
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn a_podcast_song_is_visible_only_to_users_who_want_its_episode() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "visibility");
    admin.create_user("archive-listener");
    admin.create_user("stranger");
    let listener = admin.as_user("archive-listener");
    let stranger = admin.as_user("stranger");
    let url = feeds.url("/feed.xml");

    subscribe_and_check(&listener, &url, "archive", None);
    let rolling = subscribe_and_check(&admin, &url, "rolling", Some(1));
    // Rolling 1 wants only Two; One is kept by the archive listener alone.
    let song_one = sql_text(
        &server,
        "SELECT song_id FROM podcast_episodes WHERE title = 'Episode One'",
    )
    .unwrap();
    let song_two = sql_text(
        &server,
        "SELECT song_id FROM podcast_episodes WHERE title = 'Episode Two'",
    )
    .unwrap();

    assert_eq!(admin.get(&format!("songs/{song_two}")).status(), 200);
    assert_eq!(admin.get(&format!("songs/{song_one}")).status(), 404);
    assert_eq!(admin.get(&format!("stream?id={song_one}")).status(), 404);
    // Music search never lists an episode, even one the user Wants: episodes are found through
    // the Podcasts section (see podcast_episodes_never_appear_in_music_views).
    assert!(search_titles(&admin, "Episode").is_empty());

    assert_eq!(listener.get(&format!("songs/{song_one}")).status(), 200);

    // Nobody subscribed: no song, stream, or search hit for the show.
    for song in [&song_one, &song_two] {
        assert_eq!(stranger.get(&format!("songs/{song}")).status(), 404);
        assert_eq!(stranger.get(&format!("stream?id={song}")).status(), 404);
    }
    assert!(search_titles(&stranger, "Episode").is_empty());

    // Fetching One makes it Wanted by Rolling 1, so the admin sees it now.
    let one = episode_id(&admin, rolling, "Episode One");
    assert_eq!(
        admin
            .post(&format!("podcasts/episodes/{one}/fetch"), json!({}))
            .status(),
        200
    );
    assert_eq!(admin.get(&format!("songs/{song_one}")).status(), 200);
    assert_eq!(admin.get(&format!("stream?id={song_one}")).status(), 200);
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn podcast_songs_stay_out_of_random_songs_and_smart_playlists_unless_a_rule_names_the_library() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "music-wide");
    let url = feeds.url("/feed.xml");
    let plain_rules = json!({ "logic": "and", "conditions": [
        { "field": "playCount", "operator": "greaterOrEqual", "value": 0 }
    ] });
    let plain: Value = admin
        .post(
            "smart-playlists",
            json!({ "name": "Plain", "rules": plain_rules }),
        )
        .json()
        .unwrap();
    let plain_id = plain["id"].as_str().unwrap().to_string();
    let total = |id: &str| -> i64 {
        admin
            .get(&format!("smart-playlists/{id}/songs"))
            .json::<Value>()
            .unwrap()["totalCount"]
            .as_i64()
            .unwrap()
    };
    let before = total(&plain_id);

    subscribe_and_check(&admin, &url, "archive", None);
    assert_eq!(
        sql_scalar(
            &server,
            "SELECT COUNT(*) FROM songs WHERE file_path LIKE 'Test Show/%'"
        ),
        Some(2)
    );

    // Podcast songs never come up in random songs or in a plain smart playlist.
    let random: Value = admin.get("songs/random?size=500").json().unwrap();
    assert!(song_titles(&random, "song")
        .iter()
        .all(|title| !title.starts_with("Episode")));
    assert_eq!(total(&plain_id), before);

    // A rule naming the Podcast Library brings them back.
    let folder_id = sql_scalar(
        &server,
        "SELECT music_folder_id FROM songs WHERE file_path LIKE 'Test Show/%' LIMIT 1",
    )
    .unwrap();
    let named: Value = admin
        .post(
            "smart-playlists",
            json!({ "name": "Podcasts", "rules": { "logic": "and", "conditions": [
                { "field": "playCount", "operator": "greaterOrEqual", "value": 0 },
                { "field": "musicFolder", "operator": "eq", "value": folder_id }
            ] } }),
        )
        .json()
        .unwrap();
    assert_eq!(total(named["id"].as_str().unwrap()), 2);
    // An OR rule that names the library still brings the podcast songs in.
    let either: Value = admin
        .post(
            "smart-playlists",
            json!({ "name": "Either", "rules": { "logic": "or", "conditions": [
                { "field": "playCount", "operator": "greaterOrEqual", "value": 0 },
                { "field": "musicFolder", "operator": "eq", "value": folder_id }
            ] } }),
        )
        .json()
        .unwrap();
    assert_eq!(total(either["id"].as_str().unwrap()), before + 2);
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn playlists_and_queues_hide_an_episode_from_users_who_do_not_want_it_and_music_lists_never_show_the_show(
) {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "views");
    admin.create_user("archive-listener");
    admin.create_user("stranger");
    let listener = admin.as_user("archive-listener");
    let stranger = admin.as_user("stranger");
    let url = feeds.url("/feed.xml");
    subscribe_and_check(&listener, &url, "archive", None);
    let song_one = sql_text(
        &server,
        "SELECT song_id FROM podcast_episodes WHERE title = 'Episode One'",
    )
    .unwrap();
    let song_two = sql_text(
        &server,
        "SELECT song_id FROM podcast_episodes WHERE title = 'Episode Two'",
    )
    .unwrap();

    // The archive listener's playlist holds both episodes, and the admin wants neither yet.
    let playlist: Value = listener
        .post(
            "playlists",
            json!({ "name": "Shows", "entries": [{ "songId": song_one }, { "songId": song_two }] }),
        )
        .json()
        .unwrap();
    let playlist_id = playlist["playlistId"].as_str().unwrap().to_string();
    subscribe_and_check(&admin, &url, "rolling", Some(1));

    // Album and artist lists never show the show, to a listener who Wants it or to a stranger.
    let artists_of = |api: &Api| api.get("artists").text().unwrap();
    assert!(!artists_of(&stranger).contains("Test Author"));
    assert!(!artists_of(&listener).contains("Test Author"));
    let albums_of = |api: &Api| {
        api.get("albums?type=alphabeticalByName&size=500")
            .text()
            .unwrap()
    };
    assert!(!albums_of(&stranger).contains("Test Show"));
    assert!(!albums_of(&listener).contains("Test Show"));

    // A queue from the playlist, sorted by plays, does not hand the admin the hidden episode.
    let started: Value = admin
        .post(
            "queue/start",
            json!({
                "sessionId": "podcast-views-session",
                "sourceType": "playlist",
                "sourceId": playlist_id,
                "startIndex": 0,
                "sort": { "field": "playCount", "direction": "desc" }
            }),
        )
        .json()
        .unwrap();
    let queued: Vec<String> = started["window"]["songs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["song"]["id"].as_str().unwrap().to_string())
        .collect();
    assert!(!queued.contains(&song_one), "{started}");
    assert!(queued.contains(&song_two), "{started}");
    let _ = std::fs::remove_dir_all(&library);
}

/// The podcast environment for a test server. Every directory and Yle call goes
/// to the feed server.
fn directory_env(feeds: &FeedServer) -> TestServerConfig {
    TestServerConfig {
        env: vec![
            ("FERROTUNE_ITUNES_BASE_URL".into(), feeds.base.clone()),
            ("FERROTUNE_PODCASTINDEX_BASE_URL".into(), feeds.base.clone()),
            ("FERROTUNE_YLE_FEEDS_BASE_URL".into(), feeds.base.clone()),
        ],
        ..Default::default()
    }
}

/// Saves the Podcast Index credentials of the API's user.
fn set_podcast_index(api: &Api, key: &str, secret: &str) {
    let saved = api.put(
        "podcasts/podcastindex/config",
        json!({ "apiKey": key, "apiSecret": secret }),
    );
    assert_eq!(saved.status(), 200);
}

/// A user who can subscribe, with a Podcast Library chosen. Returns the user's API.
fn listener_api<'a>(server: &'a TestServer, username: &str) -> Api<'a> {
    let admin = admin_api(server);
    let folder_id = temp_music_folder(&admin, username);
    choose_podcast_library(&admin, folder_id);
    admin.create_user(username);
    user_api(server, username)
}

/// The API of an existing user, who must have been created after the library was chosen.
fn user_api<'a>(server: &'a TestServer, username: &str) -> Api<'a> {
    Api {
        server,
        client: reqwest::blocking::Client::new(),
        username: username.to_string(),
        password: "secret-pass".to_string(),
    }
}

/// A feed of one episode per `(title, notes)`, with the notes as the item description.
fn notes_show(base: &str, show: &str, episodes: &[(&str, &str)]) -> String {
    let items: String = episodes
        .iter()
        .map(|(title, notes)| {
            format!(
                r#"<item><title>{title}</title><description>{notes}</description><pubDate>03 Dec 2025 10:00:00 GMT</pubDate><enclosure url="{base}/{}.mp3" type="audio/mpeg" length="1"/></item>"#,
                title.to_ascii_lowercase().replace(' ', "-")
            )
        })
        .collect();
    format!(
        r#"<?xml version="1.0"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
  <channel><title>{show}</title><itunes:author>Test Author</itunes:author>{items}</channel>
</rss>"#
    )
}

fn hex_sha1(text: &str) -> String {
    use sha1::{Digest, Sha1};
    Sha1::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn show_links_subscribe_through_apple_and_yle() {
    let feeds = spawn_feed_server();
    let feed_url = feeds.url("/feed.xml");
    let server = TestServer::with_config(directory_env(&feeds)).expect("server starts");
    let listener = listener_api(&server, "link-listener");

    // Apple's lookup gives the RSS feed; the `?i=` episode parameter is ignored.
    feeds.respond_json(
        "/lookup?id=1234567890&entity=podcast",
        json!({ "resultCount": 1, "results": [{ "feedUrl": feed_url }] }),
    );
    let apple = listener.post(
        "podcasts/subscriptions",
        json!({
            "url": "https://podcasts.apple.com/fi/podcast/test-show/id1234567890?i=1000123",
            "retention": "archive"
        }),
    );
    assert_eq!(apple.status(), 201);
    assert_eq!(apple.json::<Value>().unwrap()["url"], feed_url);

    // Yle's series feed is built from the series id.
    let yle_path = "/areena/v1/series/1-3821595.rss?lang=fi&downloadable=true";
    feeds.publish(
        yle_path,
        show_xml(
            &feeds.base,
            "Yle Show",
            &[("Yle One", 3, "/yle-1.mp3")],
            None,
        ),
    );
    let yle = listener.post(
        "podcasts/subscriptions",
        json!({ "url": "https://areena.yle.fi/podcastit/1-3821595", "retention": "archive" }),
    );
    assert_eq!(yle.status(), 201);
    assert_eq!(yle.json::<Value>().unwrap()["url"], feeds.url(yle_path));
}

#[test]
fn an_apple_show_without_a_feed_url_is_a_bad_request() {
    let feeds = spawn_feed_server();
    feeds.respond_json(
        "/lookup?id=555&entity=podcast",
        json!({ "resultCount": 1, "results": [{ "trackName": "Private show" }] }),
    );
    let server = TestServer::with_config(directory_env(&feeds)).expect("server starts");
    let listener = listener_api(&server, "private-listener");

    let response = listener.post(
        "podcasts/subscriptions",
        json!({ "url": "https://podcasts.apple.com/podcast/id555", "retention": "archive" }),
    );
    assert_eq!(response.status(), 400);
    assert!(response
        .text()
        .unwrap()
        .contains("Apple Podcasts doesn't share this show's feed"));
}

#[test]
fn directory_search_uses_itunes_without_podcast_index_and_drops_shows_without_a_feed() {
    let feeds = spawn_feed_server();
    feeds.respond_json(
        "/search?media=podcast&term=news",
        json!({
            "resultCount": 2,
            "results": [
                {
                    "collectionName": "News Daily",
                    "artistName": "Ann",
                    "artworkUrl600": "https://img.example/news.jpg",
                    "feedUrl": feeds.url("/feed.xml")
                },
                { "collectionName": "No Feed Here" }
            ]
        }),
    );
    let server = TestServer::with_config(directory_env(&feeds)).expect("server starts");
    let listener = listener_api(&server, "directory-listener");

    let found = listener.get("podcasts/directory/search?q=news");
    assert_eq!(found.status(), 200);
    let shows = found.json::<Value>().unwrap();
    assert_eq!(shows.as_array().unwrap().len(), 1);
    assert_eq!(shows[0]["title"], "News Daily");
    assert_eq!(shows[0]["author"], "Ann");
    assert_eq!(shows[0]["feedUrl"], feeds.url("/feed.xml"));
}

#[test]
fn directory_search_signs_podcast_index_requests() {
    let feeds = spawn_feed_server();
    feeds.respond_json(
        "/api/1.0/search/byterm?q=news",
        json!({
            "status": "true",
            "feeds": [
                { "title": "Index News", "url": feeds.url("/feed.xml"), "author": "Bob" },
                { "title": "No URL" }
            ]
        }),
    );
    let server = TestServer::with_config(directory_env(&feeds)).expect("server starts");
    let listener = listener_api(&server, "index-listener");
    set_podcast_index(&listener, "pi-key", "pi-secret");

    let found = listener.get("podcasts/directory/search?q=news");
    assert_eq!(found.status(), 200);
    let shows = found.json::<Value>().unwrap();
    assert_eq!(shows.as_array().unwrap().len(), 1);
    assert_eq!(shows[0]["title"], "Index News");

    let headers = feeds.last_headers("/api/1.0/search/byterm?q=news");
    assert_eq!(headers["x-auth-key"], "pi-key");
    let date = &headers["x-auth-date"];
    assert_eq!(
        headers["authorization"],
        hex_sha1(&format!("pi-keypi-secret{date}"))
    );
    assert!(headers["user-agent"].starts_with("ferrotune/"));
}

#[test]
fn people_search_is_a_404_without_podcast_index_credentials() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(directory_env(&feeds)).expect("server starts");
    let listener = listener_api(&server, "people-listener");

    assert_eq!(
        listener.get("podcasts/directory/people?q=jane").status(),
        404
    );
}

#[test]
fn people_search_returns_episodes_signed_for_podcast_index() {
    let feeds = spawn_feed_server();
    feeds.respond_json(
        "/api/1.0/search/byperson?q=jane",
        json!({
            "status": "true",
            "items": [{
                "id": 1,
                "title": "Guest Talk",
                "feedTitle": "Test Show",
                "feedUrl": feeds.url("/feed.xml"),
                "datePublished": 1_700_000_000,
                "image": "",
                "feedImage": "https://img.example/feed.jpg"
            }]
        }),
    );
    let server = TestServer::with_config(directory_env(&feeds)).expect("server starts");
    let listener = listener_api(&server, "people-listener");
    set_podcast_index(&listener, "pi-key", "pi-secret");

    let found = listener.get("podcasts/directory/people?q=jane");
    assert_eq!(found.status(), 200);
    let people = found.json::<Value>().unwrap();
    assert_eq!(people[0]["episodeTitle"], "Guest Talk");
    assert_eq!(people[0]["feedUrl"], feeds.url("/feed.xml"));
    // Podcast Index sends "" for an empty image, so the feed's image is used.
    assert_eq!(people[0]["artworkUrl"], "https://img.example/feed.jpg");

    let headers = feeds.last_headers("/api/1.0/search/byperson?q=jane");
    assert_eq!(headers["x-auth-key"], "pi-key");
    assert_eq!(
        headers["authorization"],
        hex_sha1(&format!("pi-keypi-secret{}", headers["x-auth-date"]))
    );
}

#[test]
fn podcast_index_credentials_are_per_user_and_round_trip() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(directory_env(&feeds)).expect("server starts");
    let alice = listener_api(&server, "pi-alice");
    admin_api(&server).create_user("pi-bob");
    let bob = user_api(&server, "pi-bob");

    let empty = alice.get("podcasts/podcastindex/config");
    assert_eq!(empty.status(), 200);
    let empty = empty.json::<Value>().unwrap();
    assert_eq!(empty["apiKey"], "");
    assert_eq!(empty["apiSecret"], "");
    assert_eq!(
        alice.get("podcasts/subscriptions").json::<Value>().unwrap()["personSearch"],
        false
    );

    // Saved values are trimmed.
    set_podcast_index(&alice, "  alice-key ", " alice-secret\n");
    let saved = alice
        .get("podcasts/podcastindex/config")
        .json::<Value>()
        .unwrap();
    assert_eq!(saved["apiKey"], "alice-key");
    assert_eq!(saved["apiSecret"], "alice-secret");
    assert_eq!(
        alice.get("podcasts/subscriptions").json::<Value>().unwrap()["personSearch"],
        true
    );

    // Bob's credentials are his own: Alice's key stays hers.
    let bobs = bob
        .get("podcasts/podcastindex/config")
        .json::<Value>()
        .unwrap();
    assert_eq!(bobs["apiKey"], "");
    assert_eq!(
        bob.get("podcasts/subscriptions").json::<Value>().unwrap()["personSearch"],
        false
    );
    assert_eq!(bob.get("podcasts/directory/people?q=jane").status(), 404);
}

#[test]
fn directory_search_uses_the_callers_podcast_index_key_or_itunes() {
    let feeds = spawn_feed_server();
    feeds.respond_json(
        "/api/1.0/search/byterm?q=news",
        json!({ "status": "true", "feeds": [{ "title": "Index News", "url": feeds.url("/feed.xml") }] }),
    );
    feeds.respond_json(
        "/search?media=podcast&term=news",
        json!({ "resultCount": 1, "results": [{ "collectionName": "Apple News", "feedUrl": feeds.url("/feed.xml") }] }),
    );
    let server = TestServer::with_config(directory_env(&feeds)).expect("server starts");
    let alice = listener_api(&server, "dir-alice");
    admin_api(&server).create_user("dir-bob");
    let bob = user_api(&server, "dir-bob");
    set_podcast_index(&alice, "alice-key", "alice-secret");

    let indexed = alice
        .get("podcasts/directory/search?q=news")
        .json::<Value>()
        .unwrap();
    assert_eq!(indexed[0]["title"], "Index News");
    let headers = feeds.last_headers("/api/1.0/search/byterm?q=news");
    assert_eq!(headers["x-auth-key"], "alice-key");
    assert_eq!(
        headers["authorization"],
        hex_sha1(&format!("alice-keyalice-secret{}", headers["x-auth-date"]))
    );

    // Bob has no key of his own, so his search is iTunes and sends no Podcast Index headers.
    let itunes = bob
        .get("podcasts/directory/search?q=news")
        .json::<Value>()
        .unwrap();
    assert_eq!(itunes[0]["title"], "Apple News");
    assert!(!feeds
        .last_headers("/search?media=podcast&term=news")
        .contains_key("x-auth-key"));

    // A key without a secret is not a Podcast Index account: iTunes again.
    set_podcast_index(&alice, "alice-key", "");
    let partial = alice
        .get("podcasts/directory/search?q=news")
        .json::<Value>()
        .unwrap();
    assert_eq!(partial[0]["title"], "Apple News");

    // Clearing both fields turns people search off and directory search back to iTunes.
    set_podcast_index(&alice, "alice-key", "alice-secret");
    assert_eq!(
        alice.get("podcasts/subscriptions").json::<Value>().unwrap()["personSearch"],
        true
    );
    set_podcast_index(&alice, "", "");
    assert_eq!(
        alice.get("podcasts/subscriptions").json::<Value>().unwrap()["personSearch"],
        false
    );
    assert_eq!(alice.get("podcasts/directory/people?q=jane").status(), 404);
    let cleared = alice
        .get("podcasts/directory/search?q=news")
        .json::<Value>()
        .unwrap();
    assert_eq!(cleared[0]["title"], "Apple News");
}

#[test]
fn show_notes_search_returns_only_the_callers_own_subscriptions() {
    let feeds = spawn_feed_server();
    feeds.publish(
        "/notes.xml",
        notes_show(
            &feeds.base,
            "Notes Show",
            &[
                ("Needle Special", "nothing here"),
                ("Plain", "guest: Jane NEEDLE"),
            ],
        ),
    );
    feeds.publish(
        "/other.xml",
        notes_show(&feeds.base, "Other Show", &[("Other", "needle too")]),
    );
    let server = TestServer::with_config(directory_env(&feeds)).expect("server starts");
    let admin = admin_api(&server);
    let folder_id = temp_music_folder(&admin, "notes");
    choose_podcast_library(&admin, folder_id);
    admin.create_user("notes-owner");
    admin.create_user("notes-other");
    let owner = user_api(&server, "notes-owner");
    let other = user_api(&server, "notes-other");
    let mut owner_subscription = 0;
    for (api, path) in [(&owner, "/notes.xml"), (&other, "/other.xml")] {
        let subscribed = api.post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url(path), "retention": "archive" }),
        );
        assert_eq!(subscribed.status(), 201);
        if path == "/notes.xml" {
            owner_subscription = subscribed.json::<Value>().unwrap()["id"].as_i64().unwrap();
        }
    }

    let titles = |api: &Api, query: &str| -> Vec<String> {
        let found = api.get(&format!("podcasts/search?q={query}"));
        assert_eq!(found.status(), 200);
        found
            .json::<Value>()
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|episode| episode["title"].as_str().unwrap().to_string())
            .collect()
    };
    // Case-insensitive over title and Show Notes; only the owner's feed.
    assert_eq!(titles(&owner, "needle"), ["Plain", "Needle Special"]);
    assert_eq!(titles(&other, "NEEDLE"), ["Other"]);
    // A literal `%` is not a wildcard.
    assert!(titles(&owner, "%25").is_empty());

    // A Discarded episode leaves the owner's results; the other user keeps theirs.
    let plain = episode_id(&owner, owner_subscription, "Plain");
    let discarded = owner.post(&format!("podcasts/episodes/{plain}/discard"), json!({}));
    assert_eq!(discarded.status(), 204);
    assert_eq!(titles(&owner, "needle"), ["Needle Special"]);
    assert_eq!(titles(&other, "needle"), ["Other"]);
}

#[test]
fn a_yle_link_to_something_that_is_not_a_series_is_a_bad_request() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(directory_env(&feeds)).expect("server starts");
    let listener = listener_api(&server, "yle-listener");

    // Nothing is published at this series feed, so it answers 404.
    let response = listener.post(
        "podcasts/subscriptions",
        json!({ "url": "https://areena.yle.fi/1-999999", "retention": "archive" }),
    );
    assert_eq!(response.status(), 400);
    assert!(response.text().unwrap().contains("isn't a podcast series"));
}

/// Posts an OPML file as the raw body of an import.
fn import_opml(api: &Api, xml: &str) -> reqwest::blocking::Response {
    api.request(reqwest::Method::POST, "podcasts/opml/import")
        .header("Content-Type", "text/x-opml")
        .body(xml.to_string())
        .send()
        .unwrap()
}

#[test]
fn opml_import_reports_each_feed_and_subscribes_with_rolling_five_and_no_backlog() {
    let feeds = spawn_feed_server();
    feeds.publish(
        "/a.xml",
        show_xml(&feeds.base, "Show A", &[("A1", 1, "/episode-1.mp3")], None),
    );
    feeds.publish(
        "/b.xml",
        show_xml(&feeds.base, "Show B", &[("B1", 1, "/episode-2.mp3")], None),
    );
    feeds.publish(
        "/already.xml",
        show_xml(
            &feeds.base,
            "Show Old",
            &[("O1", 1, "/episode-1.mp3")],
            None,
        ),
    );
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "opml-import");
    let existing = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/already.xml"), "retention": "archive", "backlogCount": 0 }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();

    let opml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0"><head><title>Audiobookshelf</title></head><body>
  <outline type="rss" text="Show A" xmlUrl="{a}"/>
  <outline text="Category"><outline type="rss" text="Show B" xmlUrl="{b}"/></outline>
  <outline type="rss" text="Missing" xmlUrl="{missing}"/>
  <outline type="rss" text="Already" xmlUrl="{already}"/>
  <outline type="rss" text="Show A again" xmlUrl="{a}"/>
</body></opml>"#,
        a = feeds.url("/a.xml"),
        b = feeds.url("/b.xml"),
        missing = feeds.url("/missing.xml"),
        already = feeds.url("/already.xml"),
    );
    let response = import_opml(&admin, &opml);
    assert_eq!(response.status(), 200);
    let body: Value = response.json().unwrap();
    let results = body["results"].as_array().unwrap();
    // The repeated URL is reported once.
    assert_eq!(results.len(), 4, "{body}");
    assert_eq!(results[0]["url"], feeds.url("/a.xml"));
    assert_eq!(results[0]["status"], "subscribed");
    assert_eq!(results[0]["title"], "Show A");
    assert_eq!(results[1]["status"], "subscribed");
    assert_eq!(results[1]["title"], "Show B");
    assert_eq!(results[2]["status"], "failed");
    assert!(results[2]["error"].as_str().is_some_and(|e| !e.is_empty()));
    assert!(results[2].get("title").is_none(), "{body}");
    assert_eq!(results[3]["status"], "already");

    let listed: Value = admin.get("podcasts/subscriptions").json().unwrap();
    let subscriptions = listed["subscriptions"].as_array().unwrap();
    assert_eq!(subscriptions.len(), 3, "{listed}");
    let imported = subscriptions
        .iter()
        .find(|s| s["url"] == feeds.url("/b.xml"))
        .expect("Show B is subscribed");
    assert_eq!(imported["retention"], "rolling");
    assert_eq!(imported["rollingCount"], 5);
    assert_eq!(imported["backlogCount"], 0);
    assert_eq!(imported["labels"], json!([]));
    // The existing subscription keeps its own settings.
    let kept = subscriptions
        .iter()
        .find(|s| s["id"] == existing)
        .expect("existing subscription kept");
    assert_eq!(kept["retention"], "archive");
    // Backlog 0: the import downloads nothing. A check reconciles before it answers.
    let imported_ids: Vec<i64> = subscriptions
        .iter()
        .filter(|s| s["url"] != feeds.url("/already.xml"))
        .map(|s| s["id"].as_i64().unwrap())
        .collect();
    for id in imported_ids {
        check_now(&admin, id);
    }
    assert_eq!(audio_file_count(&library), 0);
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn opml_export_lists_the_callers_subscriptions_and_reads_back_on_import() {
    let feeds = spawn_feed_server();
    feeds.publish(
        "/tj.xml",
        show_xml(
            &feeds.base,
            "Tom &amp; Jerry",
            &[("T1", 1, "/episode-1.mp3")],
            None,
        ),
    );
    feeds.publish(
        "/paused.xml",
        show_xml(
            &feeds.base,
            "Paused Show",
            &[("P1", 1, "/episode-2.mp3")],
            None,
        ),
    );
    feeds.publish(
        "/theirs.xml",
        show_xml(
            &feeds.base,
            "Their Show",
            &[("X1", 1, "/episode-1.mp3")],
            None,
        ),
    );
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "opml-export");
    admin.create_user("other-listener");
    let other = admin.as_user("other-listener");
    let paused = admin
        .post(
            "podcasts/subscriptions",
            json!({ "url": feeds.url("/paused.xml"), "retention": "archive" }),
        )
        .json::<Value>()
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    admin.patch(
        &format!("podcasts/subscriptions/{paused}"),
        json!({ "paused": true }),
    );
    subscribe_and_check(&admin, &feeds.url("/tj.xml"), "archive", None);
    other.post(
        "podcasts/subscriptions",
        json!({ "url": feeds.url("/theirs.xml"), "retention": "archive" }),
    );

    let response = admin.get("podcasts/opml/export");
    assert_eq!(response.status(), 200);
    let content_type = response.headers()["content-type"]
        .to_str()
        .unwrap()
        .to_string();
    assert!(content_type.starts_with("text/x-opml"), "{content_type}");
    assert_eq!(
        response.headers()["content-disposition"],
        "attachment; filename=\"ferrotune-podcasts.opml\""
    );
    let exported = response.text().unwrap();
    assert!(
        exported.contains(&format!("xmlUrl=\"{}\"", feeds.url("/tj.xml"))),
        "{exported}"
    );
    assert!(
        exported.contains(&format!("xmlUrl=\"{}\"", feeds.url("/paused.xml"))),
        "{exported}"
    );
    assert!(exported.contains("title=\"Tom &amp; Jerry\""), "{exported}");
    assert!(!exported.contains("theirs.xml"), "{exported}");

    // Exported by one user, imported by another: every feed is subscribed for them.
    let round_trip = import_opml(&other, &exported);
    assert_eq!(round_trip.status(), 200);
    let body: Value = round_trip.json().unwrap();
    let statuses: Vec<&str> = body["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|result| result["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["subscribed", "subscribed"], "{body}");
    let _ = std::fs::remove_dir_all(&library);
}

#[test]
fn a_backlog_pulls_older_episodes_in_and_null_means_all() {
    let feeds = spawn_feed_server();
    feeds.publish(
        "/old.xml",
        show_xml(
            &feeds.base,
            "Old Show",
            &[
                ("Old One", 1, "/episode-1.mp3"),
                ("Old Two", 2, "/episode-2.mp3"),
            ],
            None,
        ),
    );
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let library = podcast_library(&admin, "backlog-patch");
    let created: Value = import_opml(
        &admin,
        &format!(
            r#"<opml version="2.0"><body><outline xmlUrl="{}"/></body></opml>"#,
            feeds.url("/old.xml")
        ),
    )
    .json()
    .unwrap();
    assert_eq!(created["results"][0]["status"], "subscribed", "{created}");
    let subscription = admin.get("podcasts/subscriptions").json::<Value>().unwrap()
        ["subscriptions"][0]["id"]
        .as_i64()
        .unwrap();
    check_now(&admin, subscription);
    assert_eq!(audio_file_count(&library), 0);

    // A backlog of one pulls in the newest older episode, and only that one.
    let patched = admin.patch(
        &format!("podcasts/subscriptions/{subscription}"),
        json!({ "backlogCount": 1 }),
    );
    assert_eq!(patched.status(), 200);
    assert_eq!(patched.json::<Value>().unwrap()["backlogCount"], 1);
    check_now(&admin, subscription);
    assert_eq!(audio_file_count(&library), 1);
    assert!(library.join("Old Show/2025-12-02 Old Two.mp3").exists());

    // Pausing leaves the backlog as it is.
    let paused = admin.patch(
        &format!("podcasts/subscriptions/{subscription}"),
        json!({ "paused": true }),
    );
    assert_eq!(paused.json::<Value>().unwrap()["backlogCount"], 1);

    // Null is All: the rest follow. Absent leaves the backlog alone.
    let all = admin.patch(
        &format!("podcasts/subscriptions/{subscription}"),
        json!({ "backlogCount": null }),
    );
    assert!(all.json::<Value>().unwrap()["backlogCount"].is_null());
    let untouched = admin.patch(
        &format!("podcasts/subscriptions/{subscription}"),
        json!({ "paused": false }),
    );
    assert!(untouched.json::<Value>().unwrap()["backlogCount"].is_null());
    check_now(&admin, subscription);
    assert_eq!(audio_file_count(&library), 2);

    let negative = admin.patch(
        &format!("podcasts/subscriptions/{subscription}"),
        json!({ "backlogCount": -1 }),
    );
    assert_eq!(negative.status(), 400);
    let _ = std::fs::remove_dir_all(&library);
}

/// The listing reports the caller's standing with the Podcast Library, so the
/// client can tell unset from refused without probing the subscribe endpoints.
#[test]
fn the_listing_says_whether_the_podcast_library_is_ready_unset_or_refused() {
    fn library_state(api: &Api) -> Value {
        let response = api.get("podcasts/subscriptions");
        assert_eq!(response.status(), 200);
        response.json::<Value>().unwrap()["library"].clone()
    }

    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let folder_id = temp_music_folder(&admin, "library-state");
    let user_id = admin.create_user("library-state-listener");
    let listener = admin.as_user("library-state-listener");

    assert_eq!(library_state(&listener), "notChosen");

    choose_podcast_library(&admin, folder_id);
    assert!(admin
        .put(
            &format!("users/{user_id}/library-access"),
            json!({ "folderIds": [folder_id] })
        )
        .status()
        .is_success());
    assert_eq!(library_state(&listener), "ready");

    assert!(admin
        .put(
            &format!("users/{user_id}/library-access"),
            json!({ "folderIds": [] })
        )
        .status()
        .is_success());
    assert_eq!(library_state(&listener), "noAccess");
}

/// A feed whose items carry explicit guids: `(guid, title, day of December 2025, audio path)`.
fn guid_show_xml(base: &str, items: &[(&str, &str, u32, &str)]) -> String {
    let items: String = items
        .iter()
        .map(|(guid, title, day, path)| {
            format!(
                r#"<item><title>{title}</title><guid>{guid}</guid><pubDate>{day:02} Dec 2025 10:00:00 GMT</pubDate><enclosure url="{base}{path}" type="audio/mpeg" length="1"/></item>"#
            )
        })
        .collect();
    format!(
        r#"<?xml version="1.0"?>
<rss version="2.0"><channel><title>ABS Show</title>{items}</channel></rss>"#
    )
}

/// Runs `statements` against the SQLite file at `path`, creating it.
fn run_sqlite(path: &Path, statements: &[String]) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let options = sqlx::sqlite::SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true);
            let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
            for statement in statements {
                sqlx::query(sqlx::AssertSqlSafe(statement.as_str()))
                    .execute(&pool)
                    .await
                    .unwrap();
            }
            pool.close().await;
        });
}

/// Runs the `import-audiobookshelf` command against the test server's database.
fn run_abs_import(server: &TestServer, abs_db: &Path, username: &str) -> std::process::Output {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_ferrotune"));
    server.prepare_command(&mut command);
    command
        .arg("import-audiobookshelf")
        .arg("--abs-db")
        .arg(abs_db)
        .arg("--user")
        .arg(username)
        .output()
        .unwrap()
}

/// The `user_id`'s episode state column for the episode with `guid`.
fn abs_state(server: &TestServer, user_id: i64, guid: &str, column: &str) -> Option<i64> {
    sql_scalar(
        server,
        &format!(
            "SELECT s.{column} FROM podcast_episode_user_states s \
             JOIN podcast_episodes e ON e.id = s.episode_id \
             WHERE s.user_id = {user_id} AND e.guid = '{guid}'"
        ),
    )
}

#[test]
fn audiobookshelf_import_subscribes_links_episodes_and_progress_and_reruns_cleanly() {
    let feeds = spawn_feed_server();
    let base = feeds.url("");
    feeds.publish(
        "/abs-show.xml",
        guid_show_xml(
            &base,
            &[
                ("feed-guid-1", "Matched By Guid", 1, "/abs-1.mp3"),
                ("feed-guid-2", "Matched By Url", 2, "/abs-2.mp3"),
                ("feed-guid-3", "Matched By Title", 3, "/abs-3.mp3"),
            ],
        ),
    );
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    // The folder comes first: a user only gets access to folders that exist when created.
    let folder_id = temp_music_folder(&admin, "abs-import");
    let user_id = admin.create_user("abs-listener");

    let abs_db = std::env::temp_dir().join(format!("abs-import-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&abs_db);
    let abs_feed = feeds.url("/abs-show.xml");
    let secret_feed = feeds.url("/missing.xml?token=secret-token");
    let gone_audio = feeds.url("/gone.mp3");
    run_sqlite(
        &abs_db,
        &[
            "CREATE TABLE users (id TEXT, username TEXT, type TEXT)".to_string(),
            "INSERT INTO users VALUES ('abs-root', 'root', 'root')".to_string(),
            "CREATE TABLE podcasts (id TEXT, title TEXT, author TEXT, feedURL TEXT)".to_string(),
            format!(
                "INSERT INTO podcasts (id, title, feedURL) VALUES \
                 ('pod-broken', 'AAA Broken Show', '{secret_feed}'), ('pod-abs', 'ABS Show', '{abs_feed}')"
            ),
            "CREATE TABLE podcastEpisodes (id TEXT, podcastId TEXT, title TEXT, description TEXT, \
             pubDate TEXT, publishedAt TEXT, enclosureURL TEXT, extraData TEXT)"
                .to_string(),
            format!(
                "INSERT INTO podcastEpisodes VALUES \
                 ('ep-guid', 'pod-abs', 'Matched By Guid', NULL, 'Mon, 01 Dec 2025 10:00:00 +0000', \
                  '2025-12-01 10:00:00.000 +00:00', '{base}/abs-1.mp3', '{{\"guid\":\"feed-guid-1\"}}'), \
                 ('ep-url', 'pod-abs', 'Matched By Url', NULL, 'Tue, 02 Dec 2025 10:00:00 +0000', \
                  '2025-12-02 10:00:00.000 +00:00', '{base}/abs-2.mp3', '{{\"guid\":\"old-guid-2\"}}'), \
                 ('ep-title', 'pod-abs', 'Matched By Title', NULL, 'Wed, 03 Dec 2025 10:05:00 +0000', \
                  '2025-12-03 10:05:00.000 +00:00', '{base}/old-host.mp3', '{{\"guid\":\"old-guid-3\"}}'), \
                 ('ep-gone', 'pod-abs', 'Gone From Feed', 'Show notes for gone', 'Sat, 01 Nov 2025 08:00:00 +0000', \
                  '2025-11-01 08:00:00.000 +00:00', '{gone_audio}', '{{\"guid\":\"gone-guid\"}}')"
            ),
            "CREATE TABLE mediaProgresses (id TEXT, mediaItemId TEXT, mediaItemType TEXT, \
             currentTime REAL, duration REAL, isFinished INTEGER, userId TEXT)"
                .to_string(),
            "INSERT INTO mediaProgresses VALUES \
             ('p1', 'ep-guid', 'podcastEpisode', 300.0, 300.0, 1, 'abs-root'), \
             ('p2', 'ep-url', 'podcastEpisode', 42.5, 600.0, 0, 'abs-root'), \
             ('p3', 'ep-gone', 'podcastEpisode', 570.0, 600.0, 0, 'abs-root')"
                .to_string(),
        ],
    );

    // Nothing is imported until the Podcast Library is chosen.
    let refused = run_abs_import(&server, &abs_db, "abs-listener");
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("isn't chosen"));

    choose_podcast_library(&admin, folder_id);

    let first = run_abs_import(&server, &abs_db, "abs-listener");
    let stdout = String::from_utf8_lossy(&first.stdout).to_string();
    let stderr = String::from_utf8_lossy(&first.stderr).to_string();
    assert!(
        first.status.success(),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    // The broken feed is reported and the show after it still imports.
    assert!(stdout.contains("AAA Broken Show: failed:"), "{stdout}");
    assert!(stdout.contains("ABS Show: subscribed"), "{stdout}");
    assert!(stdout.contains("1 subscribed, 0 already subscribed, 1 failed."));
    assert!(stdout.contains(
        "episodes: 1 matched by guid, 1 by audio URL, 1 by title and date, 1 created from Audiobookshelf, 0 without an audio URL"
    ));
    assert!(stdout.contains("progress: 2 played, 1 resume positions"));
    // Private feed tokens never reach the output.
    assert!(!stdout.contains("secret-token") && !stderr.contains("secret-token"));

    let feed_id = sql_scalar(
        &server,
        &format!("SELECT id FROM podcast_feeds WHERE url = '{abs_feed}'"),
    )
    .unwrap();
    // Archive with a zero backlog, and the subscription is the only one.
    assert_eq!(
        sql_text(
            &server,
            &format!("SELECT retention FROM podcast_subscriptions WHERE user_id = {user_id}")
        )
        .as_deref(),
        Some("archive")
    );
    assert_eq!(
        sql_scalar(
            &server,
            &format!("SELECT backlog_count FROM podcast_subscriptions WHERE user_id = {user_id}")
        ),
        Some(0)
    );
    assert_eq!(
        sql_scalar(
            &server,
            &format!("SELECT COUNT(*) FROM podcast_subscriptions WHERE user_id = {user_id}")
        ),
        Some(1)
    );

    // Three feed episodes plus the one the feed dropped, which is created from its metadata.
    assert_eq!(
        sql_scalar(
            &server,
            &format!("SELECT COUNT(*) FROM podcast_episodes WHERE feed_id = {feed_id}")
        ),
        Some(4)
    );
    assert_eq!(
        sql_text(
            &server,
            "SELECT audio_url || ' | ' || show_notes || ' | ' || published_at FROM podcast_episodes WHERE guid = 'gone-guid'"
        )
        .map(|text| text.starts_with(&format!("{gone_audio} | Show notes for gone | 2025-11-01"))),
        Some(true)
    );

    // Every imported episode is fetched and Wanted; progress lands on its episode.
    assert_eq!(
        sql_scalar(
            &server,
            &format!("SELECT COUNT(*) FROM podcast_episode_wanted WHERE user_id = {user_id}")
        ),
        Some(4)
    );
    for guid in ["feed-guid-1", "feed-guid-2", "feed-guid-3", "gone-guid"] {
        assert_eq!(
            abs_state(&server, user_id, guid, "fetched"),
            Some(1),
            "{guid}"
        );
        assert_eq!(
            abs_state(&server, user_id, guid, "discarded"),
            Some(0),
            "{guid}"
        );
    }
    assert_eq!(
        abs_state(&server, user_id, "feed-guid-1", "played"),
        Some(1)
    );
    assert_eq!(
        abs_state(&server, user_id, "feed-guid-2", "played"),
        Some(0)
    );
    assert_eq!(
        abs_state(&server, user_id, "feed-guid-3", "played"),
        Some(0)
    );
    // The episode played near its end has no resume position; the finished one has none either.
    assert_eq!(abs_state(&server, user_id, "gone-guid", "played"), Some(1));
    assert_eq!(
        sql_text(
            &server,
            &format!(
                "SELECT group_concat(ifnull(s.position_ms, '-')) FROM podcast_episode_user_states s \
                 JOIN podcast_episodes e ON e.id = s.episode_id \
                 WHERE s.user_id = {user_id} AND e.guid IN ('feed-guid-1', 'gone-guid')"
            )
        )
        .as_deref(),
        Some("-,-")
    );
    assert_eq!(
        abs_state(&server, user_id, "feed-guid-2", "position_ms"),
        Some(42_500)
    );

    // Ferrotune's own state wins: discard an episode, and a rerun must leave it discarded.
    sql_execute(
        &server,
        &format!(
            "UPDATE podcast_episode_user_states SET discarded = 1 \
             WHERE user_id = {user_id} AND episode_id = (SELECT id FROM podcast_episodes WHERE guid = 'feed-guid-1')"
        ),
    );
    // A second run prints the same story and changes no row, timestamps included.
    let snapshot = |server: &TestServer| {
        [
            "SELECT group_concat(subscribed_at || paused) FROM podcast_subscriptions",
            "SELECT group_concat(id || guid || audio_url) FROM podcast_episodes",
            "SELECT group_concat(updated_at || played || fetched || discarded || ifnull(position_ms, '-')) FROM podcast_episode_user_states",
        ]
        .map(|sql| sql_text(server, sql))
    };
    let before = snapshot(&server);
    let second = run_abs_import(&server, &abs_db, "abs-listener");
    let stdout = String::from_utf8_lossy(&second.stdout).to_string();
    assert!(second.status.success());
    assert!(stdout.contains("ABS Show: already subscribed"), "{stdout}");
    assert!(stdout.contains("0 subscribed, 1 already subscribed, 1 failed."));
    assert_eq!(snapshot(&server), before);
    assert_eq!(
        abs_state(&server, user_id, "feed-guid-1", "discarded"),
        Some(1)
    );

    // Nothing was written, so the summary reports no new episodes or progress.
    assert!(stdout.contains(
        "  episodes: 0 matched by guid, 0 by audio URL, 0 by title and date, 0 created from Audiobookshelf, 0 without an audio URL"
    ), "{stdout}");
    assert!(
        stdout.contains("  progress: 0 played, 0 resume positions"),
        "{stdout}"
    );

    let _ = std::fs::remove_file(&abs_db);
}

#[test]
fn playback_speed_is_per_subscription_and_checked_on_patch() {
    let feeds = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let _library = podcast_library(&admin, "speed");
    admin.create_user("speed-listener");
    let listener = admin.as_user("speed-listener");
    let url = feeds.url("/feed.xml");
    let subscription = subscribe_and_check(&admin, &url, "rolling", Some(1));
    let listener_subscription = subscribe_and_check(&listener, &url, "archive", None);
    let path = format!("podcasts/subscriptions/{subscription}");

    let listed: Value = admin.get("podcasts/subscriptions").json().unwrap();
    assert_eq!(listed["subscriptions"][0]["playbackSpeed"], 1.0);
    for speed in [0.4, 3.5, 0.0] {
        assert_eq!(
            admin
                .patch(&path, json!({ "playbackSpeed": speed }))
                .status(),
            400,
            "{speed} is out of range"
        );
    }
    // A refused speed leaves the stored one alone.
    assert_eq!(
        episodes_of(&admin, subscription)["episodes"][0]["playbackSpeed"],
        1.0
    );

    for speed in [0.5, 1.5, 3.0] {
        let patched: Value = admin
            .patch(&path, json!({ "playbackSpeed": speed }))
            .json()
            .unwrap();
        assert_eq!(patched["playbackSpeed"], speed);
    }
    let patched: Value = admin
        .patch(&path, json!({ "playbackSpeed": 1.5 }))
        .json()
        .unwrap();
    assert_eq!(patched["playbackSpeed"], 1.5);
    // Other fields leave the speed alone.
    let paused: Value = admin
        .patch(&path, json!({ "paused": true }))
        .json()
        .unwrap();
    assert_eq!(paused["playbackSpeed"], 1.5);

    // Episodes carry the caller's speed, and so does the view behind a Song.
    let listing = episodes_of(&admin, subscription);
    assert!(listing["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|episode| episode["playbackSpeed"] == 1.5));
    let song_id = listing["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|episode| episode["songId"].as_str())
        .expect("the rolling subscription keeps one episode downloaded")
        .to_string();
    let song: Value = admin
        .get(&format!("podcasts/songs/{song_id}/episode"))
        .json()
        .unwrap();
    assert_eq!(song["playbackSpeed"], 1.5);

    // The other user's subscription to the same feed keeps its own speed.
    let theirs = episodes_of(&listener, listener_subscription);
    assert!(theirs["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|episode| episode["playbackSpeed"] == 1.0));
    assert_eq!(
        listener
            .patch(&path, json!({ "playbackSpeed": 2.0 }))
            .status(),
        404
    );
}
