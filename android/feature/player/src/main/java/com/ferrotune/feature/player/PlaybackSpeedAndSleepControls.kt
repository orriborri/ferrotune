package com.ferrotune.feature.player

import android.os.SystemClock
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Bedtime
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.ferrotune.core.designsystem.theme.LocalDarkTheme
import com.ferrotune.core.media.PODCAST_PLAYBACK_SPEEDS
import com.ferrotune.core.media.SleepTimerSpec
import com.ferrotune.core.media.formatPlaybackSpeed
import kotlinx.coroutines.delay

private val SLEEP_MINUTES = listOf(5, 15, 30, 45, 60)

/** The Now Playing pill buttons (web shadcn `outline`), shared by the Queue, speed and sleep controls. */
@Composable
internal fun OutlinePillButton(onClick: () -> Unit, content: @Composable RowScope.() -> Unit) {
    val input = MaterialTheme.colorScheme.outlineVariant
    OutlinedButton(
        onClick = onClick,
        shape = CircleShape,
        border = BorderStroke(1.dp, input),
        colors = ButtonDefaults.outlinedButtonColors(
            containerColor = if (LocalDarkTheme.current) input.copy(alpha = 0.3f) else MaterialTheme.colorScheme.background,
            contentColor = MaterialTheme.colorScheme.onSurface,
        ),
        content = content,
    )
}

/** The show's speed for the playing Episode, changed from a menu. */
@Composable
internal fun PlaybackSpeedButton(speed: Double, onSelect: (Double) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        OutlinePillButton(onClick = { open = true }) {
            Text(formatPlaybackSpeed(speed))
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            PODCAST_PLAYBACK_SPEEDS.forEach { option ->
                DropdownMenuItem(
                    text = {
                        Text(
                            formatPlaybackSpeed(option),
                            fontWeight = if (option == speed) FontWeight.Bold else null,
                        )
                    },
                    onClick = {
                        open = false
                        if (option != speed) onSelect(option)
                    },
                )
            }
        }
    }
}

/** This device's sleep timer: its remaining time while running, and a menu to start, change or cancel it. */
@Composable
internal fun SleepTimerButton(timer: SleepTimerSpec?, isFollowing: Boolean, onSet: (SleepTimerSpec?) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val now by produceState(SystemClock.elapsedRealtime(), timer) {
        while (timer is SleepTimerSpec.Until) {
            value = SystemClock.elapsedRealtime()
            delay(1_000)
        }
    }
    Box {
        OutlinePillButton(onClick = { open = true }) {
            Icon(Icons.Filled.Bedtime, contentDescription = "Sleep timer", modifier = Modifier.size(16.dp))
            when (timer) {
                null -> Unit
                SleepTimerSpec.EndOfTrack -> Text("End of track", modifier = Modifier.padding(start = 6.dp))
                is SleepTimerSpec.Until -> Text(
                    formatRemaining(timer.endsAtElapsedMs - now),
                    modifier = Modifier.padding(start = 6.dp),
                )
            }
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            if (timer != null) {
                DropdownMenuItem(
                    text = { Text("Cancel timer") },
                    onClick = {
                        open = false
                        onSet(null)
                    },
                )
            }
            SLEEP_MINUTES.forEach { minutes ->
                DropdownMenuItem(
                    text = { Text("$minutes minutes") },
                    onClick = {
                        open = false
                        onSet(SleepTimerSpec.Until(SystemClock.elapsedRealtime() + minutes * 60_000L))
                    },
                )
            }
            // A remote's track length is unknown here, so end of track needs this device to play.
            if (!isFollowing) {
                DropdownMenuItem(
                    text = { Text("End of track") },
                    onClick = {
                        open = false
                        onSet(SleepTimerSpec.EndOfTrack)
                    },
                )
            }
        }
    }
}

/** "m:ss" left, rounded up to the second; never negative. */
internal fun formatRemaining(remainingMs: Long): String {
    val seconds = (remainingMs.coerceAtLeast(0) + 999) / 1000
    return "%d:%02d".format(seconds / 60, seconds % 60)
}
