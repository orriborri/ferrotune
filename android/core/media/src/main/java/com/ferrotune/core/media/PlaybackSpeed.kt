package com.ferrotune.core.media

import com.ferrotune.core.network.generated.PodcastEpisodeView

/** The speeds a podcast Episode plays at, in menu order (web `PLAYBACK_SPEEDS`). */
val PODCAST_PLAYBACK_SPEEDS: List<Double> = listOf(0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0)

fun formatPlaybackSpeed(speed: Double): String =
    (if (speed % 1.0 == 0.0) speed.toInt().toString() else speed.toString()) + "×"

/**
 * The engine's speed: the Episode's show speed while this device owns playback
 * and the current item is an Episode. Music, and playback owned elsewhere, is 1x.
 */
fun engineSpeed(episode: PodcastEpisodeView?, owned: Boolean): Float =
    if (owned && episode != null) episode.playbackSpeed.toFloat() else 1f
