-- Playback speed the user set for this show; the player applies it to its Episodes.
ALTER TABLE podcast_subscriptions ADD COLUMN playback_speed DOUBLE PRECISION NOT NULL DEFAULT 1.0;
