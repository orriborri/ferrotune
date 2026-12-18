package com.ferrotune.core.media

import com.ferrotune.core.network.generated.PodcastEpisodeView
import java.io.IOException
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PodcastProgressTrackerTest {
    private class FakePodcastApi(
        private val episodes: Map<String, PodcastEpisodeView> = emptyMap(),
        private val failSpeed: Boolean = false,
    ) : PodcastProgressApi {
        val lookups = mutableListOf<String>()
        val saves = mutableListOf<Pair<Long, Long>>()
        val speeds = mutableListOf<Pair<Long, Double>>()
        var failNextLookup = false

        override suspend fun setShowSpeed(subscriptionId: Long, speed: Double) {
            if (failSpeed) throw IOException("offline")
            speeds += subscriptionId to speed
        }

        override suspend fun songEpisode(songId: String): PodcastEpisodeView? {
            lookups += songId
            if (failNextLookup) {
                failNextLookup = false
                throw IOException("offline")
            }
            return episodes[songId]
        }

        override suspend fun saveProgress(episodeId: Long, positionMs: Long) {
            saves += episodeId to positionMs
        }
    }

    /** The engine state the tracker reads; a seek moves the position like the player does. */
    private class FakeEngine {
        var owner = true
        var playing = false
        var position = 0L
        var duration = 600_000L
        var now = 0L
        var episodeChanges = 0
        val seeks = mutableListOf<Long>()
        val notEpisodes = mutableSetOf<String>()

        fun tracker(scope: TestScope, api: FakePodcastApi) = PodcastProgressTracker(
            api = api,
            scope = scope,
            isOwner = { owner },
            isPlaying = { playing },
            positionMs = { position },
            durationMs = { duration },
            seekTo = { seeks += it; position = it },
            now = { now },
            notEpisodeSongIds = notEpisodes,
            onEpisodeChanged = { episodeChanges++ },
        )
    }

    private fun episode(
        id: Long = 7,
        started: Boolean = true,
        positionMs: Long = 90_000,
        durationSeconds: Long? = 600,
        playbackSpeed: Double = 1.0,
    ) = PodcastEpisodeView(
        id = id,
        subscriptionId = 1,
        title = "Episode",
        durationSeconds = durationSeconds,
        songId = "ep",
        started = started,
        played = false,
        positionMs = positionMs,
        discarded = false,
        fetched = true,
        playbackSpeed = playbackSpeed,
    )

    /** Plays for [seconds] at one tick per second, as the engine's progress runnable does. */
    private fun FakeEngine.play(tracker: PodcastProgressTracker, seconds: Int) {
        repeat(seconds) {
            now += 1_000
            position += 1_000
            tracker.onProgress()
        }
    }

    @Test
    fun ownerSeeksAStartedEpisodeOnceWhenItPlays() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode()))
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)

        tracker.onItemChanged("ep")
        advanceUntilIdle()
        assertEquals(listOf(90_000L), engine.seeks)

        engine.playing = false
        tracker.onPlayingChanged(false)
        engine.playing = true
        tracker.onPlayingChanged(true)
        advanceUntilIdle()
        assertEquals(listOf(90_000L), engine.seeks)
    }

    @Test
    fun resumeWaitsForPlaybackToStart() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode()))
        val engine = FakeEngine()
        val tracker = engine.tracker(this, api)

        tracker.onItemChanged("ep")
        advanceUntilIdle()
        assertEquals(emptyList<Long>(), engine.seeks)

        engine.playing = true
        tracker.onPlayingChanged(true)
        assertEquals(listOf(90_000L), engine.seeks)
    }

    @Test
    fun unstartedEpisodeIsNotSeeked() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(started = false, positionMs = 0)))
        val engine = FakeEngine().apply { playing = true }

        engine.tracker(this, api).onItemChanged("ep")
        advanceUntilIdle()

        assertEquals(emptyList<Long>(), engine.seeks)
    }

    @Test
    fun followerNeitherLooksUpSeeksNorSaves() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode()))
        val engine = FakeEngine().apply { owner = false; playing = true }
        val tracker = engine.tracker(this, api)

        tracker.onItemChanged("ep")
        engine.play(tracker, 40)
        engine.playing = false
        tracker.onPlayingChanged(false)
        advanceUntilIdle()

        assertEquals(emptyList<String>(), api.lookups)
        assertEquals(emptyList<Long>(), engine.seeks)
        assertEquals(emptyList<Pair<Long, Long>>(), api.saves)
    }

    @Test
    fun takeoverMidEpisodeDoesNotSeekBack() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(positionMs = 30_000)))
        val engine = FakeEngine().apply { owner = false; playing = true; position = 200_000 }
        val tracker = engine.tracker(this, api)
        tracker.onItemChanged("ep")

        engine.owner = true
        engine.play(tracker, 1)
        advanceUntilIdle()

        assertEquals(listOf("ep"), api.lookups)
        assertEquals(emptyList<Long>(), engine.seeks)
    }

    @Test
    fun musicSongIsLookedUpOnlyOnce() = runTest {
        val api = FakePodcastApi()
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)

        tracker.onItemChanged("song")
        advanceUntilIdle()
        tracker.onItemChanged("other")
        advanceUntilIdle()
        tracker.onItemChanged("song")
        advanceUntilIdle()

        assertEquals(listOf("song", "other"), api.lookups)
        assertTrue(engine.notEpisodes.containsAll(listOf("song", "other")))
    }

    @Test
    fun failedLookupIsNotCachedAndResumesOnRetry() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode())).apply { failNextLookup = true }
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)

        tracker.onItemChanged("ep")
        advanceUntilIdle()
        assertEquals(emptyList<Long>(), engine.seeks)
        assertTrue(engine.notEpisodes.isEmpty())

        tracker.onItemChanged("other")
        advanceUntilIdle()
        tracker.onItemChanged("ep")
        advanceUntilIdle()

        assertEquals(listOf("ep", "other", "ep"), api.lookups)
        assertEquals(listOf(90_000L), engine.seeks)
    }

    @Test
    fun savesEveryFifteenSecondsWhilePlaying() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(started = false, positionMs = 0)))
        val engine = FakeEngine().apply { playing = true; now = 1_000_000 }
        val tracker = engine.tracker(this, api)
        tracker.onPlayingChanged(true)
        tracker.onItemChanged("ep")
        advanceUntilIdle()

        engine.play(tracker, 14)
        advanceUntilIdle()
        assertEquals(emptyList<Pair<Long, Long>>(), api.saves)

        engine.play(tracker, 1)
        advanceUntilIdle()
        assertEquals(listOf(7L to 15_000L), api.saves)
    }

    @Test
    fun periodicSaveSkipsTheLastThirtySecondsOfTheEpisode() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(started = false, positionMs = 0, durationSeconds = 60)))
        val engine = FakeEngine().apply { playing = true; duration = 60_000 }
        val tracker = engine.tracker(this, api)
        tracker.onPlayingChanged(true)
        tracker.onItemChanged("ep")
        advanceUntilIdle()

        engine.play(tracker, 45)
        advanceUntilIdle()
        // 15 s is saved; 30 s and later are within the last 30 s, so the mid-playback save waits.
        assertEquals(listOf(7L to 15_000L), api.saves)

        engine.playing = false
        tracker.onPlayingChanged(false)
        advanceUntilIdle()
        assertEquals(listOf(7L to 15_000L, 7L to 45_000L), api.saves)
    }

    @Test
    fun pausingSavesTheCurrentPosition() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(started = false, positionMs = 0)))
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)
        tracker.onItemChanged("ep")
        advanceUntilIdle()

        engine.play(tracker, 5)
        engine.playing = false
        tracker.onPlayingChanged(false)
        advanceUntilIdle()

        assertEquals(listOf(7L to 5_000L), api.saves)
    }

    @Test
    fun changingItemSavesTheEpisodeThatWasPlaying() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(started = false, positionMs = 0)))
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)
        tracker.onItemChanged("ep")
        advanceUntilIdle()

        engine.play(tracker, 5)
        tracker.onItemChanged("song")
        advanceUntilIdle()

        assertEquals(listOf(7L to 5_000L), api.saves)
    }

    @Test
    fun stopSavesWhatIsPending() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(started = false, positionMs = 0)))
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)
        tracker.onItemChanged("ep")
        advanceUntilIdle()

        engine.play(tracker, 3)
        tracker.onStop()
        advanceUntilIdle()

        assertEquals(listOf(7L to 3_000L), api.saves)
    }

    @Test
    fun goingBackToAnEarlierEpisodeResumesItAgain() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(positionMs = 90_000)))
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)
        tracker.onItemChanged("ep")
        advanceUntilIdle()
        assertEquals(listOf(90_000L), engine.seeks)

        tracker.onItemChanged("other")
        advanceUntilIdle()
        tracker.onItemChanged("ep")
        advanceUntilIdle()

        assertEquals(listOf(90_000L, 90_000L), engine.seeks)
    }

    @Test
    fun losingOwnershipMidEpisodeSavesOnceAndNothingMore() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(started = false, positionMs = 0)))
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)
        tracker.onItemChanged("ep")
        advanceUntilIdle()
        engine.play(tracker, 5)

        engine.owner = false
        engine.playing = false
        tracker.onPlayingChanged(false)
        advanceUntilIdle()
        assertEquals(listOf(7L to 5_000L), api.saves)

        engine.play(tracker, 20)
        tracker.onPlayingChanged(false)
        tracker.onStop()
        advanceUntilIdle()

        assertEquals(listOf(7L to 5_000L), api.saves)
    }

    @Test
    fun stopCancelsAnEpisodeLookupThatIsStillInFlight() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode()))
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)
        tracker.onItemChanged("ep")

        tracker.onStop()
        advanceUntilIdle()

        assertEquals(emptyList<String>(), api.lookups)
        assertEquals(emptyList<Long>(), engine.seeks)
    }

    @Test
    fun speedChangeAppliesAtOnceAndSavesTheShowSpeed() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode()))
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)
        tracker.onItemChanged("ep")
        advanceUntilIdle()

        tracker.setPlaybackSpeed(2.0)

        assertEquals(2.0, tracker.current?.playbackSpeed)
        assertEquals(listOf(1L to 2.0), api.speeds)
    }

    @Test
    fun failedSpeedSaveRestoresTheOldSpeedAndThrows() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode()), failSpeed = true)
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)
        tracker.onItemChanged("ep")
        advanceUntilIdle()

        var failed = false
        try {
            tracker.setPlaybackSpeed(2.0)
        } catch (e: IOException) {
            failed = true
        }

        assertTrue(failed)
        assertEquals(1.0, tracker.current?.playbackSpeed)
    }

    @Test
    fun changingItemDropsTheEpisodeSpeedUntilTheNewItemIsKnown() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(playbackSpeed = 2.5)))
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)
        tracker.onItemChanged("ep")
        advanceUntilIdle()
        assertEquals(2.5, tracker.current?.playbackSpeed)
        val changesBefore = engine.episodeChanges

        tracker.onItemChanged("music")
        advanceUntilIdle()

        assertNull(tracker.current)
        assertTrue(engine.episodeChanges > changesBefore)
    }

    @Test
    fun followerHasNoEpisodeSpeed() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(playbackSpeed = 2.5)))
        val engine = FakeEngine().apply { owner = false; playing = true }
        val tracker = engine.tracker(this, api)

        tracker.onItemChanged("ep")
        advanceUntilIdle()

        assertNull(tracker.current)
    }

    @Test
    fun positionUnderOneSecondIsNotSaved() = runTest {
        val api = FakePodcastApi(mapOf("ep" to episode(started = false, positionMs = 0)))
        val engine = FakeEngine().apply { playing = true }
        val tracker = engine.tracker(this, api)
        tracker.onItemChanged("ep")
        advanceUntilIdle()

        engine.position = 900
        tracker.onPlayingChanged(false)
        advanceUntilIdle()
        assertEquals(emptyList<Pair<Long, Long>>(), api.saves)

        engine.playing = true
        tracker.onPlayingChanged(true)
        engine.position = 1_500
        tracker.onPlayingChanged(false)
        advanceUntilIdle()
        assertEquals(listOf(7L to 1_500L), api.saves)
    }

    @Test
    fun absoluteDurationUsesTheTrackLengthFirst() {
        assertEquals(600_000L, absoluteDurationMs(trackDurationMs = 600_000, playerDurationMs = 120_000, seekOffsetMs = 480_000))
    }

    @Test
    fun absoluteDurationAddsTheSeekOffsetToTheRemainingStream() {
        // A transcoded seek-by-reload from 8 min reports only the remaining 2 min.
        assertEquals(600_000L, absoluteDurationMs(trackDurationMs = 0, playerDurationMs = 120_000, seekOffsetMs = 480_000))
    }

    @Test
    fun absoluteDurationIsZeroWhenUnknown() {
        assertEquals(0L, absoluteDurationMs(trackDurationMs = 0, playerDurationMs = Long.MIN_VALUE + 1, seekOffsetMs = 480_000))
    }
}
