package com.ferrotune.feature.podcasts.ui

import com.ferrotune.core.network.FerrotuneApiException
import com.ferrotune.core.network.generated.PodcastEpisodeView
import com.ferrotune.core.network.generated.PodcastEpisodesResponse
import com.ferrotune.core.network.generated.PodcastLibraryState
import com.ferrotune.core.network.generated.PodcastRetention
import com.ferrotune.core.network.generated.PodcastSubscriptionInfo
import com.ferrotune.core.network.generated.PodcastSubscriptionsResponse
import com.ferrotune.core.testing.FakeApiProvider
import com.ferrotune.core.testing.FakeFerrotuneApi
import com.ferrotune.feature.podcasts.data.PodcastRepository
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class PodcastsViewModelTest {
    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun subscription(id: Long, paused: Boolean = false) = PodcastSubscriptionInfo(
        playbackSpeed = 1.0,
        id = id,
        url = "https://feeds.example.test/$id.xml",
        title = "Show $id",
        author = "Host",
        artwork = null,
        website = null,
        description = null,
        lastCheckedAt = null,
        lastError = null,
        retention = PodcastRetention.ARCHIVE,
        rollingCount = null,
        backlogCount = null,
        paused = paused,
        labels = emptyList(),
        subscribedAt = "2026-01-01T00:00:00Z",
    )

    private fun newEpisode(id: Long, subscriptionId: Long) = PodcastEpisodeView(
        id = id,
        subscriptionId = subscriptionId,
        title = "Episode $id",
        started = false,
        played = false,
        positionMs = 0,
        discarded = false,
        fetched = false,
        playbackSpeed = 1.0,
    )

    private fun viewModel(
        newEpisodes: List<PodcastEpisodeView> = emptyList(),
        onSubscriptions: () -> PodcastSubscriptionsResponse,
    ) = PodcastsViewModel(
        PodcastRepository(
            FakeApiProvider(
                FakeFerrotuneApi(
                    onPodcastSubscriptions = onSubscriptions,
                    onNewPodcastEpisodes = { _, _ -> PodcastEpisodesResponse(newEpisodes, newEpisodes.size.toLong()) },
                ),
            ),
        ),
    )

    @Test
    fun countsNewEpisodesPerShow() {
        val state = viewModel(newEpisodes = listOf(newEpisode(10, 1), newEpisode(11, 1), newEpisode(12, 2))) {
            PodcastSubscriptionsResponse(
                library = PodcastLibraryState.READY,
                subscriptions = listOf(subscription(1), subscription(2), subscription(3)),
                personSearch = false,
            )
        }.uiState.value

        assertEquals(mapOf(1L to 2, 2L to 1), state.newCounts)
        assertEquals(3, state.newTotal)
    }

    @Test
    fun listsTheCallersSubscriptionsInTheLibraryOrder() {
        val viewModel = viewModel {
            PodcastSubscriptionsResponse(
                library = PodcastLibraryState.READY,
                subscriptions = listOf(subscription(1), subscription(2, paused = true)),
                personSearch = false,
            )
        }

        val state = viewModel.uiState.value
        assertFalse(state.loading)
        assertEquals(PodcastLibraryState.READY, state.library)
        assertEquals(listOf(1L, 2L), state.subscriptions.map { it.id })
        assertTrue(state.subscriptions.last().paused)
    }

    @Test
    fun libraryNotChosenShowsNoSubscriptions() {
        val state = viewModel {
            PodcastSubscriptionsResponse(PodcastLibraryState.NOT_CHOSEN, emptyList(), personSearch = false)
        }.uiState.value

        assertEquals(PodcastLibraryState.NOT_CHOSEN, state.library)
        assertTrue(state.subscriptions.isEmpty())
        assertEquals(null, state.error)
    }

    @Test
    fun noAccessKeepsTheLibraryStateForTheEmptyMessage() {
        val state = viewModel {
            PodcastSubscriptionsResponse(PodcastLibraryState.NO_ACCESS, emptyList(), personSearch = false)
        }.uiState.value

        assertEquals(PodcastLibraryState.NO_ACCESS, state.library)
        assertTrue(state.subscriptions.isEmpty())
    }

    @Test
    fun failureShowsTheServerReason() {
        val state = viewModel { throw FerrotuneApiException(503, "Podcasts are busy") }.uiState.value

        assertFalse(state.loading)
        assertEquals("Podcasts are busy", state.error)
    }
}
