package com.ferrotune.core.media

import kotlin.math.min

/** What a sleep timer waits for: a clock time (elapsed-realtime ms), or the end of the item playing when it was set. */
sealed interface SleepTimerSpec {
    data class Until(val endsAtElapsedMs: Long) : SleepTimerSpec

    data object EndOfTrack : SleepTimerSpec
}

/** The item playing right now, in media time: [remainingSeconds] left of [durationSeconds]. */
data class TrackTime(val remainingSeconds: Double, val durationSeconds: Double)

/** Volume factor for [remainingSeconds] left of a [fadeSeconds] fade: 1 before it starts, then linear to 0. */
fun fadeFactor(remainingSeconds: Double, fadeSeconds: Double): Float =
    (remainingSeconds / fadeSeconds).coerceIn(0.0, 1.0).toFloat()

/**
 * A device's sleep timer, free of the engine: the service feeds it the clock and
 * the item, and acts on what it returns. Fades the volume over the last
 * [FADE_SECONDS] (or the whole item if shorter); ending pauses and clears it.
 */
class SleepTimer {
    var spec: SleepTimerSpec? = null
        private set

    /** Multiplies the user's volume. Back to 1 once the timer ends or is cancelled. */
    var volumeFactor = 1f
        private set

    fun arm(timer: SleepTimerSpec) {
        spec = timer
        volumeFactor = 1f
    }

    fun cancel() {
        spec = null
        volumeFactor = 1f
    }

    /**
     * A progress tick. Returns true when the timer has just ended and the caller
     * must pause. [audible] is false while this device only controls another one:
     * a minute timer then pauses at its end without a fade, and an end-of-track
     * timer waits. [trackTime] is null when the item's length is unknown.
     */
    fun onTick(nowElapsedMs: Long, audible: Boolean, trackTime: TrackTime?): Boolean {
        when (val timer = spec ?: return false) {
            is SleepTimerSpec.Until -> {
                val remaining = (timer.endsAtElapsedMs - nowElapsedMs) / 1000.0
                if (remaining <= 0) return end()
                if (audible) volumeFactor = fadeFactor(remaining, FADE_SECONDS.toDouble())
            }
            SleepTimerSpec.EndOfTrack -> {
                if (audible && trackTime != null) {
                    volumeFactor = fadeFactor(
                        trackTime.remainingSeconds,
                        min(FADE_SECONDS.toDouble(), trackTime.durationSeconds),
                    )
                }
            }
        }
        return false
    }

    /** The engine moved past the item or ended it: an end-of-track timer pauses now. */
    fun onTrackEnded(): Boolean = spec == SleepTimerSpec.EndOfTrack && end()

    private fun end(): Boolean {
        cancel()
        return true
    }

    companion object {
        const val FADE_SECONDS = 30
    }
}
