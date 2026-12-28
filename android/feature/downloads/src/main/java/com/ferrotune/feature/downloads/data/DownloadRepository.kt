package com.ferrotune.feature.downloads.data

import com.ferrotune.core.database.DownloadedContainerSongEntity
import com.ferrotune.core.database.DownloadContainerType
import com.ferrotune.core.database.DownloadDao
import com.ferrotune.core.database.ContainerWithCount
import com.ferrotune.core.database.DownloadedContainerEntity
import com.ferrotune.core.database.DownloadedSongEntity
import com.ferrotune.core.database.toDownloadedSong
import com.ferrotune.core.media.DownloadEngine
import com.ferrotune.core.media.DownloadInfo
import com.ferrotune.core.network.FerrotuneApiProvider
import com.ferrotune.core.network.generated.SongResponse
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class SongDownloadState(
    val status: String,
    val percent: Float,
    val bytesDownloaded: Long,
    val bytesTotal: Long,
    val failureReason: String?,
) {
    val isDownloaded: Boolean get() = status == DownloadStatus.COMPLETED
    val isActive: Boolean
        get() = status == DownloadStatus.QUEUED ||
            status == DownloadStatus.DOWNLOADING ||
            status == DownloadStatus.PAUSED
}

object DownloadStatus {
    const val QUEUED = "queued"
    const val DOWNLOADING = "downloading"
    const val COMPLETED = "completed"
    const val FAILED = "failed"
    const val REMOVING = "removing"
    const val PAUSED = "paused"
}

/**
 * Offline download state and metadata. Media3's DownloadManager is the source
 * of truth for byte-level state; Room keeps the song/container metadata the
 * offline UI and queue materializer need after relaunch.
 */
@Singleton
class DownloadRepository @Inject constructor(
    private val engine: DownloadEngine,
    private val dao: DownloadDao,
    private val apiProvider: FerrotuneApiProvider,
    private val settingsRepository: DownloadSettingsRepository,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    private val _states = MutableStateFlow<Map<String, SongDownloadState>>(emptyMap())
    val states: StateFlow<Map<String, SongDownloadState>> = _states.asStateFlow()

    val downloadedSongs: Flow<List<DownloadedSongEntity>> = dao.songs()
    val containers: Flow<List<DownloadedContainerEntity>> = dao.containers()
    val containersWithCount: Flow<List<ContainerWithCount>> = dao.containersWithCount()

    val settings: StateFlow<DownloadSettings> = settingsRepository.settings

    val downloadedSongIds: StateFlow<Set<String>> = dao.songs()
        .map { songs -> songs.mapTo(mutableSetOf()) { it.songId } }
        .stateIn(scope, SharingStarted.Eagerly, emptySet())

    val downloadedContainerIds: StateFlow<Set<String>> = dao.containers()
        .map { containers -> containers.mapTo(mutableSetOf()) { it.containerId } }
        .stateIn(scope, SharingStarted.Eagerly, emptySet())

    /** Read from storage; [downloadedSongIds] is still empty right after launch. */
    suspend fun savedSongIds(): Set<String> = dao.songsOnce().mapTo(mutableSetOf()) { it.songId }

    init {
        engine.initialize()
        // Pending downloads resume on start and need the account's server and token.
        scope.launch { runCatching { configureEngine() } }
        _states.value = engine.snapshot()
            .filter { it.kind == "audio" }
            .associate { it.songId to it.toSongState() }
        scope.launch {
            engine.events.collect { payload ->
                _states.update { current ->
                    val next = current.toMutableMap()
                    payload.downloads
                        .filter { it.kind == "audio" }
                        .forEach { info ->
                            if (info.status == DownloadStatus.REMOVING) {
                                next.remove(info.songId)
                            } else {
                                next[info.songId] = info.toSongState()
                            }
                        }
                    next
                }
            }
        }
    }

    private suspend fun configureEngine() {
        val account = apiProvider.requireAccount()
        engine.setServer(account.serverUrl, account.sessionToken)
    }

    suspend fun enqueueSong(songId: String) {
        configureEngine()
        val settings = currentSettings()
        val song = apiProvider.requireApi().song(songId).song
        engine.enqueue(song.id, settings.format, settings.maxBitRate)
        dao.upsertSong(song.toDownloadedSong())
    }

    private suspend fun currentSettings(): DownloadSettings {
        settingsRepository.ensureLoaded()
        return settingsRepository.settings.value
    }

    /** Returns how many songs were queued for download. */
    suspend fun downloadAlbum(albumId: String, name: String, coverArtId: String?): Int =
        enqueueContainer(
            type = DownloadContainerType.ALBUM,
            sourceId = albumId,
            name = name,
            coverArtId = coverArtId,
            songs = fetchAlbumSongs(albumId),
        )

    /** Returns how many songs were queued for download. */
    suspend fun downloadPlaylist(playlistId: String, name: String, coverArtId: String?): Int =
        enqueueContainer(
            type = DownloadContainerType.PLAYLIST,
            sourceId = playlistId,
            name = name,
            coverArtId = coverArtId,
            songs = fetchPlaylistSongs(playlistId),
        )

    suspend fun downloadSmartPlaylist(
        smartPlaylistId: String,
        name: String,
        coverArtId: String?,
    ): Int =
        enqueueContainer(
            type = DownloadContainerType.SMART_PLAYLIST,
            sourceId = smartPlaylistId,
            name = name,
            coverArtId = coverArtId,
            songs = fetchSmartPlaylistSongs(smartPlaylistId),
        )

    private suspend fun enqueueContainer(
        type: String,
        sourceId: String,
        name: String,
        coverArtId: String?,
        songs: List<SongResponse>,
    ): Int {
        if (songs.isEmpty()) return 0
        val containerId = DownloadContainerType.id(type, sourceId)
        val now = System.currentTimeMillis()
        configureEngine()
        val settings = currentSettings()
        songs.forEach { engine.enqueue(it.id, settings.format, settings.maxBitRate) }
        dao.upsertContainer(
            DownloadedContainerEntity(
                containerId = containerId,
                type = type,
                name = name,
                coverArtId = coverArtId,
                downloadedAt = now,
            ),
        )
        dao.upsertSongs(songs.map { it.toDownloadedSong(now) })
        dao.clearContainerSongs(containerId)
        dao.upsertContainerSongs(
            songs.mapIndexed { index, song ->
                DownloadedContainerSongEntity(containerId, song.id, index)
            },
        )
        return songs.size
    }

    /** A saved album/playlist's songs in their saved order. */
    suspend fun containerSongs(containerId: String): List<DownloadedSongEntity> {
        val songIds = dao.containerSongIds(containerId)
        if (songIds.isEmpty()) return emptyList()
        val songsById = dao.songsOnce().associateBy { it.songId }
        return songIds.mapNotNull { songsById[it] }
    }

    suspend fun removeSong(songId: String) {
        engine.cancel(songId)
        dao.deleteSong(songId)
        dao.removeSongFromContainers(songId)
        dao.pruneEmptyContainers()
    }

    suspend fun removeContainer(containerId: String) {
        val songIds = dao.containerSongIds(containerId)
        dao.deleteContainer(containerId)
        songIds.forEach { songId ->
            if (dao.containerMembershipCount(songId) == 0) {
                engine.cancel(songId)
                dao.deleteSong(songId)
            }
        }
    }

    suspend fun clearAll() {
        engine.removeAll()
        dao.clearAllSongs()
        dao.clearAllContainers()
    }

    fun pauseAll() = engine.pauseAll()

    fun resumeAll() = engine.resumeAll()

    fun setWifiOnly(wifiOnly: Boolean) = engine.setWifiOnly(wifiOnly)

    private suspend fun fetchAlbumSongs(albumId: String): List<SongResponse> {
        val songs = mutableListOf<SongResponse>()
        var offset = 0
        while (true) {
            val page = apiProvider.requireApi().albumSongs(
                albumId,
                mapOf("offset" to offset.toString(), "count" to PAGE_SIZE.toString()),
            )
            songs += page.songs
            offset += page.songs.size
            if (page.songs.isEmpty() || songs.size >= page.total) break
        }
        return songs
    }

    private suspend fun fetchPlaylistSongs(playlistId: String): List<SongResponse> {
        val songs = mutableListOf<SongResponse>()
        var offset = 0
        while (true) {
            val page = apiProvider.requireApi().playlistSongs(
                playlistId,
                mapOf("offset" to offset.toString(), "count" to PAGE_SIZE.toString()),
            )
            val pageSongs = page.entries.mapNotNull { it.song }
            songs += pageSongs
            offset += page.entries.size
            if (page.entries.isEmpty() || offset >= page.totalEntries) break
        }
        return songs
    }

    private suspend fun fetchSmartPlaylistSongs(smartPlaylistId: String): List<SongResponse> {
        val songs = mutableListOf<SongResponse>()
        var offset = 0
        // A random order continues across pages with the first page's seed
        var seed: Long? = null
        while (true) {
            val page = apiProvider.requireApi().smartPlaylistSongs(
                smartPlaylistId,
                buildMap {
                    put("offset", offset.toString())
                    put("count", PAGE_SIZE.toString())
                    seed?.let { put("seed", it.toString()) }
                },
            )
            seed = page.seed
            songs += page.songs
            offset += page.songs.size
            if (page.songs.isEmpty() || songs.size >= page.totalCount) break
        }
        return songs
    }

    private companion object {
        const val PAGE_SIZE = 200
    }
}

private fun DownloadInfo.toSongState(): SongDownloadState = SongDownloadState(
    status = status,
    percent = percent,
    bytesDownloaded = bytesDownloaded,
    bytesTotal = bytesTotal,
    failureReason = failureReason,
)
