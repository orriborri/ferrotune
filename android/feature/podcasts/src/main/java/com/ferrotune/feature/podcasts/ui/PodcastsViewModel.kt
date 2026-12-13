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
)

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
            _uiState.update { it.copy(loading = true, error = null) }
            try {
                val response = repository.subscriptions()
                _uiState.value = PodcastsUiState(
                    loading = false,
                    library = response.library,
                    subscriptions = response.subscriptions,
                )
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                _uiState.update { it.copy(loading = false, error = e.readableMessage() ?: "Couldn't load podcasts") }
            }
        }
    }
}
