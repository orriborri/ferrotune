package com.ferrotune.feature.podcasts.data

import com.ferrotune.core.network.FerrotuneApiProvider
import com.ferrotune.core.network.generated.PodcastEpisodeView
import com.ferrotune.core.network.paging.DEFAULT_PAGE_SIZE
import com.ferrotune.core.network.paging.OffsetPagingSource

/** One Subscription's Episodes, or with no Subscription the New Episodes of all of them, newest first. */
class PodcastEpisodesPagingSource(
    private val apiProvider: FerrotuneApiProvider,
    private val subscriptionId: Long?,
    private val includeDiscarded: Boolean,
    override val pageSize: Int = DEFAULT_PAGE_SIZE,
) : OffsetPagingSource<PodcastEpisodeView>() {
    override suspend fun loadPage(offset: Int, count: Int): PageResult<PodcastEpisodeView> {
        val api = apiProvider.requireApi()
        val response = if (subscriptionId == null) {
            api.newPodcastEpisodes(count, offset)
        } else {
            api.podcastEpisodes(subscriptionId, count, offset, includeDiscarded)
        }
        return PageResult(response.episodes, response.total)
    }
}
