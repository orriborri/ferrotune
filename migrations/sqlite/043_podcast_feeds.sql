-- Podcasts. A feed is one RSS URL shared by every user who follows it. Its
-- episodes are identified by guid and point at a song once downloaded.
CREATE TABLE IF NOT EXISTS podcast_feeds (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    url TEXT NOT NULL UNIQUE,
    title TEXT,
    author TEXT,
    description TEXT,
    categories TEXT,  -- JSON array of strings
    artwork_url TEXT,
    website TEXT,
    language TEXT,
    last_checked_at TIMESTAMP,
    last_error TEXT
);

CREATE TABLE IF NOT EXISTS podcast_episodes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    feed_id INTEGER NOT NULL REFERENCES podcast_feeds(id) ON DELETE CASCADE,
    guid TEXT NOT NULL,
    audio_url TEXT NOT NULL,
    title TEXT NOT NULL,
    show_notes TEXT,
    artwork_url TEXT,
    published_at TIMESTAMP,
    duration_seconds INTEGER,
    season INTEGER,
    episode_number INTEGER,
    link TEXT,
    song_id TEXT REFERENCES songs(id) ON DELETE SET NULL,
    first_seen_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,  -- set on insert only
    UNIQUE(feed_id, guid)
);

CREATE INDEX IF NOT EXISTS idx_podcast_episodes_song ON podcast_episodes(song_id);

CREATE TABLE IF NOT EXISTS podcast_subscriptions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    feed_id INTEGER NOT NULL REFERENCES podcast_feeds(id) ON DELETE CASCADE,
    retention TEXT NOT NULL CHECK(retention IN ('archive', 'rolling')),
    rolling_count INTEGER CHECK(rolling_count > 0),
    backlog_count INTEGER CHECK(backlog_count >= 0),  -- NULL means All
    paused BOOLEAN NOT NULL DEFAULT 0,
    paused_at TIMESTAMP,  -- when paused became true; NULL while unpaused
    subscribed_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CHECK ((retention = 'rolling') = (rolling_count IS NOT NULL)),
    UNIQUE(user_id, feed_id)
);

CREATE INDEX IF NOT EXISTS idx_podcast_subscriptions_feed ON podcast_subscriptions(feed_id);

CREATE TABLE IF NOT EXISTS podcast_subscription_labels (
    subscription_id INTEGER NOT NULL REFERENCES podcast_subscriptions(id) ON DELETE CASCADE,
    label TEXT NOT NULL,
    PRIMARY KEY (subscription_id, label)
);

CREATE TABLE IF NOT EXISTS podcast_episode_user_states (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    episode_id INTEGER NOT NULL REFERENCES podcast_episodes(id) ON DELETE CASCADE,
    discarded BOOLEAN NOT NULL DEFAULT 0,
    fetched BOOLEAN NOT NULL DEFAULT 0,
    played BOOLEAN NOT NULL DEFAULT 0,
    position_ms INTEGER,
    updated_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (user_id, episode_id)
);

CREATE INDEX IF NOT EXISTS idx_podcast_episode_user_states_episode ON podcast_episode_user_states(episode_id);

-- Episodes each subscriber Wants, materialised by reconcile_feed. A Podcast
-- Library song is visible to a user only through a row here.
CREATE TABLE IF NOT EXISTS podcast_episode_wanted (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    episode_id INTEGER NOT NULL REFERENCES podcast_episodes(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, episode_id)
);

CREATE INDEX IF NOT EXISTS idx_podcast_episode_wanted_episode ON podcast_episode_wanted(episode_id);
