package com.ferrotune.feature.podcasts.ui

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Podcasts
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.ferrotune.core.designsystem.components.DetailHeader
import com.ferrotune.core.designsystem.components.DetailHero
import com.ferrotune.core.designsystem.components.EmptyState
import com.ferrotune.core.designsystem.components.ErrorState
import com.ferrotune.core.designsystem.components.LoadingState
import com.ferrotune.core.designsystem.components.MediaCard
import com.ferrotune.core.designsystem.components.MediaGridMinCellWidth
import com.ferrotune.core.network.generated.PodcastLibraryState
import com.ferrotune.core.network.generated.PodcastSubscriptionInfo

private val PODCASTS_BACKDROP = Color(0x338B5CF6)
private val PODCASTS_ICON_GRADIENT = listOf(Color(0xFF8B5CF6), Color(0xFF5B21B6))

/** Web Podcasts page: the caller's Subscriptions. Adding shows, OPML and search stay on the web. */
@Composable
fun PodcastsScreen(
    onBack: () -> Unit,
    onOpenPodcast: (Long) -> Unit,
    modifier: Modifier = Modifier,
    viewModel: PodcastsViewModel = hiltViewModel(),
) {
    val state by viewModel.uiState.collectAsStateWithLifecycle()
    Scaffold(
        modifier = modifier,
        contentWindowInsets = WindowInsets(0),
    ) { padding ->
        LazyVerticalGrid(
            columns = GridCells.Adaptive(MediaGridMinCellWidth),
            modifier = Modifier
                .fillMaxSize()
                .padding(padding),
            contentPadding = PaddingValues(bottom = 24.dp),
        ) {
            item(key = "hero", span = { GridItemSpan(maxLineSpan) }) {
                DetailHero(backdropColor = PODCASTS_BACKDROP) {
                    DetailHeader(
                        title = "Podcasts",
                        label = "Collection",
                        icon = Icons.Filled.Podcasts,
                        iconGradient = PODCASTS_ICON_GRADIENT,
                        showBackButton = true,
                        onBack = onBack,
                    )
                }
            }
            when {
                state.loading -> item(key = "loading", span = { GridItemSpan(maxLineSpan) }) { LoadingState() }
                state.error != null -> item(key = "error", span = { GridItemSpan(maxLineSpan) }) {
                    ErrorState(message = state.error!!)
                }

                state.library == PodcastLibraryState.NOT_CHOSEN -> item(key = "off", span = { GridItemSpan(maxLineSpan) }) {
                    EmptyState(
                        message = "Podcasts are off",
                        icon = Icons.Filled.Podcasts,
                        description = "An admin needs to choose a Podcast Library in server settings",
                    )
                }

                state.subscriptions.isEmpty() -> item(key = "empty", span = { GridItemSpan(maxLineSpan) }) {
                    EmptyState(
                        message = "No podcasts yet",
                        icon = Icons.Filled.Podcasts,
                        description = if (state.library == PodcastLibraryState.NO_ACCESS) {
                            "You no longer have access to the Podcast Library"
                        } else {
                            "Add shows on the web, then they appear here"
                        },
                    )
                }

                else -> {
                    if (state.library == PodcastLibraryState.NO_ACCESS) {
                        item(key = "no-access", span = { GridItemSpan(maxLineSpan) }) {
                            Text(
                                text = "You no longer have access to the Podcast Library",
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                            )
                        }
                    }
                    items(state.subscriptions, key = { it.id }) { subscription ->
                        SubscriptionCard(subscription, onClick = { onOpenPodcast(subscription.id) })
                    }
                }
            }
        }
    }
}

@Composable
private fun SubscriptionCard(subscription: PodcastSubscriptionInfo, onClick: () -> Unit) {
    MediaCard(
        title = subscription.title ?: subscription.url,
        subtitle = listOfNotNull(
            subscription.author?.takeIf { it.isNotBlank() },
            "Paused".takeIf { subscription.paused },
        ).joinToString(" • ").ifEmpty { null },
        coverModel = subscription.artwork,
        seed = subscription.id.toString(),
        placeholder = Icons.Filled.Podcasts,
        onClick = onClick,
    )
}
