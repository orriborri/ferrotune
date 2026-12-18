package com.ferrotune.feature.podcasts.data

import com.ferrotune.core.network.FerrotuneApiException
import com.ferrotune.core.network.generated.PodcastEpisodeView
import com.ferrotune.core.network.generated.PodcastLibraryState
import com.ferrotune.core.network.generated.PodcastRetention
import com.ferrotune.core.network.generated.PodcastSubscriptionInfo
import com.ferrotune.core.network.generated.PodcastSubscriptionsResponse
import com.ferrotune.core.testing.FakeApiProvider
import com.ferrotune.core.testing.FakeFerrotuneApi
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PodcastRepositoryTest {
    private fun subscription(id: Long, title: String) = PodcastSubscriptionInfo(
        playbackSpeed = 1.0,
        id = id,
        url = "https://feeds.example.test/$id.xml",
        title = title,
        author = "Author",
        artwork = null,
        website = null,
        description = null,
        lastCheckedAt = null,
        lastError = null,
        retention = PodcastRetention.ARCHIVE,
        rollingCount = null,
        backlogCount = null,
        paused = false,
        labels = emptyList(),
        subscribedAt = "2026-01-01T00:00:00Z",
    )

    private fun episode(id: Long, played: Boolean) = PodcastEpisodeView(
        playbackSpeed = 1.0,
        id = id,
        subscriptionId = 1,
        title = "Episode $id",
        started = false,
        played = played,
        positionMs = 0,
        discarded = false,
        fetched = false,
    )

    @Test
    fun subscriptionIsFoundOnlyAmongTheCallersOwnSubscriptions() = runTest {
        val api = FakeFerrotuneApi(
            onPodcastSubscriptions = {
                PodcastSubscriptionsResponse(
                    library = PodcastLibraryState.READY,
                    subscriptions = listOf(subscription(1, "One"), subscription(2, "Two")),
                    personSearch = false,
                )
            },
        )
        val repository = PodcastRepository(FakeApiProvider(api))

        assertEquals("Two", repository.subscription(2)?.title)
        assertNull(repository.subscription(3))
    }

    @Test
    fun markingPlayedSendsTheFlagForTheEpisode() = runTest {
        val sent = mutableListOf<Pair<Long, Boolean>>()
        val api = FakeFerrotuneApi(
            onSetPodcastEpisodePlayed = { id, played ->
                sent += id to played
                episode(id, played)
            },
        )

        val updated = PodcastRepository(FakeApiProvider(api)).setPlayed(9, played = true)

        assertEquals(listOf(9L to true), sent)
        assertEquals(true, updated.played)
    }

    @Test
    fun serverErrorsKeepTheServerReason() = runTest {
        val api = FakeFerrotuneApi(
            onDiscardPodcastEpisode = { throw FerrotuneApiException(404, "Podcast episode not found") },
        )

        val error = runCatching { PodcastRepository(FakeApiProvider(api)).discard(4) }.exceptionOrNull()

        assertEquals("Podcast episode not found", (error as FerrotuneApiException).message)
    }
}
