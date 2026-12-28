package com.ferrotune.feature.podcasts.ui

import androidx.lifecycle.SavedStateHandle
import com.ferrotune.core.actions.UserMessages
import com.ferrotune.core.network.generated.PodcastEpisodeView
import com.ferrotune.core.testing.FakeApiProvider
import com.ferrotune.core.testing.FakeFerrotuneApi
import com.ferrotune.core.testing.FakePlaybackStarter
import com.ferrotune.feature.podcasts.data.EpisodeDownloads
import com.ferrotune.feature.podcasts.data.PodcastRepository
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

private class FakeEpisodeDownloads(downloaded: Set<String> = emptySet()) : EpisodeDownloads {
    override val downloadedSongIds: StateFlow<Set<String>> = MutableStateFlow(downloaded)
    val enqueued = mutableListOf<String>()
    val removed = mutableListOf<String>()

    override suspend fun savedSongIds(): Set<String> = downloadedSongIds.value

    override fun hasFailed(songId: String): Boolean = false

    override suspend fun enqueueSong(songId: String) {
        enqueued += songId
    }

    override suspend fun removeSong(songId: String) {
        removed += songId
    }
}

class PodcastShowViewModelTest {
    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun episode(id: Long, songId: String?) = PodcastEpisodeView(
        playbackSpeed = 1.0,
        id = id,
        subscriptionId = 1,
        title = "Episode $id",
        songId = songId,
        started = false,
        played = false,
        positionMs = 0,
        discarded = false,
        fetched = songId != null,
    )

    private lateinit var viewModel: PodcastShowViewModel
    private val fetched = mutableListOf<Long>()
    private val discarded = mutableListOf<Long>()
    private var fetchingDuringFetch: Set<Long> = emptySet()
    private val playbackStarter = FakePlaybackStarter()
    private val downloads = FakeEpisodeDownloads()

    private fun createViewModel() {
        val api = FakeFerrotuneApi(
            onFetchPodcastEpisode = { id ->
                fetched += id
                fetchingDuringFetch = viewModel.fetching.value
                episode(id, songId = "song-$id")
            },
            onDiscardPodcastEpisode = { discarded += it },
        )
        val repository = PodcastRepository(FakeApiProvider(api))
        viewModel = PodcastShowViewModel(
            savedStateHandle = SavedStateHandle(mapOf("subscriptionId" to 1L)),
            repository = repository,
            playbackStarter = playbackStarter,
            downloads = downloads,
            messages = UserMessages(),
        )
    }

    @Test
    fun playFetchesFirstWhenTheServerHasNoCopy() {
        createViewModel()

        viewModel.play(episode(4, songId = null))

        assertEquals(listOf(4L), fetched)
        assertEquals(listOf("song-4"), playbackStarter.specs.single().songIds)
        // The row shows "Getting episode…" while the fetch is in flight, and clears it after.
        assertEquals(setOf(4L), fetchingDuringFetch)
        assertTrue(viewModel.fetching.value.isEmpty())
    }

    @Test
    fun playWithASongDoesNotFetch() {
        createViewModel()

        viewModel.play(episode(5, songId = "song-5"))

        assertEquals(emptyList<Long>(), fetched)
        assertEquals(listOf("song-5"), playbackStarter.specs.single().songIds)
    }

    @Test
    fun downloadFetchesFirstThenSavesTheSong() {
        createViewModel()

        viewModel.download(episode(6, songId = null))

        assertEquals(listOf(6L), fetched)
        assertEquals(listOf("song-6"), downloads.enqueued)
    }

    @Test
    fun discardRemovesTheOfflineCopyWhenTheEpisodeHasASong() {
        createViewModel()

        viewModel.discard(episode(7, songId = "song-7"))

        assertEquals(listOf(7L), discarded)
        assertEquals(listOf("song-7"), downloads.removed)
    }

    @Test
    fun discardWithoutASongLeavesDownloadsAlone() {
        createViewModel()

        viewModel.discard(episode(8, songId = null))

        assertEquals(listOf(8L), discarded)
        assertEquals(emptyList<String>(), downloads.removed)
    }
}
