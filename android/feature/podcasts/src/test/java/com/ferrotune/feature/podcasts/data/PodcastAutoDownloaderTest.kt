package com.ferrotune.feature.podcasts.data

import com.ferrotune.core.datastore.PodcastAutoDownloadStore
import com.ferrotune.core.network.FerrotuneApiException
import com.ferrotune.core.network.generated.PodcastEpisodeView
import com.ferrotune.core.network.generated.PodcastEpisodesResponse
import com.ferrotune.core.network.generated.PodcastLibraryState
import com.ferrotune.core.network.generated.PodcastRetention
import com.ferrotune.core.network.generated.PodcastSubscriptionInfo
import com.ferrotune.core.network.generated.PodcastSubscriptionsResponse
import com.ferrotune.core.testing.FakeAccounts
import com.ferrotune.core.testing.FakeApiProvider
import com.ferrotune.core.testing.FakeFerrotuneApi
import com.ferrotune.core.testing.testAccount
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PodcastAutoDownloaderTest {
    private class FakeStore(count: Int) : PodcastAutoDownloadStore {
        override val episodesPerShow = MutableStateFlow(count)
        val auto = mutableMapOf<String, Set<String>>()

        override suspend fun setEpisodesPerShow(count: Int) {
            episodesPerShow.value = count
        }

        override suspend fun autoSongIds(accountId: String): Set<String> = auto[accountId].orEmpty()

        override suspend fun setAutoSongIds(accountId: String, songIds: Set<String>) {
            auto[accountId] = songIds
        }
    }

    private class FakeDownloads : EpisodeDownloads {
        val saved = mutableSetOf<String>()
        val failed = mutableSetOf<String>()
        val refused = mutableSetOf<String>()
        val enqueued = mutableListOf<String>()

        // As right after launch: the state has not caught up with storage.
        override val downloadedSongIds: StateFlow<Set<String>> = MutableStateFlow(emptySet())

        override suspend fun savedSongIds(): Set<String> = saved.toSet()

        override fun hasFailed(songId: String): Boolean = songId in failed

        override suspend fun enqueueSong(songId: String) {
            if (songId in refused) error("refused")
            enqueued += songId
            saved += songId
        }

        override suspend fun removeSong(songId: String) {
            saved -= songId
        }
    }

    private var shows = mapOf<Long, List<PodcastEpisodeView>>()
    private var library = PodcastLibraryState.READY
    private var failingShow: Long? = null
    private var reads = 0
    private var now = 0L
    private val downloads = FakeDownloads()
    private val store = FakeStore(count = 2)
    private val accounts = FakeAccounts(listOf(testAccount()), activeId = "test")
    private val downloader = PodcastAutoDownloader(
        PodcastRepository(
            FakeApiProvider(
                FakeFerrotuneApi(
                    onPodcastSubscriptions = {
                        reads++
                        PodcastSubscriptionsResponse(library, shows.keys.map(::subscription), personSearch = false)
                    },
                    onPodcastEpisodes = { id, _, _, _ ->
                        if (id == failingShow) throw FerrotuneApiException(503, "busy")
                        PodcastEpisodesResponse(shows.getValue(id), shows.getValue(id).size.toLong())
                    },
                ),
            ),
        ),
        downloads,
        store,
        accounts,
    )

    private fun subscription(id: Long) = PodcastSubscriptionInfo(
        id = id,
        url = "https://feeds.example.test/$id.xml",
        retention = PodcastRetention.ARCHIVE,
        paused = false,
        playbackSpeed = 1.0,
        labels = emptyList(),
        subscribedAt = "2026-01-01T00:00:00Z",
    )

    private fun episode(
        id: Long,
        played: Boolean = false,
        started: Boolean = false,
        onServer: Boolean = true,
    ) = PodcastEpisodeView(
        id = id,
        subscriptionId = 1,
        title = "Episode $id",
        songId = if (onServer) "song-$id" else null,
        started = started,
        played = played,
        positionMs = if (started) 1000 else 0,
        discarded = false,
        fetched = false,
        playbackSpeed = 1.0,
    )

    private suspend fun sync(count: Int = 2) = downloader.sync("test", count)

    /** One visit to the app: on screen until everything settled, then away. */
    private fun TestScope.openApp() {
        val visit = launch { downloader.runWhileVisible { now } }
        runCurrent()
        visit.cancel()
        runCurrent()
    }

    @Test
    fun takesTheNewestUnplayedOfEachShowThatTheServerHas() = runTest {
        shows = mapOf(
            1L to listOf(episode(5, onServer = false), episode(4), episode(3, played = true), episode(2), episode(1)),
            2L to listOf(episode(9)),
        )

        sync()

        assertEquals(listOf("song-4", "song-2", "song-9"), downloads.enqueued)
    }

    @Test
    fun replacesPlayedAndOlderCopiesButKeepsStartedOnes() = runTest {
        shows = mapOf(1L to listOf(episode(2), episode(1)))
        sync()

        shows = mapOf(1L to listOf(episode(4), episode(3), episode(2, played = true), episode(1, started = true)))
        sync()

        assertEquals(setOf("song-4", "song-3", "song-1"), downloads.saved)
    }

    @Test
    fun neverRemovesACopyTheUserMade() = runTest {
        downloads.saved += "song-1"
        shows = mapOf(1L to listOf(episode(1)))
        sync()

        shows = mapOf(1L to listOf(episode(1, played = true)))
        sync()

        assertEquals(setOf("song-1"), downloads.saved)
        assertEquals(emptyList<String>(), downloads.enqueued)
    }

    @Test
    fun aCopyTheUserRemovedStaysRemoved() = runTest {
        shows = mapOf(1L to listOf(episode(1)))
        sync()
        downloads.removeSong("song-1")

        sync()

        assertEquals(emptySet<String>(), downloads.saved)
    }

    @Test
    fun retriesFailedAndRefusedDownloads() = runTest {
        shows = mapOf(1L to listOf(episode(2), episode(1)))
        downloads.refused += "song-2"
        sync()
        assertEquals(listOf("song-1"), downloads.enqueued)

        downloads.refused.clear()
        downloads.failed += "song-1"
        sync()

        assertEquals(listOf("song-1", "song-2", "song-1"), downloads.enqueued)
    }

    @Test
    fun removesNothingWhenTheServerCannotSayWhatIsThere() = runTest {
        shows = mapOf(1L to listOf(episode(1)), 2L to listOf(episode(2)))
        sync()

        failingShow = 2
        runCatching { sync() }
        failingShow = null
        shows = emptyMap()
        library = PodcastLibraryState.NO_ACCESS
        sync()

        assertEquals(setOf("song-1", "song-2"), downloads.saved)
    }

    @Test
    fun openingTheAppSyncsAtMostEveryFifteenMinutes() = runTest {
        shows = mapOf(1L to listOf(episode(1)))

        openApp()
        now += 14 * 60_000
        openApp()
        assertEquals(1, reads)

        now += 60_000
        openApp()
        assertEquals(2, reads)
    }

    @Test
    fun aNewSettingAppliesAtOnceAndOffDoesNothing() = runTest {
        shows = mapOf(1L to listOf(episode(3), episode(2), episode(1)))
        openApp()

        store.setEpisodesPerShow(3)
        openApp()
        assertEquals(3, downloads.saved.size)

        store.setEpisodesPerShow(0)
        openApp()
        assertEquals(2, reads)
        assertEquals(3, downloads.saved.size)
    }
}
