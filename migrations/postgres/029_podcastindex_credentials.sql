-- Per-user Podcast Index API key and secret for the Podcast Directory search
ALTER TABLE users ADD COLUMN podcastindex_api_key TEXT;
ALTER TABLE users ADD COLUMN podcastindex_api_secret TEXT;
