package com.ferrotune.core.network

import com.ferrotune.core.network.dto.AuthLoginRequest
import com.ferrotune.core.network.generated.PlaylistBrowseResponse
import com.ferrotune.core.network.generated.OidcConfigResponse
import com.ferrotune.core.network.generated.OidcExchangeRequest
import com.ferrotune.core.network.dto.AuthLoginResponseDto
import com.ferrotune.core.network.dto.AuthMeResponseDto
import com.ferrotune.core.network.dto.AuthSessionRefreshResponseDto
import com.ferrotune.core.network.dto.ConnectSessionRequest
import com.ferrotune.core.network.dto.CreateFolderRequest
import com.ferrotune.core.network.dto.LogListeningRequest
import com.ferrotune.core.network.dto.MoveInQueueRequest
import com.ferrotune.core.network.dto.PushDeviceRequest
import com.ferrotune.core.network.dto.MovePlaylistRequest
import com.ferrotune.core.network.dto.QueueParams
import com.ferrotune.core.network.dto.QueueWindowParams
import com.ferrotune.core.network.dto.RatingRequest
import com.ferrotune.core.network.dto.ReorderPlaylistRequest
import com.ferrotune.core.network.dto.RepeatModeRequest
import com.ferrotune.core.network.dto.SessionCommandRequest
import com.ferrotune.core.network.dto.SessionHeartbeatRequest
import com.ferrotune.core.network.dto.SessionParams
import com.ferrotune.core.network.dto.SetDisabledRequest
import com.ferrotune.core.network.dto.ShuffleRequest
import com.ferrotune.core.network.dto.StarRequest
import com.ferrotune.core.network.dto.UpdateFolderRequest
import com.ferrotune.core.network.dto.UpdateQueuePositionRequest
import com.ferrotune.core.network.generated.ManagedHistoryEntriesResponse
import com.ferrotune.core.network.generated.PingResponse
import com.ferrotune.core.network.generated.AddPlaylistSongsRequest
import com.ferrotune.core.network.generated.AddToQueueRequest
import com.ferrotune.core.network.generated.ArtistAlbumsResponse
import com.ferrotune.core.network.generated.BatchMatchEntriesRequest
import com.ferrotune.core.network.generated.BatchMatchEntriesResponse
import com.ferrotune.core.network.generated.BulkDisabledResponse
import com.ferrotune.core.network.generated.BulkSetDisabledRequest
import com.ferrotune.core.network.generated.ClientListResponse
import com.ferrotune.core.network.generated.CollectionSongsResponse
import com.ferrotune.core.network.generated.ConnectSessionResponse
import com.ferrotune.core.network.generated.CreateSmartPlaylistRequest
import com.ferrotune.core.network.generated.CreateSmartPlaylistResponse
import com.ferrotune.core.network.generated.DirectoryPagedResponse
import com.ferrotune.core.network.generated.DisabledSongsResponse
import com.ferrotune.core.network.generated.DisabledStatusResponse
import com.ferrotune.core.network.generated.DiscoveryResponse
import com.ferrotune.core.network.generated.FerrotuneAlbumListResponse
import com.ferrotune.core.network.generated.FerrotuneAlbumResponse
import com.ferrotune.core.network.generated.FerrotuneArtistResponse
import com.ferrotune.core.network.generated.FerrotuneGenresResponse
import com.ferrotune.core.network.generated.FerrotunePlayHistoryResponse
import com.ferrotune.core.network.generated.FerrotuneRandomSongsResponse
import com.ferrotune.core.network.generated.FerrotuneSearchResponse
import com.ferrotune.core.network.generated.FerrotuneSimilarSongsResponse
import com.ferrotune.core.network.generated.FerrotuneSongResponse
import com.ferrotune.core.network.generated.FerrotuneStarredResponse
import com.ferrotune.core.network.generated.GetPreferenceResponse
import com.ferrotune.core.network.generated.GetQueueResponse
import com.ferrotune.core.network.generated.HomeContinueListeningSection
import com.ferrotune.core.network.generated.HomeForgottenFavoritesSection
import com.ferrotune.core.network.generated.HomePageResponse
import com.ferrotune.core.network.generated.ImportPlaylistRequest
import com.ferrotune.core.network.generated.ImportPlaylistResponse
import com.ferrotune.core.network.generated.LibrariesResponse
import com.ferrotune.core.network.generated.ListeningStatsResponse
import com.ferrotune.core.network.generated.LogListeningResponse
import com.ferrotune.core.network.generated.MatchMissingEntryRequest
import com.ferrotune.core.network.generated.MaterializeSmartPlaylistRequest
import com.ferrotune.core.network.generated.MaterializeSmartPlaylistResponse
import com.ferrotune.core.network.generated.MostLikedResponse
import com.ferrotune.core.network.generated.MostPlayedRecentlyResponse
import com.ferrotune.core.network.generated.MovePlaylistEntryRequest
import com.ferrotune.core.network.generated.MusicFoldersResponse
import com.ferrotune.core.network.generated.PeriodReviewResponse
import com.ferrotune.core.network.generated.PlaylistFolderResponse
import com.ferrotune.core.network.generated.PlaylistFoldersResponse
import com.ferrotune.core.network.generated.PlaylistMembershipRequest
import com.ferrotune.core.network.generated.PlaylistMembershipResponse
import com.ferrotune.core.network.generated.PlaylistSharesResponse
import com.ferrotune.core.network.generated.PlaylistSongsResponse
import com.ferrotune.core.network.generated.PodcastEpisodeView
import com.ferrotune.core.network.generated.PodcastEpisodesResponse
import com.ferrotune.core.network.generated.PodcastSubscriptionInfo
import com.ferrotune.core.network.generated.PodcastSubscriptionsResponse
import com.ferrotune.core.network.generated.PreferencesResponse
import com.ferrotune.core.network.generated.SavePodcastProgressRequest
import com.ferrotune.core.network.generated.SetPodcastPlayedRequest
import com.ferrotune.core.network.generated.QueueSuccessResponse
import com.ferrotune.core.network.generated.RecentPlaylistsResponse
import com.ferrotune.core.network.generated.RemovePlaylistSongsRequest
import com.ferrotune.core.network.generated.SessionSuccessResponse
import com.ferrotune.core.network.generated.SetPlaylistSharesRequest
import com.ferrotune.core.network.generated.SetPreferenceRequest
import com.ferrotune.core.network.generated.ShareableUsersResponse
import com.ferrotune.core.network.generated.SmartPlaylistInfo
import com.ferrotune.core.network.generated.SmartPlaylistSongsResponse
import com.ferrotune.core.network.generated.SmartPlaylistsResponse
import com.ferrotune.core.network.generated.SongIdsResponse
import com.ferrotune.core.network.generated.SongLikeResponse
import com.ferrotune.core.network.generated.SongPlaylistsResponse
import com.ferrotune.core.network.generated.SourceSongIdsResponse
import com.ferrotune.core.network.generated.SourceSongsRequest
import com.ferrotune.core.network.generated.StartQueueRequest
import com.ferrotune.core.network.generated.StartQueueResponse
import com.ferrotune.core.network.generated.StatsResponse
import com.ferrotune.core.network.generated.TransferPlaylistOwnershipRequest
import com.ferrotune.core.network.generated.UnmatchEntryRequest
import com.ferrotune.core.network.generated.UpdatePlaylistRequest
import com.ferrotune.core.network.generated.UpdatePodcastSubscriptionRequest
import com.ferrotune.core.network.generated.UpdatePreferencesRequest
import com.ferrotune.core.network.generated.UpdateSmartPlaylistRequest
import com.ferrotune.core.network.generated.UserInfo
import com.ferrotune.core.network.generated.WaveformResponse
import okhttp3.RequestBody
import retrofit2.http.Body
import retrofit2.http.DELETE
import retrofit2.http.GET
import retrofit2.http.HTTP
import retrofit2.http.Headers
import retrofit2.http.PATCH
import retrofit2.http.POST
import retrofit2.http.PUT
import retrofit2.http.Path
import retrofit2.http.Query
import retrofit2.http.QueryMap

/**
 * Native API surface. Instances are bound to one server URL and, optionally,
 * one bearer session token.
 */
interface FerrotuneApi {
    @GET("api/ping")
    suspend fun ping(): PingResponse

    @POST("api/auth/login")
    suspend fun login(@Body request: AuthLoginRequest): AuthLoginResponseDto

    @GET("api/auth/me")
    suspend fun me(): AuthMeResponseDto

    /** Whether the server offers "Sign in with passkey" (OIDC). Unauthenticated. */
    @GET("api/auth/oidc/config")
    suspend fun oidcConfig(): OidcConfigResponse

    /** Redeems the single-use code from an OIDC sign-in for a session. */
    @POST("api/auth/oidc/exchange")
    suspend fun oidcExchange(@Body request: OidcExchangeRequest): AuthLoginResponseDto

    @GET("api/users/me")
    suspend fun currentUser(): UserInfo

    @POST("api/auth/refresh")
    suspend fun refresh(): AuthSessionRefreshResponseDto

    @POST("api/auth/logout")
    suspend fun logout()

    @POST("api/sessions")
    suspend fun connectSession(@Body request: ConnectSessionRequest): ConnectSessionResponse

    @GET("api/sessions/clients")
    suspend fun sessionClients(): ClientListResponse

    @POST("api/sessions/{id}/heartbeat")
    suspend fun sessionHeartbeat(
        @Path("id") sessionId: String,
        @Body request: SessionHeartbeatRequest,
    ): SessionSuccessResponse

    @POST("api/sessions/{id}/command")
    suspend fun sessionCommand(
        @Path("id") sessionId: String,
        @Body request: SessionCommandRequest,
    ): SessionSuccessResponse

    /** Lets the server wake this app with a push message (FCM) while idle. */
    @PUT("api/push/device")
    suspend fun registerPushDevice(@Body request: PushDeviceRequest)

    @DELETE("api/push/device/{clientId}")
    suspend fun unregisterPushDevice(@Path("clientId") clientId: String)

    /** Answers a diagnostics request with the gzipped bundle (see NativeAudioLogger). */
    @Headers("Content-Encoding: gzip")
    @POST("api/sessions/{sessionId}/diagnostics/{requestId}")
    suspend fun uploadDiagnostics(
        @Path("sessionId") sessionId: String,
        @Path("requestId") requestId: String,
        @Body gzippedBundle: RequestBody,
    )

    @POST("api/queue/start")
    suspend fun startQueue(@Body request: StartQueueRequest): StartQueueResponse

    @POST("api/queue/add")
    suspend fun addToQueue(@Body request: AddToQueueRequest): QueueSuccessResponse

    @GET("api/queue")
    suspend fun queue(@QueryMap params: Map<String, String>): GetQueueResponse

    @GET("api/queue/current-window")
    suspend fun queueWindow(@QueryMap params: Map<String, String>): GetQueueResponse

    @DELETE("api/queue")
    suspend fun clearQueue(@QueryMap params: Map<String, String>): QueueSuccessResponse

    @DELETE("api/queue/up-next")
    suspend fun clearUpNext(@QueryMap params: Map<String, String>): QueueSuccessResponse

    @DELETE("api/queue/{position}")
    suspend fun removeFromQueue(
        @Path("position") position: Long,
        @QueryMap params: Map<String, String>,
    ): QueueSuccessResponse

    @POST("api/queue/position")
    suspend fun updateQueuePosition(@Body request: UpdateQueuePositionRequest): QueueSuccessResponse

    @POST("api/queue/move")
    suspend fun moveInQueue(@Body request: MoveInQueueRequest): QueueSuccessResponse

    @POST("api/queue/shuffle")
    suspend fun toggleQueueShuffle(@Body request: ShuffleRequest): QueueSuccessResponse

    @POST("api/queue/repeat")
    suspend fun setQueueRepeatMode(@Body request: RepeatModeRequest): QueueSuccessResponse

    @GET("api/songs/random")
    suspend fun randomSongs(@Query("size") size: Int): FerrotuneRandomSongsResponse

    @GET("api/search")
    suspend fun search(@QueryMap params: Map<String, String>): FerrotuneSearchResponse

    @GET("api/artists/{id}")
    suspend fun artist(@Path("id") id: String): FerrotuneArtistResponse

    @GET("api/artists/{id}/albums")
    suspend fun artistAlbums(
        @Path("id") id: String,
        @Query("offset") offset: Int,
        @Query("count") count: Int,
    ): ArtistAlbumsResponse

    @GET("api/artists/{id}/songs")
    suspend fun artistSongs(
        @Path("id") id: String,
        @QueryMap params: Map<String, String>,
    ): CollectionSongsResponse

    @GET("api/libraries")
    suspend fun libraries(): LibrariesResponse

    @GET("api/directory")
    suspend fun directory(@QueryMap params: Map<String, String>): DirectoryPagedResponse

    @GET("api/albums")
    suspend fun albums(@QueryMap params: Map<String, String>): FerrotuneAlbumListResponse

    @GET("api/albums/{id}")
    suspend fun album(@Path("id") id: String): FerrotuneAlbumResponse

    @GET("api/albums/{id}/songs")
    suspend fun albumSongs(
        @Path("id") id: String,
        @QueryMap params: Map<String, String>,
    ): CollectionSongsResponse

    @GET("api/songs/{id}")
    suspend fun song(@Path("id") id: String): FerrotuneSongResponse

    @GET("api/disabled-songs")
    suspend fun disabledSongs(): DisabledSongsResponse

    @PUT("api/songs/{id}/disabled")
    suspend fun setSongDisabled(
        @Path("id") id: String,
        @Body request: SetDisabledRequest,
    ): DisabledStatusResponse

    @POST("api/disabled-songs/bulk")
    suspend fun setSongsDisabled(@Body request: BulkSetDisabledRequest): BulkDisabledResponse

    @GET("api/songs/{id}/similar")
    suspend fun similarSongs(
        @Path("id") id: String,
        @Query("count") count: Int,
    ): FerrotuneSimilarSongsResponse

    @GET("api/songs/{id}/waveform")
    suspend fun waveform(@Path("id") id: String): WaveformResponse

    @GET("api/songs/ids")
    suspend fun songIds(@QueryMap params: Map<String, String>): SongIdsResponse

    @POST("api/sources/song-ids")
    suspend fun sourceSongIds(@Body request: SourceSongsRequest): SourceSongIdsResponse

    /** Genres, optionally name-filtered and sorted (`GenreSortField`) on the server. */
    @GET("api/genres")
    suspend fun genres(
        @Query("filter") filter: String? = null,
        @Query("sort") sort: String? = null,
        @Query("sortDir") sortDir: String? = null,
    ): FerrotuneGenresResponse

    @GET("api/history")
    suspend fun history(@QueryMap params: Map<String, String>): FerrotunePlayHistoryResponse

    @GET("api/starred")
    suspend fun starred(): FerrotuneStarredResponse

    @POST("api/star")
    suspend fun star(@Body request: StarRequest)

    @POST("api/unstar")
    suspend fun unstar(@Body request: StarRequest)

    @POST("api/rating")
    suspend fun setRating(@Body request: RatingRequest)

    @GET("api/home")
    suspend fun home(@QueryMap params: Map<String, String>): HomePageResponse

    @GET("api/continue-listening")
    suspend fun continueListening(
        @QueryMap params: Map<String, String>,
    ): HomeContinueListeningSection

    @GET("api/songs/most-played-recently")
    suspend fun mostPlayedRecently(
        @QueryMap params: Map<String, String>,
    ): MostPlayedRecentlyResponse

    /**
     * Plays newest first (`combine=true`: a listening session with the
     * scrobble of the same play as one entry).
     */
    @GET("api/history/entries")
    suspend fun historyEntries(@QueryMap params: Map<String, String>): ManagedHistoryEntriesResponse

    /** The user's liked songs, most likes first. */
    @GET("api/songs/most-liked")
    suspend fun mostLiked(
        @QueryMap params: Map<String, String>,
    ): MostLikedResponse

    /**
     * Likes the song again, or undoes its newest like when that is less than
     * 12 hours old. Liking also favorites the song.
     */
    @POST("api/songs/{id}/like")
    suspend fun toggleSongLike(@Path("id") songId: String): SongLikeResponse

    @GET("api/songs/forgotten-favorites")
    suspend fun forgottenFavorites(
        @QueryMap params: Map<String, String>,
    ): HomeForgottenFavoritesSection

    @GET("api/discovery/similar-songs")
    suspend fun discoverySimilarSongs(
        @QueryMap params: Map<String, String>,
    ): DiscoveryResponse

    @GET("api/stats")
    suspend fun stats(): StatsResponse

    @GET("api/listening/stats")
    suspend fun listeningStats(): ListeningStatsResponse

    @GET("api/listening/review")
    suspend fun periodReview(@QueryMap params: Map<String, String>): PeriodReviewResponse

    @POST("api/listening")
    suspend fun logListening(@Body request: LogListeningRequest): LogListeningResponse

    @GET("api/playlist-folders")
    suspend fun playlistFolders(): PlaylistFoldersResponse

    /** One folder level of playlists, filtered and sorted (`PlaylistsSortField`) on the server. */
    @GET("api/playlists/browse")
    suspend fun browsePlaylists(
        @Query("folderId") folderId: String? = null,
        @Query("filter") filter: String? = null,
        @Query("sort") sort: String? = null,
        @Query("sortDir") sortDir: String? = null,
    ): PlaylistBrowseResponse

    @POST("api/playlist-folders")
    suspend fun createPlaylistFolder(@Body request: CreateFolderRequest): PlaylistFolderResponse

    @PATCH("api/playlist-folders/{id}")
    suspend fun updatePlaylistFolder(
        @Path("id") id: String,
        @Body request: UpdateFolderRequest,
    ): PlaylistFolderResponse

    @DELETE("api/playlist-folders/{id}")
    suspend fun deletePlaylistFolder(@Path("id") id: String)

    @POST("api/playlists/import")
    suspend fun importPlaylist(@Body request: ImportPlaylistRequest): ImportPlaylistResponse

    @GET("api/playlists/{id}/songs")
    suspend fun playlistSongs(
        @Path("id") id: String,
        @QueryMap params: Map<String, String>,
    ): PlaylistSongsResponse

    @PUT("api/playlists/{id}")
    suspend fun updatePlaylist(
        @Path("id") id: String,
        @Body request: UpdatePlaylistRequest,
    ): PlaylistSongsResponse

    @DELETE("api/playlists/{id}")
    suspend fun deletePlaylist(@Path("id") id: String)

    @POST("api/playlists/{id}/songs")
    suspend fun addPlaylistSongs(
        @Path("id") id: String,
        @Body request: AddPlaylistSongsRequest,
    )

    @HTTP(method = "DELETE", path = "api/playlists/{id}/songs", hasBody = true)
    suspend fun removePlaylistSongs(
        @Path("id") id: String,
        @Body request: RemovePlaylistSongsRequest,
    )

    @PATCH("api/playlists/{id}/move")
    suspend fun movePlaylist(
        @Path("id") id: String,
        @Body request: MovePlaylistRequest,
    )

    @PUT("api/playlists/{id}/reorder")
    suspend fun reorderPlaylistSongs(
        @Path("id") id: String,
        @Body request: ReorderPlaylistRequest,
    )

    @POST("api/playlists/{id}/move-entry")
    suspend fun movePlaylistEntry(
        @Path("id") id: String,
        @Body request: MovePlaylistEntryRequest,
    )

    @POST("api/playlists/{id}/match-missing")
    suspend fun matchMissingEntry(
        @Path("id") id: String,
        @Body request: MatchMissingEntryRequest,
    )

    @POST("api/playlists/{id}/unmatch")
    suspend fun unmatchEntry(
        @Path("id") id: String,
        @Body request: UnmatchEntryRequest,
    )

    @POST("api/playlists/{id}/batch-match")
    suspend fun batchMatchEntries(
        @Path("id") id: String,
        @Body request: BatchMatchEntriesRequest,
    ): BatchMatchEntriesResponse

    @GET("api/playlists/containing-songs")
    suspend fun playlistsContainingSongs(
        @Query("songId") songIds: List<String>,
    ): SongPlaylistsResponse

    @POST("api/playlists/membership")
    suspend fun playlistMembership(
        @Body request: PlaylistMembershipRequest,
    ): PlaylistMembershipResponse

    @GET("api/playlists/recently-played")
    suspend fun recentlyPlayedPlaylists(): RecentPlaylistsResponse

    @GET("api/users/shareable")
    suspend fun shareableUsers(): ShareableUsersResponse

    @GET("api/preferences")
    suspend fun preferences(): PreferencesResponse

    @PUT("api/preferences")
    suspend fun updatePreferences(@Body request: UpdatePreferencesRequest): PreferencesResponse

    @PUT("api/preferences/{key}")
    suspend fun setPreference(
        @Path("key") key: String,
        @Body request: SetPreferenceRequest,
    ): GetPreferenceResponse

    @GET("api/music-folders")
    suspend fun musicFolders(): MusicFoldersResponse

    @GET("api/playlists/{id}/shares")
    suspend fun playlistShares(@Path("id") id: String): PlaylistSharesResponse

    @PUT("api/playlists/{id}/shares")
    suspend fun setPlaylistShares(
        @Path("id") id: String,
        @Body request: SetPlaylistSharesRequest,
    ): PlaylistSharesResponse

    @POST("api/playlists/{id}/transfer-ownership")
    suspend fun transferPlaylistOwnership(
        @Path("id") id: String,
        @Body request: TransferPlaylistOwnershipRequest,
    )

    @GET("api/smart-playlists")
    suspend fun smartPlaylists(): SmartPlaylistsResponse

    @GET("api/smart-playlists/{id}")
    suspend fun smartPlaylist(@Path("id") id: String): SmartPlaylistInfo

    @POST("api/smart-playlists")
    suspend fun createSmartPlaylist(
        @Body request: CreateSmartPlaylistRequest,
    ): CreateSmartPlaylistResponse

    @PUT("api/smart-playlists/{id}")
    suspend fun updateSmartPlaylist(
        @Path("id") id: String,
        @Body request: UpdateSmartPlaylistRequest,
    )

    @DELETE("api/smart-playlists/{id}")
    suspend fun deleteSmartPlaylist(@Path("id") id: String)

    @GET("api/smart-playlists/{id}/songs")
    suspend fun smartPlaylistSongs(
        @Path("id") id: String,
        @QueryMap params: Map<String, String>,
    ): SmartPlaylistSongsResponse

    @POST("api/smart-playlists/{id}/materialize")
    suspend fun materializeSmartPlaylist(
        @Path("id") id: String,
        @Body request: MaterializeSmartPlaylistRequest,
    ): MaterializeSmartPlaylistResponse

    /** The caller's Subscriptions and the Podcast Library standing (see `PodcastLibraryState`). */
    @GET("api/podcasts/subscriptions")
    suspend fun podcastSubscriptions(): PodcastSubscriptionsResponse

    /** Changes only the fields given; the show's playback speed is one of them. */
    @PATCH("api/podcasts/subscriptions/{id}")
    suspend fun updatePodcastSubscription(
        @Path("id") subscriptionId: Long,
        @Body request: UpdatePodcastSubscriptionRequest,
    ): PodcastSubscriptionInfo

    /** One page of a Subscription's Episodes, newest first; discarded ones only when asked. */
    @GET("api/podcasts/subscriptions/{id}/episodes")
    suspend fun podcastEpisodes(
        @Path("id") subscriptionId: Long,
        @Query("limit") limit: Int,
        @Query("offset") offset: Int,
        @Query("includeDiscarded") includeDiscarded: Boolean,
    ): PodcastEpisodesResponse

    /** The caller's New Episodes across all Subscriptions, newest first (GLOSSARY "New Episode"). */
    @GET("api/podcasts/new-episodes")
    suspend fun newPodcastEpisodes(
        @Query("limit") limit: Int,
        @Query("offset") offset: Int,
    ): PodcastEpisodesResponse

    /** Downloads the Episode for the caller (lifting their own Discard) and returns it with its song. */
    @POST("api/podcasts/episodes/{id}/fetch")
    suspend fun fetchPodcastEpisode(@Path("id") episodeId: Long): PodcastEpisodeView

    @POST("api/podcasts/episodes/{id}/discard")
    suspend fun discardPodcastEpisode(@Path("id") episodeId: Long)

    @PUT("api/podcasts/episodes/{id}/played")
    suspend fun setPodcastEpisodePlayed(
        @Path("id") episodeId: Long,
        @Body request: SetPodcastPlayedRequest,
    ): PodcastEpisodeView

    /** Saves the resume position; the server marks the Episode Played near its end. */
    @PUT("api/podcasts/episodes/{id}/progress")
    suspend fun savePodcastProgress(
        @Path("id") episodeId: Long,
        @Body request: SavePodcastProgressRequest,
    ): PodcastEpisodeView

    /** The Episode behind a Podcast Library song; 404 for music songs. */
    @GET("api/podcasts/songs/{songId}/episode")
    suspend fun podcastSongEpisode(@Path("songId") songId: String): PodcastEpisodeView
}
