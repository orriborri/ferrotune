package com.ferrotune.core.datastore

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.datastore.preferences.core.stringSetPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import dagger.hilt.android.qualifiers.ApplicationContext
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map

private val Context.podcastDownloadsDataStore: DataStore<Preferences> by
    preferencesDataStore(name = "ferrotune_podcast_downloads")

/**
 * What this device downloads by itself. Device-level rather than synced: a
 * phone and a tablet have different room. Fakeable in tests.
 */
interface PodcastAutoDownloadStore {
    /** Newest unplayed Episodes of each show to keep offline; 0 is off. */
    val episodesPerShow: Flow<Int>

    suspend fun setEpisodesPerShow(count: Int)

    /**
     * Songs of [accountId] downloaded automatically. One the user removed stays
     * listed, so it is not downloaded again.
     */
    suspend fun autoSongIds(accountId: String): Set<String>

    suspend fun setAutoSongIds(accountId: String, songIds: Set<String>)
}

@Singleton
class DataStorePodcastAutoDownloadStore @Inject constructor(
    @ApplicationContext private val context: Context,
) : PodcastAutoDownloadStore {
    override val episodesPerShow: Flow<Int> =
        context.podcastDownloadsDataStore.data.map { it[EPISODES_PER_SHOW_KEY] ?: 0 }

    override suspend fun setEpisodesPerShow(count: Int) {
        context.podcastDownloadsDataStore.edit { it[EPISODES_PER_SHOW_KEY] = count }
    }

    override suspend fun autoSongIds(accountId: String): Set<String> =
        context.podcastDownloadsDataStore.data.first()[songsKey(accountId)].orEmpty()

    override suspend fun setAutoSongIds(accountId: String, songIds: Set<String>) {
        context.podcastDownloadsDataStore.edit { it[songsKey(accountId)] = songIds }
    }

    private companion object {
        val EPISODES_PER_SHOW_KEY = intPreferencesKey("episodes-per-show")

        fun songsKey(accountId: String) = stringSetPreferencesKey("auto-songs:$accountId")
    }
}
