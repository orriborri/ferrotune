package com.ferrotune.core.media

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SleepTimerTest {
    private val track = TrackTime(remainingSeconds = 600.0, durationSeconds = 600.0)

    @Test
    fun fadeFactorIsLinearOverTheFadeAndClamped() {
        assertEquals(1f, fadeFactor(45.0, 30.0))
        assertEquals(0.5f, fadeFactor(15.0, 30.0))
        assertEquals(0f, fadeFactor(-1.0, 30.0))
    }

    @Test
    fun minuteTimerFadesThenPausesAtZeroAndRestoresVolume() {
        val timer = SleepTimer()
        timer.arm(SleepTimerSpec.Until(endsAtElapsedMs = 60_000))

        assertFalse(timer.onTick(nowElapsedMs = 20_000, audible = true, trackTime = track))
        assertEquals(1f, timer.volumeFactor)

        assertFalse(timer.onTick(nowElapsedMs = 45_000, audible = true, trackTime = track))
        assertEquals(0.5f, timer.volumeFactor)

        assertTrue(timer.onTick(nowElapsedMs = 60_000, audible = true, trackTime = track))
        assertNull(timer.spec)
        assertEquals(1f, timer.volumeFactor)
    }

    @Test
    fun minuteTimerOnAFollowedDeviceFiresWithoutFading() {
        val timer = SleepTimer()
        timer.arm(SleepTimerSpec.Until(endsAtElapsedMs = 60_000))

        assertFalse(timer.onTick(nowElapsedMs = 45_000, audible = false, trackTime = null))
        assertEquals(1f, timer.volumeFactor)

        assertTrue(timer.onTick(nowElapsedMs = 60_000, audible = false, trackTime = null))
    }

    @Test
    fun endOfTrackFadesOverTheLastThirtySecondsOfTheItem() {
        val timer = SleepTimer()
        timer.arm(SleepTimerSpec.EndOfTrack)

        assertFalse(timer.onTick(nowElapsedMs = 0, audible = true, trackTime = TrackTime(90.0, 600.0)))
        assertEquals(1f, timer.volumeFactor)

        assertFalse(timer.onTick(nowElapsedMs = 0, audible = true, trackTime = TrackTime(15.0, 600.0)))
        assertEquals(0.5f, timer.volumeFactor)
    }

    @Test
    fun endOfTrackFadeSpansAShortItemWhole() {
        val timer = SleepTimer()
        timer.arm(SleepTimerSpec.EndOfTrack)

        timer.onTick(nowElapsedMs = 0, audible = true, trackTime = TrackTime(10.0, 20.0))

        assertEquals(0.5f, timer.volumeFactor)
    }

    @Test
    fun endOfTrackPausesWhenTheItemTransitionsOrEnds() {
        val timer = SleepTimer()
        timer.arm(SleepTimerSpec.EndOfTrack)

        assertTrue(timer.onTrackEnded())
        assertNull(timer.spec)
    }

    @Test
    fun trackChangeDoesNotEndAMinuteTimer() {
        val timer = SleepTimer()
        timer.arm(SleepTimerSpec.Until(endsAtElapsedMs = 60_000))

        assertFalse(timer.onTrackEnded())
        assertEquals(SleepTimerSpec.Until(endsAtElapsedMs = 60_000), timer.spec)
    }

    @Test
    fun cancelClearsTheTimerAndRestoresVolume() {
        val timer = SleepTimer()
        timer.arm(SleepTimerSpec.Until(endsAtElapsedMs = 30_000))
        timer.onTick(nowElapsedMs = 20_000, audible = true, trackTime = track)
        assertEquals(1f / 3f, timer.volumeFactor, 0.001f)

        timer.cancel()

        assertNull(timer.spec)
        assertEquals(1f, timer.volumeFactor)
        assertFalse(timer.onTrackEnded())
    }

    @Test
    fun endOfTrackWithUnknownLengthNeverFadesOrPausesOnTicks() {
        val timer = SleepTimer()
        timer.arm(SleepTimerSpec.EndOfTrack)

        assertFalse(timer.onTick(nowElapsedMs = 0, audible = true, trackTime = null))
        assertEquals(1f, timer.volumeFactor)
    }
}
