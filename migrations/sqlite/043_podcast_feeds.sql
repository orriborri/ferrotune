-- Podcast subscriptions. The poller downloads new episodes of each feed into
-- its music folder, where the scanner indexes them like any other song.
CREATE TABLE IF NOT EXISTS podcast_feeds (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    music_folder_id INTEGER NOT NULL,
    url TEXT NOT NULL UNIQUE,
    title TEXT,
    last_checked_at DATETIME,
    last_error TEXT,
    FOREIGN KEY (music_folder_id) REFERENCES music_folders(id) ON DELETE CASCADE
);
