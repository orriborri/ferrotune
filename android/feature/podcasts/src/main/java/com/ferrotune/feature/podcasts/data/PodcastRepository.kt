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

    fun episodes(subscriptionId: Long, includeDiscarded: Boolean) =
        PodcastEpisodesPagingSource(apiProvider, subscriptionId, includeDiscarded)

    /** The newest [count] Episodes that are not Discarded. */
    suspend fun newestEpisodes(subscriptionId: Long, count: Int): List<PodcastEpisodeView> =
        apiCall { apiProvider.requireApi().podcastEpisodes(subscriptionId, count, 0, false) }.episodes

    /** Downloads the Episode for the caller unless a copy exists; returns it with its song. */
    suspend fun fetch(episodeId: Long): PodcastEpisodeView =
        apiCall { apiProvider.requireApi().fetchPodcastEpisode(episodeId) }

    suspend fun discard(episodeId: Long) {
        apiCall { apiProvider.requireApi().discardPodcastEpisode(episodeId) }
    }

    suspend fun setPlayed(episodeId: Long, played: Boolean): PodcastEpisodeView =
        apiCall { apiProvider.requireApi().setPodcastEpisodePlayed(episodeId, SetPodcastPlayedRequest(played)) }
}
