package com.nuvio.app.features.vortex

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.awt.SwingPanel
import androidx.compose.ui.graphics.Color
import co.touchlab.kermit.Logger
import com.nuvio.app.features.player.desktop.AwtNativeViewResolver
import com.nuvio.app.features.player.desktop.DesktopHostOs
import com.nuvio.app.features.player.desktop.NativePlayerBridge
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.awt.Canvas
import java.awt.event.ComponentAdapter
import java.awt.event.ComponentEvent
import java.util.concurrent.Executors
import javax.swing.SwingUtilities
import kotlin.math.roundToInt

private val log = Logger.withTag("VortexEmbedDesktop")
private val embedDestroyExecutor = Executors.newSingleThreadExecutor { runnable ->
    Thread(runnable, "vortex-embed-destroy").apply { isDaemon = true }
}

private class DesktopEmbedSession {
    private val lock = Any()
    var handle: Long = 0L
        private set
    var creating: Boolean = false
    var released: Boolean = false
        private set

    fun beginCreate(): Boolean = synchronized(lock) {
        if (released || creating || handle != 0L) return@synchronized false
        creating = true
        true
    }

    fun attachCreatedHandle(newHandle: Long): Boolean = synchronized(lock) {
        creating = false
        if (released) {
            false
        } else {
            handle = newHandle
            true
        }
    }

    fun failCreate() = synchronized(lock) {
        creating = false
    }

    fun currentHandle(): Long = synchronized(lock) {
        if (released) 0L else handle
    }

    fun destroy() {
        val toDestroy = synchronized(lock) {
            if (released) return
            released = true
            creating = false
            val current = handle
            handle = 0L
            current
        }
        if (toDestroy != 0L) {
            embedDestroyExecutor.execute {
                runCatching { NativePlayerBridge.destroyEmbedWebView(toDestroy) }
                    .onFailure { log.w(it) { "Failed destroying desktop WebView2 embed" } }
            }
        }
    }
}

@Composable
actual fun VortexEmbedWebView(
    embedUrl: String,
    reloadToken: Int,
    controller: VortexWebVideoController?,
    onBlockedCountChanged: (Int) -> Unit,
    onLoadingChanged: (Boolean) -> Unit,
    onError: (String) -> Unit,
    modifier: Modifier,
) {
    val latestController by rememberUpdatedState(controller)
    val latestOnBlockedCountChanged by rememberUpdatedState(onBlockedCountChanged)
    val latestOnLoadingChanged by rememberUpdatedState(onLoadingChanged)
    val latestOnError by rememberUpdatedState(onError)

    if (DesktopHostOs.current != DesktopHostOs.WINDOWS) {
        LaunchedEffect(embedUrl, reloadToken) {
            latestController?.markBridgeUnavailable()
            latestOnLoadingChanged(false)
            latestOnError("Embedded web fallback player is only supported on Windows. Switch servers or open in external player.")
        }
        Box(modifier = modifier.background(Color.Black))
        return
    }

    key<Unit>(embedUrl, reloadToken) {
        val coroutineScope = rememberCoroutineScope()
        val session = remember { DesktopEmbedSession() }

        DisposableEffect(session) {
            latestOnBlockedCountChanged(0)
            latestOnLoadingChanged(true)
            latestController?.markBridgeUnavailable()
            onDispose {
                latestController?.detach()
                session.destroy()
            }
        }

        SwingPanel<Canvas>(
            modifier = modifier,
            background = Color.Black,
            factory = {
                val blockedHosts = VortexAdShield.AD_DOMAINS.toTypedArray()

                val canvas: Canvas = object : Canvas() {
                    init {
                        background = java.awt.Color.BLACK
                        isFocusable = true
                        addComponentListener(object : ComponentAdapter() {
                            override fun componentResized(event: ComponentEvent) {
                                syncSizeOrAttach()
                            }

                            override fun componentShown(event: ComponentEvent) {
                                syncSizeOrAttach()
                            }
                        })
                    }

                    override fun addNotify() {
                        super.addNotify()
                        SwingUtilities.invokeLater { syncSizeOrAttach() }
                    }

                    override fun removeNotify() {
                        session.destroy()
                        super.removeNotify()
                    }

                    private fun physicalDimensions(): Pair<Int, Int> {
                        val transform = graphicsConfiguration?.defaultTransform
                        val scaleX = transform?.scaleX ?: 1.0
                        val scaleY = transform?.scaleY ?: 1.0
                        val w = (width * scaleX).roundToInt().coerceAtLeast(1)
                        val h = (height * scaleY).roundToInt().coerceAtLeast(1)
                        return w to h
                    }

                    private fun syncSizeOrAttach() {
                        if (!isDisplayable || width <= 1 || height <= 1 || session.released) return

                        val existingHandle = session.currentHandle()
                        if (existingHandle != 0L) {
                            val (w, h) = physicalDimensions()
                            NativePlayerBridge.resizeEmbedWebView(existingHandle, w, h)
                            return
                        }

                        if (!session.beginCreate()) return
                        val hostHwnd = runCatching {
                            AwtNativeViewResolver.resolveNativeViewPointer(this)
                        }.getOrDefault(0L)
                        if (hostHwnd == 0L) {
                            session.failCreate()
                            return
                        }

                        coroutineScope.launch(Dispatchers.IO) {
                            val created = runCatching {
                                NativePlayerBridge.ensureLoaded()
                                NativePlayerBridge.createEmbedWebView(hostHwnd, embedUrl, blockedHosts)
                            }
                            created.onSuccess { newHandle ->
                                if (newHandle == 0L || !session.attachCreatedHandle(newHandle)) {
                                    if (newHandle != 0L) {
                                        runCatching { NativePlayerBridge.destroyEmbedWebView(newHandle) }
                                    }
                                    return@onSuccess
                                }
                                SwingUtilities.invokeLater {
                                    if (!session.released && isDisplayable && width > 1 && height > 1) {
                                        val (w, h) = physicalDimensions()
                                        NativePlayerBridge.resizeEmbedWebView(newHandle, w, h)
                                    }
                                }
                                withContext(Dispatchers.Main) {
                                    if (!session.released) {
                                        latestController?.markBridgeUnavailable()
                                        latestOnLoadingChanged(false)
                                    }
                                }
                            }.onFailure { error ->
                                session.failCreate()
                                log.w(error) { "Failed creating Windows WebView2 embed player" }
                                withContext(Dispatchers.Main) {
                                    if (!session.released) {
                                        latestOnLoadingChanged(false)
                                        latestOnError(error.message ?: "Failed to load embedded web player.")
                                    }
                                }
                            }
                        }
                    }
                }
                canvas
            },
            update = { canvas: Canvas ->
                canvas.repaint()
            },
        )
    }
}
