//! Podcast subscriptions end to end: a local HTTP server serves RSS feeds;
//! subscribing stores the feed and its episodes, and the background check
//! records when it ran.

mod common;

use common::{TestServer, TestServerConfig};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

/// Serves every `/feed*` path as a two-episode show, `/huge` as a body over the
/// feed size cap, and anything else as HTML.
fn spawn_feed_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let feed = format!(
        r#"<?xml version="1.0"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
  <channel>
    <title>Test Show</title>
    <itunes:author>Test Author</itunes:author>
    <item>
      <title>Episode One</title>
      <pubDate>Mon, 01 Dec 2025 10:00:00 GMT</pubDate>
      <enclosure url="{base}/episode-1.mp3" type="audio/mpeg" length="1"/>
    </item>
    <item>
      <title>Episode Two</title>
      <pubDate>Tue, 02 Dec 2025 10:00:00 GMT</pubDate>
      <enclosure url="{base}/episode-2.mp3" type="audio/mpeg" length="1"/>
    </item>
  </channel>
</rss>"#
    );
    let huge = vec![b'x'; 21 * 1024 * 1024];
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request_line = String::new();
            BufReader::new(&stream)
                .read_line(&mut request_line)
                .unwrap();
            let (content_type, body): (&str, &[u8]) = match request_line.split(' ').nth(1) {
                Some(path) if path.starts_with("/feed") => ("application/rss+xml", feed.as_bytes()),
                Some("/huge") => ("application/rss+xml", &huge),
                _ => ("text/html", b"<html><body>nope</body></html>"),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(body);
        }
    });
    base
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

/// The id of the first music folder, which the test server seeds.
fn first_folder_id(api: &Api) -> i64 {
    let folders: Value = api.get("music-folders").json().unwrap();
    folders["musicFolders"][0]["id"].as_i64().unwrap()
}

fn choose_podcast_library(api: &Api, folder_id: i64) {
    let updated = api.put("config", json!({ "podcastLibraryFolderId": folder_id }));
    assert_eq!(updated.status(), 200);
}

#[test]
fn podcasts_are_off_until_an_admin_chooses_a_library_the_user_can_access() {
    let feed_url = format!("{}/feed.xml", spawn_feed_server());
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    let folder_id = first_folder_id(&admin);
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
    let feed_url = format!("{}/feed.xml", spawn_feed_server());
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
    let feed_base = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    choose_podcast_library(&admin, first_folder_id(&admin));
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
    let feed_base = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let admin = admin_api(&server);
    choose_podcast_library(&admin, first_folder_id(&admin));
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
