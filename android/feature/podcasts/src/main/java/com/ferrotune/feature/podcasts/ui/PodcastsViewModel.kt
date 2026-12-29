package com.ferrotune.feature.podcasts.ui

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.ferrotune.core.network.generated.PodcastLibraryState
import com.ferrotune.core.network.generated.PodcastSubscriptionInfo
import com.ferrotune.core.network.readableMessage
import com.ferrotune.feature.podcasts.data.PodcastRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class PodcastsUiState(
    val loading: Boolean = true,
    val error: String? = null,
    val library: PodcastLibraryState = PodcastLibraryState.READY,
    val subscriptions: List<PodcastSubscriptionInfo> = emptyList(),
    /** New Episodes per Subscription id (GLOSSARY "New Episode"). */
    val newCounts: Map<Long, Int> = emptyMap(),
) {
    val newTotal: Int get() = newCounts.values.sum()
}

/** The caller's Subscriptions for the Podcasts screen. Adding shows stays on the web. */
@HiltViewModel
class PodcastsViewModel @Inject constructor(
    private val repository: PodcastRepository,
) : ViewModel() {
    private val _uiState = MutableStateFlow(PodcastsUiState())
    val uiState: StateFlow<PodcastsUiState> = _uiState.asStateFlow()

    init {
        load()
    }

    fun load() {
        viewModelScope.launch {
            // A reload keeps the grid on screen; only the first load shows the spinner.
            _uiState.update { it.copy(loading = it.subscriptions.isEmpty(), error = null) }
            try {
                val response = repository.subscriptions()
                val newEpisodes = if (response.subscriptions.isEmpty()) emptyList() else repository.newEpisodes()
                _uiState.value = PodcastsUiState(
                    loading = false,
                    library = response.library,
                    subscriptions = response.subscriptions,
                    newCounts = newEpisodes.groupingBy { it.subscriptionId }.eachCount(),
                )
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                _uiState.update { it.copy(loading = false, error = e.readableMessage() ?: "Couldn't load podcasts") }
            }
        }
    }
}
