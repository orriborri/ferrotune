-- Podcast subscriptions. The poller downloads new episodes of each feed into
-- its music folder, where the scanner indexes them like any other song.
CREATE TABLE IF NOT EXISTS podcast_feeds (
    id BIGSERIAL PRIMARY KEY,
    music_folder_id BIGINT NOT NULL REFERENCES music_folders(id) ON DELETE CASCADE,
    url TEXT NOT NULL UNIQUE,
    title TEXT,
    last_checked_at TIMESTAMPTZ,
    last_error TEXT
);
