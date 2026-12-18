package com.ferrotune.core.media

import com.ferrotune.core.network.generated.PodcastEpisodeView
import org.junit.Assert.assertEquals
import org.junit.Test

class PlaybackSpeedTest {
    private fun episode(speed: Double) = PodcastEpisodeView(
        id = 1,
        subscriptionId = 2,
        title = "Episode",
        songId = "ep",
        started = false,
        played = false,
        positionMs = 0,
        discarded = false,
        fetched = true,
        playbackSpeed = speed,
    )

    @Test
    fun episodePlaysAtItsShowSpeedWhenOwned() {
        assertEquals(2.5f, engineSpeed(episode(2.5), owned = true))
    }

    @Test
    fun musicAndUnownedPlaybackAreAtNormalSpeed() {
        assertEquals(1f, engineSpeed(null, owned = true))
        assertEquals(1f, engineSpeed(episode(2.5), owned = false))
    }

    @Test
    fun speedsAreFormattedAsWholeOrDecimal() {
        assertEquals("1×", formatPlaybackSpeed(1.0))
        assertEquals("1.25×", formatPlaybackSpeed(1.25))
        assertEquals(listOf(0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0), PODCAST_PLAYBACK_SPEEDS)
    }
}
