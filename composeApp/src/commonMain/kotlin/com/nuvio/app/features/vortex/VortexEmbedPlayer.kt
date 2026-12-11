package com.nuvio.app.features.vortex

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.nuvio.app.core.ui.nuvio

object VortexColors {
    val Accent = Color(0xFF06B6D4)
    val Background = Color(0xFF080A0F)
    val SurfaceCard = Color(0xFF131722)
    val SurfaceElevated = Color(0xFF1A202E)
    val TextPrimary = Color.White
    val TextSecondary = Color(0xFFB3BCCB)
}

/**
 * Platform-specific WebView host for embedded Vortex fallback playback.
 * Uses WebView2 + native AdShield on Windows, WebView on Android, WKWebView on iOS.
 */
@Composable
expect fun VortexEmbedWebView(
    embedUrl: String,
    reloadToken: Int,
    controller: VortexWebVideoController?,
    onBlockedCountChanged: (Int) -> Unit,
    onLoadingChanged: (Boolean) -> Unit,
    onError: (String) -> Unit,
    modifier: Modifier = Modifier,
)

/**
 * Reusable embedded fallback player surface combining [VortexEmbedWebView] + [VortexNativeControls].
 */
@Composable
fun VortexEmbedPlayer(
    embedUrl: String,
    title: String,
    subtitle: String? = null,
    serverName: String = "Vortex Web Player",
    isFullscreen: Boolean = false,
    onBack: () -> Unit,
    onOpenServers: () -> Unit = {},
    onToggleFullscreen: () -> Unit = {},
    onError: ((String) -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val accent = MaterialTheme.nuvio.colors.accent
    val controller = remember(embedUrl) { VortexWebVideoController() }
    var reloadToken by remember(embedUrl) { mutableIntStateOf(0) }
    var isLoading by remember(embedUrl) { mutableStateOf(true) }
    var blockedCount by remember(embedUrl) { mutableIntStateOf(0) }
    var controlsVisible by remember { mutableStateOf(true) }
    var errorMessage by remember(embedUrl) { mutableStateOf<String?>(null) }

    Box(modifier = modifier.background(Color.Black)) {
        VortexEmbedWebView(
            embedUrl = embedUrl,
            reloadToken = reloadToken,
            controller = controller,
            onBlockedCountChanged = { blockedCount = it },
            onLoadingChanged = { isLoading = it },
            onError = { msg ->
                errorMessage = msg
                onError?.invoke(msg)
            },
            modifier = Modifier.fillMaxSize(),
        )

        if (isLoading && errorMessage == null) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color.Black.copy(alpha = 0.62f)),
                contentAlignment = Alignment.Center,
            ) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    CircularProgressIndicator(
                        color = accent,
                        strokeWidth = 3.dp,
                        modifier = Modifier.size(36.dp),
                    )
                    Text(
                        text = "Loading $serverName...",
                        color = Color.White.copy(alpha = 0.85f),
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Medium,
                    )
                }
            }
        }

        val currentError = errorMessage
        if (currentError != null) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color.Black.copy(alpha = 0.88f))
                    .padding(24.dp),
                contentAlignment = Alignment.Center,
            ) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Text(
                        text = currentError,
                        color = Color.White,
                        fontSize = 14.sp,
                        textAlign = TextAlign.Center,
                    )
                    Button(
                        onClick = {
                            errorMessage = null
                            isLoading = true
                            reloadToken += 1
                        },
                        shape = RoundedCornerShape(999.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = accent),
                    ) {
                        Text(text = "Retry", color = Color.White)
                    }
                }
            }
        }

        VortexNativeControls(
            controller = controller,
            title = title,
            subtitle = if (blockedCount > 0) {
                listOfNotNull(subtitle, "$blockedCount ads blocked").joinToString(" · ")
            } else {
                subtitle
            },
            serverName = serverName,
            isFullscreen = isFullscreen,
            controlsVisible = controlsVisible,
            onToggleControls = { controlsVisible = !controlsVisible },
            onBack = onBack,
            onOpenServers = onOpenServers,
            onRefresh = {
                errorMessage = null
                isLoading = true
                reloadToken += 1
            },
            onToggleFullscreen = onToggleFullscreen,
            modifier = Modifier.fillMaxSize(),
        )
    }
}
