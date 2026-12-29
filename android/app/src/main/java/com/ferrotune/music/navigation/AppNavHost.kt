package com.ferrotune.music.navigation

import androidx.compose.animation.ExitTransition
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.LibraryMusic
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavGraph.Companion.findStartDestination
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import com.ferrotune.core.actions.LocalServerUrl
import com.ferrotune.core.designsystem.components.ConfirmDialog
import com.ferrotune.core.designsystem.components.LocalNavigationOrigins
import com.ferrotune.core.designsystem.components.LocalSheetOverlay
import com.ferrotune.core.designsystem.components.NavigationOrigins
import com.ferrotune.core.designsystem.theme.FerrotuneTheme
import com.ferrotune.core.model.ThemeMode
import com.ferrotune.feature.auth.LoginScreen
import com.ferrotune.feature.downloads.ui.DownloadsScreen
import com.ferrotune.feature.feedback.FeedbackOverlay
import com.ferrotune.feature.feedback.FeedbackViewModel
import com.ferrotune.feature.feedback.SheetFeedbackButton
import com.ferrotune.feature.home.ui.HomeLayoutSettingsScreen
import com.ferrotune.feature.home.ui.HomeLinkTarget
import com.ferrotune.feature.home.ui.HomeScreen
import com.ferrotune.feature.home.ui.HomeSectionDetailScreen
import com.ferrotune.feature.home.ui.ProfileScreen
import com.ferrotune.feature.home.ui.ReviewScreen
import com.ferrotune.feature.library.ui.AlbumDetailScreen
import com.ferrotune.feature.library.ui.ArtistDetailScreen
import com.ferrotune.feature.library.ui.FavoritesScreen
import com.ferrotune.feature.library.ui.GenreDetailScreen
import com.ferrotune.feature.library.ui.HistoryScreen
import com.ferrotune.feature.library.ui.LibraryScreen
import com.ferrotune.feature.library.ui.ListeningActivityScreen
import com.ferrotune.feature.library.ui.SearchScreen
import com.ferrotune.feature.library.ui.SongRadioScreen
import com.ferrotune.feature.player.LocalQueuePanel
import com.ferrotune.feature.player.MiniPlayerBar
import com.ferrotune.feature.player.NowPlayingOverlay
import com.ferrotune.feature.player.PlaybackClientsMenuSection
import com.ferrotune.feature.player.PlaybackOwnerStrip
import com.ferrotune.feature.player.QueuePanelHost
import com.ferrotune.feature.player.QueuePanelState
import com.ferrotune.feature.player.rememberNowPlayingSheetState
import com.ferrotune.feature.playlists.ui.PlaylistDetailScreen
import com.ferrotune.feature.playlists.ui.PlaylistsScreen
import com.ferrotune.feature.playlists.ui.SmartPlaylistDetailScreen
import com.ferrotune.feature.playlists.ui.SmartPlaylistEditorScreen
import com.ferrotune.feature.podcasts.ui.PodcastShowScreen
import com.ferrotune.feature.podcasts.ui.PodcastsScreen
import com.ferrotune.feature.settings.ui.SettingsScreen

object Routes {
    const val LOGIN = "login"
    const val HOME = "home"
    const val LIBRARY = "library"
    const val PLAYLISTS = "playlists"
    const val SEARCH = "search"
    const val FAVORITES = "favorites"
    const val HISTORY = "history"
    const val LISTENING_ACTIVITY = "history/activity"
    const val ALBUM = "album/{albumId}"
    const val ARTIST = "artist/{artistId}"
    const val GENRE = "genre/{genre}"
    const val SONG_RADIO = "song_radio/{songId}"
    const val PLAYLIST = "playlist/{playlistId}"
    const val SMART_PLAYLIST = "smart_playlist/{smartPlaylistId}"
    const val SMART_PLAYLIST_EDITOR = "smart_playlist_editor?smartPlaylistId={smartPlaylistId}"
    const val STATS = "stats"
    const val REVIEW = "review"
    const val DOWNLOADS = "downloads"
    const val PODCASTS = "podcasts"
    const val PODCAST = "podcast/{subscriptionId}"
    const val NEW_EPISODES = "podcasts/new"
    const val SETTINGS = "settings"
    const val HOME_LAYOUT_SETTINGS = "settings/home"
    const val HOME_SECTION = "home_section/{sectionId}"

    fun homeSection(sectionId: String) = "home_section/$sectionId"

    fun podcast(subscriptionId: Long) = "podcast/$subscriptionId"

    fun album(albumId: String) = "album/$albumId"

    fun artist(artistId: String) = "artist/$artistId"

    fun genre(genre: String) = "genre/${java.net.URLEncoder.encode(genre, "UTF-8")}"

    fun songRadio(songId: String) = "song_radio/$songId"

    fun playlist(playlistId: String) = "playlist/$playlistId"

    fun smartPlaylist(smartPlaylistId: String) = "smart_playlist/$smartPlaylistId"

    fun smartPlaylistEditor(smartPlaylistId: String? = null) =
        "smart_playlist_editor" + (smartPlaylistId?.let { "?smartPlaylistId=$it" } ?: "")
}

@Composable
fun FerrotuneApp(
    openNowPlaying: Boolean = false,
    onOpenNowPlayingHandled: () -> Unit = {},
    viewModel: AppViewModel = hiltViewModel(),
) {
    val state by viewModel.uiState.collectAsStateWithLifecycle()
    LifecycleEventEffect(Lifecycle.Event.ON_START) { viewModel.onForeground() }
    val systemDark = isSystemInDarkTheme()
    val darkTheme = when (state.themeMode) {
        ThemeMode.SYSTEM -> systemDark
        ThemeMode.LIGHT -> false
        ThemeMode.DARK -> true
    }

    FerrotuneTheme(darkTheme = darkTheme, accent = state.accent) {
        // A different account gets a fresh navigation stack, so no screen or
        // view model keeps showing the previous account's library.
        key(state.activeAccount?.id) {
            FerrotuneAppContent(
                state = state,
                viewModel = viewModel,
                openNowPlaying = openNowPlaying,
                onOpenNowPlayingHandled = onOpenNowPlayingHandled,
            )
        }
    }
}

@Composable
private fun OfflineBanner() {
    Surface(
        color = MaterialTheme.colorScheme.errorContainer,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Text(
            text = "Offline — showing downloaded content",
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onErrorContainer,
            modifier = Modifier
                .statusBarsPadding()
                .padding(horizontal = 16.dp, vertical = 6.dp),
        )
    }
}

@Composable
private fun FerrotuneAppContent(
    state: AppUiState,
    viewModel: AppViewModel,
    openNowPlaying: Boolean,
    onOpenNowPlayingHandled: () -> Unit,
) {
    if (state.isLoading) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator()
        }
        return
    }

    val navController = rememberNavController()
    val backStackEntry by navController.currentBackStackEntryAsState()
    val currentRoute = backStackEntry?.destination?.route
    val showChrome = currentRoute != Routes.LOGIN
    val selectedDestination = currentRoute.bottomNavDestination()

    val nowPlayingSheet = rememberNowPlayingSheetState()
    var nowPlayingOpen by remember { mutableStateOf(false) }

    LaunchedEffect(openNowPlaying) {
        if (openNowPlaying) {
            nowPlayingOpen = true
            onOpenNowPlayingHandled()
        }
    }

    val snackbarHostState = remember { SnackbarHostState() }
    LaunchedEffect(viewModel) {
        viewModel.messages.collect { message ->
            snackbarHostState.currentSnackbarData?.dismiss()
            snackbarHostState.showSnackbar(message.text, withDismissAction = message.isError)
        }
    }

    val queuePanel = remember { QueuePanelState() }
    val navigationOrigins = remember { NavigationOrigins() }
    // One feedback state for the app's button and the copy inside modal sheets.
    val feedback: FeedbackViewModel = hiltViewModel()
    CompositionLocalProvider(
        LocalServerUrl provides state.activeAccount?.serverUrl,
        LocalQueuePanel provides queuePanel,
        LocalNavigationOrigins provides navigationOrigins,
        LocalSheetOverlay provides { SheetFeedbackButton(feedback) },
    ) {
    ProvideMediaActions(navController) {
    Box(modifier = Modifier.fillMaxSize()) {
    Scaffold(
        contentWindowInsets = WindowInsets(0),
        bottomBar = {
            if (showChrome) {
                FerrotuneBottomNav(
                    selected = selectedDestination,
                    onSelect = { destination ->
                        navController.navigateTopLevel(destination.route)
                    },
                )
            }
        },
    ) { padding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding),
        ) {
            if (!state.isOnline) {
                OfflineBanner()
            }
            // The banner covers the status bar, so screens below it must not pad for it again.
            Box(
                modifier = Modifier
                    .weight(1f)
                    .then(
                        if (state.isOnline) Modifier else Modifier.consumeWindowInsets(WindowInsets.statusBars),
                    ),
            ) {
            NavHost(
                navController = navController,
                startDestination = if (state.activeAccount != null) Routes.HOME else Routes.LOGIN,
                modifier = Modifier.fillMaxSize(),
                // A screen opened from a tile shrinks back into it on pop
                // (ScreenFrame); the screen underneath must not slide meanwhile.
                enterTransition = { defaultEnterTransition() },
                exitTransition = {
                    navigationOrigins.setPopping(initialState.id, false)
                    defaultExitTransition()
                },
                popEnterTransition = {
                    if (navigationOrigins.originOf(initialState.id) != null) {
                        originPopEnterTransition()
                    } else {
                        defaultPopEnterTransition()
                    }
                },
                popExitTransition = {
                    navigationOrigins.setPopping(initialState.id, true)
                    if (navigationOrigins.originOf(initialState.id) != null) {
                        ExitTransition.KeepUntilTransitionsFinished
                    } else {
                        defaultPopExitTransition()
                    }
                },
                predictivePopEnterTransition = {
                    if (navigationOrigins.originOf(initialState.id) != null) {
                        originPopEnterTransition()
                    } else {
                        predictivePopEnterTransition()
                    }
                },
                predictivePopExitTransition = { swipeEdge ->
                    navigationOrigins.setPopping(initialState.id, true)
                    if (navigationOrigins.originOf(initialState.id) != null) {
                        ExitTransition.KeepUntilTransitionsFinished
                    } else {
                        predictivePopExitTransition(swipeEdge)
                    }
                },
            ) {
                screen(Routes.LOGIN) {
                    LoginScreen(
                        onLoggedIn = {
                            navController.navigate(Routes.HOME) {
                                popUpTo(Routes.LOGIN) { inclusive = true }
                            }
                        },
                    )
                }
                screen(Routes.HOME) {
                    HomeScreen(
                        accounts = state.accounts,
                        activeAccountId = state.activeAccount?.id,
                        onSwitchAccount = viewModel::switchAccount,
                        onAddAccount = { navController.navigate(Routes.LOGIN) },
                        onSignOut = {
                            viewModel.signOutLocally()
                            navController.navigate(Routes.LOGIN) {
                                popUpTo(Routes.HOME) { inclusive = true }
                            }
                        },
                        onOpenLink = navController::openHomeLink,
                        onOpenSearch = { navController.navigateTopLevel(Routes.SEARCH) },
                        onOpenStats = { navController.navigate(Routes.STATS) },
                        onOpenReview = { navController.navigate(Routes.REVIEW) },
                        onOpenDownloads = { navController.navigate(Routes.DOWNLOADS) },
                        onOpenPodcasts = { navController.navigateTopLevel(Routes.PODCASTS) },
                        accountMenuExtra = { PlaybackClientsMenuSection() },
                    )
                }
                screen(
                    route = Routes.HOME_SECTION,
                    arguments = listOf(navArgument("sectionId") { type = NavType.StringType }),
                ) {
                    HomeSectionDetailScreen(
                        onBack = { navController.popBackStack() },
                        onOpenLink = navController::openHomeLink,
                    )
                }
                screen(Routes.LIBRARY) {
                    LibraryScreen()
                }
                screen(Routes.PLAYLISTS) {
                    PlaylistsScreen(
                        onOpenPlaylist = { navController.navigate(Routes.playlist(it)) },
                        onOpenSmartPlaylist = {
                            navController.navigate(Routes.smartPlaylist(it))
                        },
                        onCreateSmartPlaylist = {
                            navController.navigate(Routes.smartPlaylistEditor())
                        },
                    )
                }
                screen(Routes.SEARCH) {
                    SearchScreen()
                }
                screen(Routes.FAVORITES) {
                    FavoritesScreen(onBack = { navController.popBackStack() })
                }
                screen(Routes.HISTORY) {
                    HistoryScreen(
                        onBack = { navController.popBackStack() },
                        onOpenActivity = { navController.navigate(Routes.LISTENING_ACTIVITY) },
                    )
                }
                screen(Routes.LISTENING_ACTIVITY) {
                    ListeningActivityScreen(onBack = { navController.popBackStack() })
                }
                screen(
                    route = Routes.ALBUM,
                    arguments = listOf(navArgument("albumId") { type = NavType.StringType }),
                ) {
                    AlbumDetailScreen(onBack = { navController.popBackStack() })
                }
                screen(
                    route = Routes.ARTIST,
                    arguments = listOf(navArgument("artistId") { type = NavType.StringType }),
                ) {
                    ArtistDetailScreen(onBack = { navController.popBackStack() })
                }
                screen(
                    route = Routes.GENRE,
                    arguments = listOf(navArgument("genre") { type = NavType.StringType }),
                ) {
                    GenreDetailScreen(onBack = { navController.popBackStack() })
                }
                screen(
                    route = Routes.SONG_RADIO,
                    arguments = listOf(navArgument("songId") { type = NavType.StringType }),
                ) {
                    SongRadioScreen(onBack = { navController.popBackStack() })
                }
                screen(
                    route = Routes.PLAYLIST,
                    arguments = listOf(navArgument("playlistId") { type = NavType.StringType }),
                ) {
                    PlaylistDetailScreen(onBack = { navController.popBackStack() })
                }
                screen(
                    route = Routes.SMART_PLAYLIST,
                    arguments = listOf(
                        navArgument("smartPlaylistId") { type = NavType.StringType },
                    ),
                ) { entry ->
                    SmartPlaylistDetailScreen(
                        onBack = { navController.popBackStack() },
                        onOpenPlaylist = { navController.navigate(Routes.playlist(it)) },
                        onEditRules = {
                            val smartPlaylistId = entry.arguments
                                ?.getString("smartPlaylistId")
                            navController.navigate(Routes.smartPlaylistEditor(smartPlaylistId))
                        },
                    )
                }
                screen(
                    route = Routes.SMART_PLAYLIST_EDITOR,
                    arguments = listOf(
                        navArgument("smartPlaylistId") {
                            type = NavType.StringType
                            nullable = true
                            defaultValue = null
                        },
                    ),
                ) {
                    SmartPlaylistEditorScreen(onDone = { navController.popBackStack() })
                }
                screen(Routes.DOWNLOADS) {
                    DownloadsScreen(onBack = { navController.popBackStack() })
                }
                screen(Routes.PODCASTS) {
                    PodcastsScreen(
                        onOpenPodcast = { navController.navigate(Routes.podcast(it)) },
                        onOpenNewEpisodes = { navController.navigate(Routes.NEW_EPISODES) },
                    )
                }
                screen(
                    route = Routes.PODCAST,
                    arguments = listOf(navArgument("subscriptionId") { type = NavType.LongType }),
                ) {
                    PodcastShowScreen(onBack = { navController.popBackStack() })
                }
                // Same screen without a subscriptionId: the New Episodes of all shows.
                screen(Routes.NEW_EPISODES) {
                    PodcastShowScreen(onBack = { navController.popBackStack() })
                }
                screen(Routes.SETTINGS) {
                    SettingsScreen(
                        accountLabel = state.activeAccount?.label,
                        serverUrl = state.activeAccount?.serverUrl,
                        username = state.activeAccount?.username,
                        accounts = state.accounts,
                        activeAccountId = state.activeAccount?.id,
                        onSwitchAccount = viewModel::switchAccount,
                        onAddAccount = { navController.navigate(Routes.LOGIN) },
                        onOpenHomeLayout = {
                            navController.navigate(Routes.HOME_LAYOUT_SETTINGS)
                        },
                        onOpenDownloads = { navController.navigate(Routes.DOWNLOADS) },
                        onSignOut = {
                            viewModel.signOutLocally()
                            navController.navigate(Routes.LOGIN) {
                                popUpTo(Routes.HOME) { inclusive = true }
                            }
                        },
                    )
                }
                screen(Routes.HOME_LAYOUT_SETTINGS) {
                    HomeLayoutSettingsScreen(onBack = { navController.popBackStack() })
                }
                screen(Routes.STATS) {
                    ProfileScreen(
                        onBack = { navController.popBackStack() },
                        onOpenReview = { navController.navigate(Routes.REVIEW) },
                        onOpenActivity = { navController.navigate(Routes.LISTENING_ACTIVITY) },
                        onSignOut = {
                            viewModel.signOutLocally()
                            navController.navigate(Routes.LOGIN) {
                                popUpTo(Routes.HOME) { inclusive = true }
                            }
                        },
                    )
                }
                screen(Routes.REVIEW) {
                    ReviewScreen(onBack = { navController.popBackStack() })
                }
            }
            SnackbarHost(
                hostState = snackbarHostState,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .padding(bottom = 8.dp),
            )
            }
            if (showChrome) {
                PlaybackOwnerStrip()
                MiniPlayerBar(
                    onOpenNowPlaying = { nowPlayingOpen = true },
                    onExpandDrag = nowPlayingSheet::dragBy,
                    onExpandDragEnd = { velocityY ->
                        if (nowPlayingSheet.shouldOpenOnRelease(velocityY)) {
                            nowPlayingOpen = true
                        } else {
                            nowPlayingSheet.close()
                        }
                    },
                )
            }
        }
    }

        NowPlayingOverlay(
            open = nowPlayingOpen,
            state = nowPlayingSheet,
            onOpenChange = { nowPlayingOpen = it },
        )
        QueuePanelHost(state = queuePanel)
        // Above the bottom navigation and mini player, clear of the mini
        // player's waveform scrubber, where it stays out of the way.
        FeedbackOverlay(
            viewModel = feedback,
            currentRoute = currentRoute,
            accountKey = state.activeAccount?.id,
            bottomPadding = if (showChrome) 170.dp else 16.dp,
        )
    }
    }
    }

    state.switchError?.let { message ->
        ConfirmDialog(
            title = "Account switch failed",
            message = message,
            confirmLabel = "OK",
            onDismiss = viewModel::dismissSwitchError,
            onConfirm = viewModel::dismissSwitchError,
        )
    }
}

internal fun androidx.navigation.NavHostController.navigateTopLevel(route: String) {
    // Match the web client's bottom nav: each tab opens at its root, replacing
    // whatever was stacked on top of Home. The previous saveState/restoreState
    // combination made the Home tab restore stale pushed screens (e.g. Settings
    // -> Home layout) instead of returning Home.
    navigate(route) {
        popUpTo(Routes.HOME) { inclusive = route == Routes.HOME }
        launchSingleTop = true
    }
}

private val BottomNavDestination.route: String
    get() = when (this) {
        BottomNavDestination.HOME -> Routes.HOME
        BottomNavDestination.SEARCH -> Routes.SEARCH
        BottomNavDestination.LIBRARY -> Routes.LIBRARY
        BottomNavDestination.PLAYLISTS -> Routes.PLAYLISTS
        BottomNavDestination.PODCASTS -> Routes.PODCASTS
        BottomNavDestination.SETTINGS -> Routes.SETTINGS
    }

/** Matches the web client's `startsWith` active-tab rules. */
private fun String?.bottomNavDestination(): BottomNavDestination? = when (this) {
    Routes.HOME -> BottomNavDestination.HOME
    Routes.SEARCH -> BottomNavDestination.SEARCH
    Routes.LIBRARY,
    Routes.ALBUM,
    Routes.ARTIST,
    Routes.GENRE,
    Routes.SONG_RADIO,
    Routes.FAVORITES,
    Routes.HISTORY,
    -> BottomNavDestination.LIBRARY

    Routes.PLAYLISTS,
    Routes.PLAYLIST,
    Routes.SMART_PLAYLIST,
    Routes.SMART_PLAYLIST_EDITOR,
    -> BottomNavDestination.PLAYLISTS

    Routes.PODCASTS,
    Routes.PODCAST,
    -> BottomNavDestination.PODCASTS

    Routes.SETTINGS,
    Routes.HOME_LAYOUT_SETTINGS,
    -> BottomNavDestination.SETTINGS

    else -> null
}

private fun androidx.navigation.NavHostController.openHomeLink(target: HomeLinkTarget) {
    when (target) {
        HomeLinkTarget.Favorites -> navigate(Routes.FAVORITES)
        HomeLinkTarget.History -> navigate(Routes.HISTORY)
        is HomeLinkTarget.Section -> navigate(Routes.homeSection(target.sectionId))
        is HomeLinkTarget.Playlist -> navigate(Routes.playlist(target.id))
        is HomeLinkTarget.SmartPlaylist -> navigate(Routes.smartPlaylist(target.id))
        is HomeLinkTarget.Album -> navigate(Routes.album(target.id))
        is HomeLinkTarget.Artist -> navigate(Routes.artist(target.id))
        is HomeLinkTarget.SongRadio -> navigate(Routes.songRadio(target.id))
        is HomeLinkTarget.Genre -> navigate(Routes.genre(target.name))
    }
}
