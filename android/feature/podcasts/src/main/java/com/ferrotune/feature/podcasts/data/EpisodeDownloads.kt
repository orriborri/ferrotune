package com.ferrotune.feature.podcasts.data

import com.ferrotune.feature.downloads.data.DownloadRepository
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.StateFlow

/** The offline side of an Episode, the Downloads module's copies, behind an interface so the ViewModel can be tested. */
interface EpisodeDownloads {
    val downloadedSongIds: StateFlow<Set<String>>

    suspend fun enqueueSong(songId: String)

    /** Removes the offline copy and cancels a queued download of the song. */
    suspend fun removeSong(songId: String)
}

@Singleton
class DownloadsEpisodeDownloads @Inject constructor(
    private val downloads: DownloadRepository,
) : EpisodeDownloads {
    override val downloadedSongIds: StateFlow<Set<String>> get() = downloads.downloadedSongIds

    override suspend fun enqueueSong(songId: String) = downloads.enqueueSong(songId)

    override suspend fun removeSong(songId: String) = downloads.removeSong(songId)
}

@Module
@InstallIn(SingletonComponent::class)
abstract class EpisodeDownloadsModule {
    @Binds
    @Singleton
    abstract fun bindEpisodeDownloads(impl: DownloadsEpisodeDownloads): EpisodeDownloads
}
