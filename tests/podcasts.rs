//! Podcast subscriptions end to end: a local HTTP server serves an RSS feed and
//! an episode; subscribing downloads, tags and indexes it in the music folder.

mod common;

use common::{fixtures_dir, TestServer, TestServerConfig};
use ferrotune::api::common::tag_io;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

/// Serves `/feed.xml`, `/not-a-feed` and `/episode.mp3`; returns the base URL.
fn spawn_feed_server(episode: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let feed = format!(
        r#"<?xml version="1.0"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
  <channel>
    <title>Test Show</title>
    <item>
      <title>Episode One</title>
      <itunes:title>Episode One (itunes)</itunes:title>
      <pubDate>Tue, 02 Dec 2025 10:00:00 GMT</pubDate>
      <enclosure url="{base}/episode.mp3" type="audio/mpeg" length="{}"/>
    </item>
  </channel>
</rss>"#,
        episode.len()
    );
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request_line = String::new();
            BufReader::new(&stream)
                .read_line(&mut request_line)
                .unwrap();
            let (content_type, body): (&str, &[u8]) = match request_line.split(' ').nth(1) {
                Some("/feed.xml") => ("application/rss+xml", feed.as_bytes()),
                Some("/episode.mp3") => ("audio/mpeg", &episode),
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

#[test]
fn subscribing_downloads_tags_and_indexes_episodes() {
    let episode = fixtures_dir().join("music/simple.mp3");
    if !episode.exists() {
        eprintln!("Skipping: run scripts/generate-test-fixtures.sh first");
        return;
    }
    let feed_base = spawn_feed_server(std::fs::read(&episode).unwrap());

    let music_dir = std::env::temp_dir().join(format!(
        "ferrotune_podcasts_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&music_dir).unwrap();
    let server = TestServer::with_config(TestServerConfig {
        music_path: Some(music_dir.clone()),
        ..Default::default()
    })
    .expect("server starts");
    let client = reqwest::blocking::Client::new();
    let api = |method: reqwest::Method, path: &str| {
        client
            .request(method, server.api_url(path))
            .basic_auth(&server.admin_user, Some(&server.admin_password))
    };

    let folders: Value = api(reqwest::Method::GET, "music-folders")
        .send()
        .unwrap()
        .json()
        .unwrap();
    let folder_id = folders["musicFolders"][0]["id"].as_i64().unwrap();

    let not_a_feed = api(reqwest::Method::POST, "podcasts/feeds")
        .json(&json!({ "url": format!("{feed_base}/not-a-feed"), "musicFolderId": folder_id }))
        .send()
        .unwrap();
    assert_eq!(not_a_feed.status(), 400);

    let feed_url = format!("{feed_base}/feed.xml");
    let created = api(reqwest::Method::POST, "podcasts/feeds")
        .json(&json!({ "url": feed_url, "musicFolderId": folder_id }))
        .send()
        .unwrap();
    assert_eq!(created.status(), 201);
    let created: Value = created.json().unwrap();
    assert_eq!(created["title"], "Test Show");
    let feed_id = created["id"].as_i64().unwrap();

    let duplicate = api(reqwest::Method::POST, "podcasts/feeds")
        .json(&json!({ "url": feed_url, "musicFolderId": folder_id }))
        .send()
        .unwrap();
    assert_eq!(duplicate.status(), 409);

    // The first sync runs in the background after the subscription is created.
    let deadline = Instant::now() + Duration::from_secs(30);
    let feed = loop {
        let feeds: Value = api(reqwest::Method::GET, "podcasts/feeds")
            .send()
            .unwrap()
            .json()
            .unwrap();
        let feed = feeds["feeds"][0].clone();
        if !feed["lastCheckedAt"].is_null() {
            break feed;
        }
        assert!(Instant::now() < deadline, "feed was never synced: {feed}");
        std::thread::sleep(Duration::from_millis(200));
    };
    assert!(feed["lastError"].is_null(), "sync failed: {feed}");

    let downloaded = music_dir.join("Test Show/2025-12-02 Episode One.mp3");
    let tags = tag_io::read_tags(&downloaded).expect("episode downloaded");
    let tag = |key: &str| {
        tags.tags
            .iter()
            .find(|entry| entry.key == key)
            .map(|entry| entry.value.clone())
    };
    assert_eq!(tag("TITLE").as_deref(), Some("Episode One"));
    assert_eq!(tag("ALBUM").as_deref(), Some("Test Show"));
    assert_eq!(tag("GENRE").as_deref(), Some("Podcast"));
    assert!(
        !music_dir
            .join("Test Show/2025-12-02 Episode One.mp3.part")
            .exists(),
        "partial download left behind"
    );

    let songs: Value = api(reqwest::Method::GET, "songs/random?size=100")
        .send()
        .unwrap()
        .json()
        .unwrap();
    let indexed = songs.to_string();
    assert!(
        indexed.contains("Episode One") && indexed.contains("Test Show"),
        "episode not indexed: {indexed}"
    );

    let deleted = api(
        reqwest::Method::DELETE,
        &format!("podcasts/feeds/{feed_id}"),
    )
    .send()
    .unwrap();
    assert_eq!(deleted.status(), 204);
    let deleted_again = api(
        reqwest::Method::DELETE,
        &format!("podcasts/feeds/{feed_id}"),
    )
    .send()
    .unwrap();
    assert_eq!(deleted_again.status(), 404);
    assert!(
        downloaded.exists(),
        "unsubscribing keeps downloaded episodes"
    );

    let _ = std::fs::remove_dir_all(&music_dir);
}
