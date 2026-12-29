package com.ferrotune.feature.podcasts.ui

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.paging.Pager
import androidx.paging.PagingConfig
import androidx.paging.PagingData
import androidx.paging.cachedIn
import com.ferrotune.core.actions.UserMessages
import com.ferrotune.core.media.PlaybackStarter
import com.ferrotune.core.media.QueueStartSpec
import com.ferrotune.core.network.generated.PodcastEpisodeView
import com.ferrotune.core.network.generated.PodcastSubscriptionInfo
import com.ferrotune.core.network.paging.DEFAULT_PAGE_SIZE
import com.ferrotune.core.network.readableMessage
import com.ferrotune.feature.podcasts.data.EpisodeDownloads
import com.ferrotune.feature.podcasts.data.PodcastEpisodesPagingSource
import com.ferrotune.feature.podcasts.data.PodcastRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class PodcastShowUiState(
    val loading: Boolean = true,
    val error: String? = null,
    /** Null after a load that succeeded means the caller is not subscribed to the show. */
    val subscription: PodcastSubscriptionInfo? = null,
    /** True on the New Episodes list, which spans all of the caller's Subscriptions. */
    val newEpisodes: Boolean = false,
    /** The caller's Subscriptions by id, for naming each New Episode's show. */
    val shows: Map<Long, PodcastSubscriptionInfo> = emptyMap(),
)

/**
 * One Subscription's Episodes, or without a `subscriptionId` the New Episodes
 * of all of them, and their actions. Each action refreshes the
 * list; the server's answer is the Episode's new state.
 */
@HiltViewModel
class PodcastShowViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val repository: PodcastRepository,
    private val playbackStarter: PlaybackStarter,
    private val downloads: EpisodeDownloads,
    private val messages: UserMessages,
) : ViewModel() {
    private val subscriptionId: Long? = savedStateHandle["subscriptionId"]

    private val _uiState = MutableStateFlow(PodcastShowUiState())
    val uiState: StateFlow<PodcastShowUiState> = _uiState.asStateFlow()

    val downloadedSongIds: StateFlow<Set<String>> = downloads.downloadedSongIds

    private val _showDiscarded = MutableStateFlow(false)
    val showDiscarded: StateFlow<Boolean> = _showDiscarded.asStateFlow()

    /** Episodes whose audio the server is still fetching for a play or download. */
    private val _fetching = MutableStateFlow<Set<Long>>(emptySet())
    val fetching: StateFlow<Set<Long>> = _fetching.asStateFlow()

    private var source: PodcastEpisodesPagingSource? = null

    val episodes: Flow<PagingData<PodcastEpisodeView>> = _showDiscarded
        .flatMapLatest { includeDiscarded ->
            Pager(PagingConfig(pageSize = DEFAULT_PAGE_SIZE, enablePlaceholders = false)) {
                repository.episodes(subscriptionId, includeDiscarded).also { source = it }
            }.flow
        }
        .cachedIn(viewModelScope)

    init {
        load()
    }

    fun load() {
        viewModelScope.launch {
            _uiState.update { it.copy(loading = true, error = null) }
            try {
                _uiState.value = if (subscriptionId == null) {
                    PodcastShowUiState(
                        loading = false,
                        newEpisodes = true,
                        shows = repository.subscriptions().subscriptions.associateBy { it.id },
                    )
                } else {
                    PodcastShowUiState(loading = false, subscription = repository.subscription(subscriptionId))
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                _uiState.update { it.copy(loading = false, error = e.readableMessage() ?: "Couldn't load podcast") }
            }
        }
    }

    fun setShowDiscarded(show: Boolean) {
        _showDiscarded.value = show
    }

    /** Plays the Episode's song, fetching the audio first when the server has no copy for the caller. */
    fun play(episode: PodcastEpisodeView) = action("Couldn't start playback") {
        val songId = songFor(episode)
        playbackStarter.startQueue(QueueStartSpec(sourceType = "other", songIds = listOf(songId), startSongId = songId))
    }

    /** Fetches the Episode when the server has no copy for the caller, then saves it for offline. */
    fun download(episode: PodcastEpisodeView) = action("Couldn't download the episode") {
        val songId = songFor(episode)
        if (songId !in downloads.downloadedSongIds.value) downloads.enqueueSong(songId)
        messages.show("Downloading episode")
    }

    fun removeDownload(episode: PodcastEpisodeView) = action("Couldn't remove the download") {
        episode.songId?.let { downloads.removeSong(it) }
        messages.show("Removed download")
    }

    fun setPlayed(episode: PodcastEpisodeView) = action("Couldn't update the episode") {
        repository.setPlayed(episode.id, !episode.played)
    }

    /**
     * Hides the Episode from the caller and drops their offline copy. removeSong
     * also cancels a queued download, so it runs whenever the Episode has a song.
     */
    fun discard(episode: PodcastEpisodeView) = action("Couldn't discard the episode") {
        repository.discard(episode.id)
        episode.songId?.let { downloads.removeSong(it) }
        messages.show("Episode discarded")
    }

    /** The Episode's song, fetched first (and marked as fetching) when the server has no copy yet. */
    private suspend fun songFor(episode: PodcastEpisodeView): String {
        episode.songId?.let { return it }
        _fetching.update { it + episode.id }
        try {
            return repository.fetch(episode.id).songId ?: error("The episode has no audio")
        } finally {
            _fetching.update { it - episode.id }
        }
    }

    private fun action(failure: String, block: suspend () -> Unit) {
        viewModelScope.launch {
            try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                messages.failure(failure, e)
            }
            source?.invalidate()
        }
    }
}
