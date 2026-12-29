package com.ferrotune.feature.podcasts.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.DownloadDone
import androidx.compose.material.icons.filled.DownloadForOffline
import androidx.compose.material.icons.filled.MoreHoriz
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Podcasts
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.paging.LoadState
import androidx.paging.compose.collectAsLazyPagingItems
import androidx.paging.compose.itemKey
import com.ferrotune.core.designsystem.components.DetailHeader
import com.ferrotune.core.designsystem.components.DetailHero
import com.ferrotune.core.designsystem.components.EmptyState
import com.ferrotune.core.designsystem.components.ErrorState
import com.ferrotune.core.designsystem.components.LoadingState
import com.ferrotune.core.designsystem.components.MediaAction
import com.ferrotune.core.designsystem.components.MediaActionSheet
import com.ferrotune.core.designsystem.components.PagingListFooter
import com.ferrotune.core.designsystem.components.formatTotalDuration
import com.ferrotune.core.network.generated.PodcastEpisodeView
import com.ferrotune.core.network.readableMessage
import com.ferrotune.feature.podcasts.data.formatPublishedDate
import com.ferrotune.feature.podcasts.data.htmlToText

private val SHOW_BACKDROP = Color(0x338B5CF6)
private val SHOW_ICON_GRADIENT = listOf(Color(0xFF8B5CF6), Color(0xFF5B21B6))

/** Web Podcast page: one Subscription's header and its Episodes, newest first; or the New Episodes of all shows. */
@Composable
fun PodcastShowScreen(
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    viewModel: PodcastShowViewModel = hiltViewModel(),
) {
    val state by viewModel.uiState.collectAsStateWithLifecycle()
    val showDiscarded by viewModel.showDiscarded.collectAsStateWithLifecycle()
    val downloaded by viewModel.downloadedSongIds.collectAsStateWithLifecycle()
    val fetching by viewModel.fetching.collectAsStateWithLifecycle()
    val episodes = viewModel.episodes.collectAsLazyPagingItems()
    val subscription = state.subscription
    var sheetEpisode by remember { mutableStateOf<PodcastEpisodeView?>(null) }
    val listState = rememberLazyListState()

    Scaffold(
        modifier = modifier,
        contentWindowInsets = WindowInsets(0),
    ) { padding ->
        LazyColumn(
            state = listState,
            modifier = Modifier
                .fillMaxSize()
                .padding(padding),
        ) {
            item(key = "hero") {
                DetailHero(backdropColor = SHOW_BACKDROP) {
                    DetailHeader(
                        title = if (state.newEpisodes) "New episodes" else subscription?.title ?: subscription?.url.orEmpty(),
                        label = if (state.newEpisodes) "Podcasts" else "Podcast",
                        subtitle = subscription?.author?.takeIf { it.isNotBlank() },
                        coverModel = subscription?.artwork,
                        coverPlaceholder = Icons.Filled.Podcasts,
                        icon = Icons.Filled.Podcasts,
                        iconGradient = SHOW_ICON_GRADIENT,
                        seed = subscription?.id?.toString(),
                        showBackButton = true,
                        onBack = onBack,
                    )
                }
            }
            when {
                state.loading -> item(key = "loading") { LoadingState() }
                state.error != null -> item(key = "error") { ErrorState(message = state.error!!) }
                !state.newEpisodes && subscription == null -> item(key = "missing") {
                    EmptyState(
                        message = "Podcast not found",
                        icon = Icons.Filled.Podcasts,
                        description = "You are not subscribed to this show",
                    )
                }

                else -> {
                    if (!state.newEpisodes) item(key = "filters") {
                        Row(
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            FilterChip(
                                selected = showDiscarded,
                                onClick = { viewModel.setShowDiscarded(!showDiscarded) },
                                label = { Text("Show discarded") },
                            )
                        }
                    }
                    val refreshing = episodes.loadState.refresh
                    when {
                        refreshing is LoadState.Error && episodes.itemCount == 0 -> item(key = "episodes-error") {
                            ErrorState(message = refreshing.error.readableMessage() ?: "Couldn't load episodes")
                        }

                        refreshing is LoadState.Loading && episodes.itemCount == 0 -> item(key = "episodes-loading") {
                            LoadingState()
                        }

                        refreshing is LoadState.NotLoading && episodes.itemCount == 0 -> item(key = "episodes-empty") {
                            EmptyState(
                                message = if (state.newEpisodes) "No new episodes" else "No episodes to show",
                                icon = Icons.Filled.Podcasts,
                                description = "Unplayed episodes from the last 30 days show here".takeIf { state.newEpisodes },
                            )
                        }

                        else -> {
                            items(
                                count = episodes.itemCount,
                                key = episodes.itemKey { it.id },
                            ) { index ->
                                episodes[index]?.let { episode ->
                                    EpisodeRow(
                                        episode = episode,
                                        showTitle = if (state.newEpisodes) state.shows[episode.subscriptionId]?.title else null,
                                        downloaded = episode.songId != null && episode.songId in downloaded,
                                        fetching = episode.id in fetching,
                                        onPlay = { viewModel.play(episode) },
                                        onMore = { sheetEpisode = episode },
                                    )
                                }
                            }
                            item(key = "footer") {
                                PagingListFooter(isLoading = episodes.loadState.append is LoadState.Loading)
                            }
                        }
                    }
                }
            }
        }
    }

    val episode = sheetEpisode
    val show = episode?.let { state.shows[it.subscriptionId] } ?: subscription
    MediaActionSheet(
        expanded = episode != null,
        onDismiss = { sheetEpisode = null },
        title = episode?.title,
        subtitle = show?.title,
        coverModel = episode?.artworkUrl ?: show?.artwork,
        seed = show?.id?.toString(),
        placeholder = Icons.Filled.Podcasts,
        actions = episode?.let { ep ->
            val isDownloaded = ep.songId != null && ep.songId in downloaded
            buildList {
                add(MediaAction("Play", Icons.Filled.PlayArrow) { viewModel.play(ep) })
                if (isDownloaded) {
                    add(MediaAction("Remove download", Icons.Filled.DeleteOutline) { viewModel.removeDownload(ep) })
                } else {
                    add(MediaAction("Download for offline", Icons.Filled.DownloadForOffline) { viewModel.download(ep) })
                }
                add(
                    MediaAction(
                        if (ep.played) "Mark unplayed" else "Mark played",
                        Icons.Filled.Check,
                    ) { viewModel.setPlayed(ep) },
                )
                if (!ep.discarded) {
                    add(
                        MediaAction("Discard", Icons.Filled.Delete, separatorBefore = true, destructive = true) {
                            viewModel.discard(ep)
                        },
                    )
                }
            }
        }.orEmpty(),
    )
}

@Composable
private fun EpisodeRow(
    episode: PodcastEpisodeView,
    /** The show's name, on lists that mix shows. */
    showTitle: String?,
    downloaded: Boolean,
    fetching: Boolean,
    onPlay: () -> Unit,
    onMore: () -> Unit,
) {
    var notesOpen by rememberSaveable(episode.id) { mutableStateOf(false) }
    val notes = remember(episode.showNotes) { episode.showNotes?.let { htmlToText(it) }?.takeIf { it.isNotEmpty() } }
    val duration = episode.durationSeconds?.takeIf { it > 0 }
    val meta = listOfNotNull(
        showTitle,
        formatPublishedDate(episode.publishedAt),
        duration?.let { formatTotalDuration(it) },
    ).joinToString(" • ")
    val progress = duration?.let { (episode.positionMs / (it * 1000f)).coerceIn(0f, 1f) }

    Column(modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 8.dp, bottom = 4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = episode.title,
                    style = MaterialTheme.typography.bodyLarge,
                    color = if (episode.played) MaterialTheme.colorScheme.onSurfaceVariant else Color.Unspecified,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (fetching) {
                        Text(
                            text = "Getting episode…",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    } else if (meta.isNotEmpty()) {
                        Text(
                            text = meta,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    if (downloaded) {
                        Icon(
                            Icons.Filled.DownloadDone,
                            contentDescription = "Downloaded",
                            modifier = Modifier.height(14.dp),
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    if (episode.played) {
                        Icon(
                            Icons.Filled.CheckCircle,
                            contentDescription = "Played",
                            modifier = Modifier.height(14.dp),
                            tint = MaterialTheme.colorScheme.primary,
                        )
                    }
                }
                if (progress != null && episode.started) {
                    LinearProgressIndicator(
                        progress = { progress },
                        modifier = Modifier.fillMaxWidth().padding(top = 6.dp),
                    )
                }
            }
            IconButton(onClick = onPlay, enabled = !fetching) {
                Icon(Icons.Filled.PlayArrow, contentDescription = "Play episode")
            }
            IconButton(onClick = onMore) {
                Icon(Icons.Filled.MoreHoriz, contentDescription = "Episode options")
            }
        }
        if (notes != null) {
            TextButton(onClick = { notesOpen = !notesOpen }) {
                Text(if (notesOpen) "Hide Show Notes" else "Show Notes")
            }
            if (notesOpen) {
                // Feed text as plain text: never rendered as HTML.
                SelectionContainer {
                    Text(
                        text = notes,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 4.dp, vertical = 4.dp),
                    )
                }
            }
        }
    }
}
