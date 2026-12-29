package com.ferrotune.feature.podcasts.data

import com.ferrotune.core.network.FerrotuneApiProvider
import com.ferrotune.core.network.apiCall
import com.ferrotune.core.network.generated.PodcastEpisodeView
import com.ferrotune.core.network.generated.PodcastSubscriptionInfo
import com.ferrotune.core.network.generated.PodcastSubscriptionsResponse
import com.ferrotune.core.network.generated.SetPodcastPlayedRequest
import javax.inject.Inject
import javax.inject.Singleton

/** Podcast Subscriptions and Episode actions; the Show screen's reads and writes go through here. */
@Singleton
class PodcastRepository @Inject constructor(
    private val apiProvider: FerrotuneApiProvider,
) {
    suspend fun subscriptions(): PodcastSubscriptionsResponse =
        apiCall { apiProvider.requireApi().podcastSubscriptions() }

    /** The caller's own Subscription, or null when they are not subscribed to it. */
    suspend fun subscription(subscriptionId: Long): PodcastSubscriptionInfo? =
        subscriptions().subscriptions.firstOrNull { it.id == subscriptionId }

    /** A null [subscriptionId] pages the New Episodes of all Subscriptions. */
    fun episodes(subscriptionId: Long?, includeDiscarded: Boolean) =
        PodcastEpisodesPagingSource(apiProvider, subscriptionId, includeDiscarded)

    /** Every New Episode; the server caps a page at 500, far above 30 days of a home server's shows. */
    suspend fun newEpisodes(): List<PodcastEpisodeView> =
        apiCall { apiProvider.requireApi().newPodcastEpisodes(limit = 500, offset = 0) }.episodes

    /** Downloads the Episode for the caller unless a copy exists; returns it with its song. */
    suspend fun fetch(episodeId: Long): PodcastEpisodeView =
        apiCall { apiProvider.requireApi().fetchPodcastEpisode(episodeId) }

    suspend fun discard(episodeId: Long) {
        apiCall { apiProvider.requireApi().discardPodcastEpisode(episodeId) }
    }

    suspend fun setPlayed(episodeId: Long, played: Boolean): PodcastEpisodeView =
        apiCall { apiProvider.requireApi().setPodcastEpisodePlayed(episodeId, SetPodcastPlayedRequest(played)) }
}
