package com.ferrotune.core.media

import com.ferrotune.core.network.FerrotuneApi
import com.ferrotune.core.network.FerrotuneApiException
import com.ferrotune.core.network.FerrotuneApiFactory
import com.ferrotune.core.network.apiCall
import com.ferrotune.core.network.generated.PodcastEpisodeView
import com.ferrotune.core.network.generated.SavePodcastProgressRequest
import com.ferrotune.core.network.generated.UpdatePodcastSubscriptionRequest
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** The podcast calls the tracker needs; [ServicePodcastProgressApi] is the production one. */
interface PodcastProgressApi {
    /** The Episode behind a Song, or null when the Song is not an Episode (404). */
    suspend fun songEpisode(songId: String): PodcastEpisodeView?

    suspend fun saveProgress(episodeId: Long, positionMs: Long)

    suspend fun setShowSpeed(subscriptionId: Long, speed: Double)
}

/**
 * The Episode's length in the engine's absolute time. A transcoded seek-by-reload
 * makes the player report only the remaining stream, so its duration gets the seek
 * offset back. Unknown is 0.
 */
fun absoluteDurationMs(trackDurationMs: Long, playerDurationMs: Long, seekOffsetMs: Long): Long = when {
    trackDurationMs > 0 -> trackDurationMs
    playerDurationMs > 0 -> playerDurationMs + seekOffsetMs
    else -> 0
}

/**
 * Resume and progress for podcast Songs, for the device that owns playback
 * (web `usePodcastProgress`). Only the owner looks up, seeks, or saves: a device
 * remote-controlling another stays out of it. Driven by the engine's events;
 * the engine's state is read through the lambdas so the logic stays testable.
 */
class PodcastProgressTracker(
    private val api: PodcastProgressApi,
    private val scope: CoroutineScope,
    private val isOwner: () -> Boolean,
    private val isPlaying: () -> Boolean,
    private val positionMs: () -> Long,
    /** The player's duration, or a value <= 0 when unknown. */
    private val durationMs: () -> Long,
    private val seekTo: (Long) -> Unit,
    private val now: () -> Long,
    /** Songs known not to be Episodes; the service passes a process-wide set. */
    private val notEpisodeSongIds: MutableSet<String>,
    /** Called whenever [current] changes: the Episode (or none) for the item, or the owner changed. */
    private val onEpisodeChanged: () -> Unit,
) {
    private var songId: String? = null
    private var episode: PodcastEpisodeView? = null
        set(value) {
            field = value
            onEpisodeChanged()
        }

    /** The Episode behind the current item, while this device owns playback. */
    val current: PodcastEpisodeView? get() = episode
    private var lookup: Job? = null
    private var resumedSongId: String? = null
    private var pending: PendingSave? = null
    private var lastSaveAtMs = 0L
    private var wasOwner = false

    /** The engine's current item changed (also on repeat, where the id stays the same). */
    fun onItemChanged(newSongId: String?) {
        syncOwner()
        flush()
        if (newSongId == songId) return
        songId = newSongId
        // Going back to an earlier Song resumes it again.
        resumedSongId = null
        episode = null
        lookup?.cancel()
        lookup = null
        if (newSongId != null && isOwner()) startLookup(newSongId)
    }

    /** Play state flipped. Pausing or stopping saves the position now. */
    fun onPlayingChanged(playing: Boolean) {
        syncOwner()
        if (playing) {
            lastSaveAtMs = now()
            maybeResume()
        } else {
            recordPending()
            flush()
        }
    }

    /** A progress tick while playing: keeps the position and saves every [SAVE_INTERVAL_MS]. */
    fun onProgress() {
        syncOwner()
        if (!isOwner()) return
        recordPending()
        if (now() - lastSaveAtMs < SAVE_INTERVAL_MS) return
        // Saving near the end would mark the Episode Played mid-playback; the item change or pause saves it.
        if (isNearEnd(positionMs())) return
        flush()
    }

    /** The service is shutting down: best effort save of what is pending. */
    fun onStop() {
        lookup?.cancel()
        lookup = null
        flush()
    }

    private fun syncOwner() {
        val owned = isOwner()
        if (owned == wasOwner) return
        wasOwner = owned
        if (owned) {
            // Taking over mid-Episode continues where the other device left it: no seek back.
            val current = songId ?: return
            resumedSongId = current
            startLookup(current)
        } else {
            flush()
            episode = null
            lookup?.cancel()
            lookup = null
        }
    }

    private fun startLookup(requestedSongId: String) {
        if (requestedSongId in notEpisodeSongIds) return
        lookup?.cancel()
        lookup = scope.launch {
            val found = try {
                api.songEpisode(requestedSongId)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // Not cached: the next start of this Song asks again.
                NativeAudioLogger.warn(TAG, "podcast_lookup_failed", "Podcast episode lookup failed", mapOf("error" to e.message))
                return@launch
            }
            if (found == null) notEpisodeSongIds += requestedSongId
            if (requestedSongId != songId || !isOwner()) return@launch
            episode = found
            maybeResume()
        }
    }

    /** Seeks once per Song, when it plays with a saved position and this device owns playback. */
    private fun maybeResume() {
        val current = songId ?: return
        val found = episode ?: return
        if (!isPlaying() || !isOwner() || resumedSongId == current) return
        resumedSongId = current
        if (found.started && found.positionMs > 0) seekTo(found.positionMs)
    }

    private fun recordPending() {
        val found = episode ?: return
        if (!isOwner()) return
        val position = positionMs()
        if (position > 0) pending = PendingSave(found.id, position)
    }

    private fun isNearEnd(position: Long): Boolean {
        val found = episode ?: return false
        val limits = listOfNotNull(
            durationMs().takeIf { it > 0 },
            found.durationSeconds?.times(1000),
        )
        val limit = limits.minOrNull() ?: return false
        return position >= limit - PLAYED_WINDOW_MS
    }

    /**
     * Changes the playing Episode's show speed at once. A failed save puts the old
     * speed back and throws, so the caller can tell the user.
     */
    suspend fun setPlaybackSpeed(speed: Double) {
        val current = episode ?: return
        episode = current.copy(playbackSpeed = speed)
        try {
            api.setShowSpeed(current.subscriptionId, speed)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (episode?.id == current.id) episode = current
            throw e
        }
    }

    private fun flush() {
        val save = pending ?: return
        pending = null
        // Under 1 s is a sleep-timer pause at the start of the next track, not listening.
        if (save.positionMs < MIN_SAVE_MS) return
        lastSaveAtMs = now()
        scope.launch {
            try {
                api.saveProgress(save.episodeId, save.positionMs)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // Best effort: the next save or the next play carries a newer position.
                NativeAudioLogger.warn(TAG, "podcast_progress_failed", "Podcast progress not saved", mapOf("error" to e.message))
            }
        }
    }

    private data class PendingSave(val episodeId: Long, val positionMs: Long)

    companion object {
        private const val TAG = "PodcastProgress"
        const val SAVE_INTERVAL_MS = 15_000L
        const val MIN_SAVE_MS = 1_000L

        /** The server marks an Episode Played within this many milliseconds of its end. */
        const val PLAYED_WINDOW_MS = 30_000L

        /** Songs that are not Episodes, for the whole process: music Songs are looked up once. */
        val processNotEpisodeSongIds: MutableSet<String> = ConcurrentHashMap.newKeySet()
    }
}

/**
 * Server calls for the playback service, which has no injection graph. Uses the
 * engine's session config, so the token follows refreshes. Null without a session.
 */
class ServiceFerrotuneApi(private val session: () -> SessionConfig?) {
    private val factory = FerrotuneApiFactory()
    private var cached: Pair<String, FerrotuneApi>? = null

    fun api(): FerrotuneApi? {
        val config = session() ?: return null
        val serverUrl = config.serverUrl
        cached?.takeIf { it.first == serverUrl }?.let { return it.second }
        val api = factory.create(serverUrl, tokenProvider = { session()?.sessionToken })
        cached = serverUrl to api
        return api
    }
}

class ServicePodcastProgressApi(private val server: ServiceFerrotuneApi) : PodcastProgressApi {
    private fun api(): FerrotuneApi? = server.api()

    override suspend fun songEpisode(songId: String): PodcastEpisodeView? {
        val api = api() ?: throw IllegalStateException("No session")
        return try {
            apiCall { api.podcastSongEpisode(songId) }
        } catch (e: FerrotuneApiException) {
            if (e.statusCode == 404) null else throw e
        }
    }

    override suspend fun saveProgress(episodeId: Long, positionMs: Long) {
        val api = api() ?: return
        apiCall { api.savePodcastProgress(episodeId, SavePodcastProgressRequest(positionMs)) }
    }

    override suspend fun setShowSpeed(subscriptionId: Long, speed: Double) {
        val api = api() ?: throw IllegalStateException("No session")
        apiCall { api.updatePodcastSubscription(subscriptionId, UpdatePodcastSubscriptionRequest(playbackSpeed = speed)) }
    }
}
