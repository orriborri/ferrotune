//! Podcast subscriptions end to end: a local HTTP server serves an RSS feed;
//! subscribing stores the feed and its episodes, and the poller records checks.

mod common;

use common::{TestServer, TestServerConfig};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

/// Serves `/feed.xml` and `/not-a-feed`; returns the base URL.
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
      <itunes:title>Episode One (itunes)</itunes:title>
      <pubDate>Tue, 02 Dec 2025 10:00:00 GMT</pubDate>
      <enclosure url="{base}/episode.mp3" type="audio/mpeg" length="1"/>
    </item>
  </channel>
</rss>"#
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
fn subscribing_stores_the_feed_and_records_checks() {
    let feed_base = spawn_feed_server();
    let server = TestServer::with_config(TestServerConfig::default()).expect("server starts");
    let client = reqwest::blocking::Client::new();
    let api = |method: reqwest::Method, path: &str| {
        client
            .request(method, server.api_url(path))
            .basic_auth(&server.admin_user, Some(&server.admin_password))
    };

    let not_a_feed = api(reqwest::Method::POST, "podcasts/feeds")
        .json(&json!({ "url": format!("{feed_base}/not-a-feed") }))
        .send()
        .unwrap();
    assert_eq!(not_a_feed.status(), 400);

    let feed_url = format!("{feed_base}/feed.xml");
    let created = api(reqwest::Method::POST, "podcasts/feeds")
        .json(&json!({ "url": feed_url }))
        .send()
        .unwrap();
    assert_eq!(created.status(), 201);
    let created: Value = created.json().unwrap();
    assert_eq!(created["title"], "Test Show");
    let feed_id = created["id"].as_i64().unwrap();

    let duplicate = api(reqwest::Method::POST, "podcasts/feeds")
        .json(&json!({ "url": feed_url }))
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
    assert_eq!(feed["id"], feed_id);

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
}
