package com.ferrotune.core.media

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.IBinder
import com.ferrotune.core.media.cast.CastQueueSlice
import com.ferrotune.core.media.cast.ReceiverStreamEvent
import com.ferrotune.core.network.PlaybackSessionResetter
import dagger.hilt.android.qualifiers.ApplicationContext
import java.util.concurrent.atomic.AtomicBoolean
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Application-scoped front end for [PlaybackService]. Binds on first use,
 * mirrors the service state into flows, and exposes commands as suspend
 * functions so callers never touch the raw binder.
 */
@Singleton
class PlaybackRepository @Inject constructor(
    @ApplicationContext private val context: Context,
) : PlaybackSettingsApplier, PlaybackSessionResetter {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val bindRequested = AtomicBoolean(false)
    private val serviceReady = CompletableDeferred<PlaybackService>()

    private val _state = MutableStateFlow(PlaybackState())
    val state: StateFlow<PlaybackState> = _state.asStateFlow()

    private val _events = MutableSharedFlow<PlaybackEvent>(extraBufferCapacity = 64)
    val events: SharedFlow<PlaybackEvent> = _events.asSharedFlow()

    @Volatile
    private var currentSettings: PlaybackSettings = PlaybackSettings()

    private val connection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, binder: IBinder?) {
            val service = (binder as? PlaybackService.LocalBinder)?.getService() ?: return
            if (!serviceReady.isCompleted) {
                serviceReady.complete(service)
            }
            service.updateSettings(currentSettings)
            _state.value = service.getState()
            scope.launch {
                service.events.collect { event ->
                    applyEvent(event)
                    _events.emit(event)
                }
            }
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            // The service runs in our own process; Android rebinds after a
            // restart and onServiceConnected refreshes the mirrored state.
        }
    }

    fun ensureBound() {
        if (bindRequested.compareAndSet(false, true)) {
            val intent = Intent(context, PlaybackService::class.java)
            context.bindService(intent, connection, Context.BIND_AUTO_CREATE)
        }
    }

    suspend fun awaitService(): PlaybackService {
        ensureBound()
        return serviceReady.await()
    }

    suspend fun initSession(config: SessionConfig, settings: PlaybackSettings) {
        currentSettings = settings
        val service = awaitService()
        service.initSession(config)
        service.updateSettings(settings)
    }

    suspend fun startPlayback(
        totalCount: Int,
        currentIndex: Int,
        isShuffled: Boolean,
        repeatMode: String,
        startPositionMs: Long = 0,
        sessionId: String? = null,
        sourceType: String? = null,
        sourceId: String? = null,
        sourceName: String? = null,
        playWhenReady: Boolean = true,
    ) {
        awaitService().startPlayback(
            totalCount = totalCount,
            currentIndex = currentIndex,
            isShuffled = isShuffled,
            repeatMode = repeatMode,
            playWhenReady = playWhenReady,
            startPositionMs = startPositionMs,
            sessionId = sessionId,
            sourceType = sourceType,
            sourceId = sourceId,
            sourceName = sourceName,
        )
    }

    suspend fun hasSessionConfig(): Boolean = awaitService().hasSessionConfig()

    suspend fun applyConnectedSessionOwner(ownerClientId: String?, ownerClientName: String?) =
        awaitService().applyConnectedSessionOwner(ownerClientId, ownerClientName)

    /** Plays here because another device handed playback over by push. */
    suspend fun applyRemoteTakeOver(positionMs: Long?, resumePlayback: Boolean) =
        awaitService().applyRemoteTakeOver(positionMs, resumePlayback)

    /** Applies a remote command (play, seek, ...) that reached this idle owner by push. */
    suspend fun applyRemoteCommand(action: String, positionMs: Long?, currentIndex: Int?) =
        awaitService().applyRemoteCommand(action, positionMs, currentIndex)

    /** See [PlaybackService.reportCastListening]. */
    internal suspend fun reportCastListening(update: NativeListeningUpdate) =
        awaitService().reportCastListening(update)

    /** See [PlaybackService.reportCastScrobble]. */
    internal suspend fun reportCastScrobble(songId: String, timestampMs: Long) =
        awaitService().reportCastScrobble(songId, timestampMs)

    suspend fun play() = awaitService().play()

    suspend fun pause() = awaitService().pause()

    suspend fun stop() = awaitService().stop()

    /** Stops playback and drops the server session (used on account switch). */
    override suspend fun resetSession() {
        val service = awaitService()
        service.stop()
        service.resetSession()
    }

    suspend fun nextTrack() = awaitService().nextTrack()

    suspend fun previousTrack(force: Boolean = false) = awaitService().previousTrack(force)

    suspend fun seek(positionMs: Long) = awaitService().seek(positionMs)

    suspend fun playAtIndex(index: Int) = awaitService().playAtIndex(index)

    /** See [PlaybackService.holdForegroundForPendingPlayback]; call before loading a requested queue. */
    suspend fun holdForegroundForPendingPlayback() {
        val service = awaitService()
        withContext(Dispatchers.Main.immediate) { service.holdForegroundForPendingPlayback() }
    }

    /** Reloads the upcoming tracks after a queue edit; see [PlaybackService.refreshQueueAfterEdit]. */
    suspend fun refreshQueue(reason: String) {
        val service = awaitService()
        withContext(Dispatchers.Main.immediate) { service.refreshQueueAfterEdit(reason) }
    }

    suspend fun startOfflinePlayback(
        response: GetQueueResponse,
        playWhenReady: Boolean = true,
    ) = awaitService().startOfflinePlayback(response, playWhenReady)

    suspend fun setRepeatMode(mode: String) = awaitService().setRepeatMode(mode)

    suspend fun setShuffle(enabled: Boolean) = awaitService().autonomousToggleShuffle(enabled).await()

    suspend fun setVolume(volume: Float) = awaitService().setVolume(volume)

    /** See [PlaybackService.setSleepTimer]. */
    suspend fun setSleepTimer(timer: SleepTimerSpec?) {
        val service = awaitService()
        withContext(Dispatchers.Main.immediate) { service.setSleepTimer(timer) }
    }

    /** See [PlaybackService.setPodcastPlaybackSpeed]. */
    suspend fun setPodcastPlaybackSpeed(speed: Double) = awaitService().setPodcastPlaybackSpeed(speed)

    suspend fun updateStarredState(starred: Boolean) = awaitService().updateStarredState(starred)

    override suspend fun applySettings(settings: PlaybackSettings) {
        currentSettings = settings
        if (serviceReady.isCompleted) {
            awaitService().updateSettings(settings)
        }
    }

    suspend fun castQueueRange(offset: Int, limit: Int): CastQueueSlice =
        awaitService().castQueueRange(offset, limit)

    suspend fun castQueueAroundCurrent(behind: Int, ahead: Int): CastQueueSlice =
        awaitService().castQueueAroundCurrent(behind, ahead)

    /**
     * Events of this session as seen by another client ([clientId]), starting
     * with [ReceiverStreamEvent.Connected]. Completes when the stream drops.
     */
    fun sessionEvents(clientId: String, clientName: String, keepAliveSecs: Long): Flow<ReceiverStreamEvent> =
        callbackFlow {
            val service = awaitService()
            val source = service.openSessionEventStream(
                clientId,
                clientName,
                keepAliveSecs,
                object : SessionEventListener {
                    override fun onConnected() {
                        trySend(ReceiverStreamEvent.Connected)
                    }

                    override fun onEvent(event: SessionEvent) {
                        trySend(ReceiverStreamEvent.Event(event))
                    }

                    override fun onDisconnected() {
                        close()
                    }
                },
            ) ?: run {
                close()
                return@callbackFlow
            }
            awaitClose { source.cancel() }
        }

    suspend fun refreshState(): PlaybackState = awaitService().getState().also { _state.value = it }

    private fun applyEvent(event: PlaybackEvent) {
        when (event) {
            is PlaybackEvent.StateChanged -> _state.value = event.state
            is PlaybackEvent.Progress -> _state.update {
                it.copy(positionMs = event.positionMs, durationMs = event.durationMs)
            }
            is PlaybackEvent.TrackChanged -> _state.update {
                it.copy(track = event.track, queueIndex = event.queueIndex)
            }
            is PlaybackEvent.QueueStateChanged -> _state.update {
                it.copy(
                    queueLength = event.totalCount,
                    queueIndex = event.currentIndex,
                    isShuffled = event.isShuffled,
                    repeatMode = event.repeatMode,
                )
            }
            is PlaybackEvent.PlaybackError,
            is PlaybackEvent.RepeatModeChanged,
            is PlaybackEvent.Scrobbled,
            is PlaybackEvent.StarToggled,
            is PlaybackEvent.Clipping,
            -> Unit
        }
    }
}
