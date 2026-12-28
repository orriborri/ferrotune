package com.ferrotune.feature.podcasts.data

import com.ferrotune.core.datastore.Accounts
import com.ferrotune.core.datastore.PodcastAutoDownloadStore
import com.ferrotune.core.network.generated.PodcastEpisodeView
import com.ferrotune.core.network.generated.PodcastLibraryState
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged

/**
 * Keeps the newest unplayed Episodes of each show offline, as many as the
 * device's setting says. Only Episodes the server already has are taken: a
 * fetch would make the server keep them past the Subscription's Retention.
 * Copies that were already there when an Episode came up are the user's own and stay.
 */
@Singleton
class PodcastAutoDownloader @Inject constructor(
    private val repository: PodcastRepository,
    private val downloads: EpisodeDownloads,
    private val store: PodcastAutoDownloadStore,
    private val accounts: Accounts,
) {
    private var lastSync: Triple<Int, String, Long>? = null

    /**
     * Syncs now and again when the setting or the account changes, until
     * cancelled. Run it only while the app is on screen: Android 12 and later
     * refuse to start the download service from the background.
     */
    suspend fun runWhileVisible(now: () -> Long = System::currentTimeMillis) {
        combine(store.episodesPerShow, accounts.activeAccountId, ::Pair)
            .distinctUntilChanged()
            .collectLatest { (count, accountId) ->
                if (count <= 0 || accountId == null) {
                    // Turning it on again must not wait for the interval.
                    lastSync = null
                    return@collectLatest
                }
                val last = lastSync
                val recent = last != null && last.first == count && last.second == accountId &&
                    now() - last.third in 0 until MIN_INTERVAL_MS
                if (recent) return@collectLatest
                try {
                    sync(accountId, count)
                    lastSync = Triple(count, accountId, now())
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    // Offline or the server is away: the next time the app opens tries again.
                }
            }
    }

    /** Reads every show before it changes anything, so a failed read removes nothing. */
    internal suspend fun sync(accountId: String, count: Int) {
        val response = repository.subscriptions()
        if (response.library != PodcastLibraryState.READY) return
        val auto = store.autoSongIds(accountId).toMutableSet()
        val newest = linkedSetOf<String>()
        val started = mutableSetOf<String>()
        for (subscription in response.subscriptions) {
            val unplayed = repository.newestEpisodes(subscription.id, EPISODES_READ)
                .filter { !it.played && !it.discarded }
            unplayed.mapNotNull(PodcastEpisodeView::songId).take(count).forEach(newest::add)
            unplayed.filter { it.started }.mapNotNullTo(started) { it.songId }
        }

        // One being listened to stays until it is Played, like Rolling Retention on the server.
        for (songId in auto - newest - started) {
            downloads.removeSong(songId)
            auto -= songId
            store.setAutoSongIds(accountId, auto.toSet())
        }

        val saved = downloads.savedSongIds()
        for (songId in newest) {
            val wanted = if (songId in auto) downloads.hasFailed(songId) else songId !in saved
            if (!wanted) continue
            try {
                downloads.enqueueSong(songId)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                continue
            }
            auto += songId
            store.setAutoSongIds(accountId, auto.toSet())
        }
    }

    private companion object {
        const val MIN_INTERVAL_MS = 15 * 60 * 1000L

        /** Per show; far more than the setting's maximum, to look past Played ones. */
        const val EPISODES_READ = 100
    }
}
