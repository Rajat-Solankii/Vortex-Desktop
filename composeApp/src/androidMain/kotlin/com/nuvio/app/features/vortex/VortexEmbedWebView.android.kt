package com.nuvio.app.features.vortex

import android.annotation.SuppressLint
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.view.ViewGroup
import android.webkit.JavascriptInterface
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.viewinterop.AndroidView
import java.io.ByteArrayInputStream

private class VortexAndroidVideoBridge(
    private val onStateUpdate: (
        playing: Boolean,
        currentTime: Double,
        duration: Double,
        buffered: Double,
        muted: Boolean,
        volume: Double,
        ready: Boolean,
        buffering: Boolean,
    ) -> Unit,
    private val onNoVideoDetected: () -> Unit,
) {
    private val mainHandler = Handler(Looper.getMainLooper())

    @JavascriptInterface
    fun onVideoState(
        playing: Boolean,
        currentTime: Double,
        duration: Double,
        buffered: Double,
        muted: Boolean,
        volume: Double,
        ready: Boolean,
        buffering: Boolean,
    ) {
        mainHandler.post {
            onStateUpdate(playing, currentTime, duration, buffered, muted, volume, ready, buffering)
        }
    }

    @JavascriptInterface
    fun onBridgeUnavailable() {
        mainHandler.post { onNoVideoDetected() }
    }

    companion object {
        const val BRIDGE_NAME = "VortexVideoBridge"

        const val INSTALL_BRIDGE_JS = """
            (function() {
                try {
                    if (window.__vortexVideoInstalled) return;
                    window.__vortexVideoInstalled = true;
                    var trackedVideo = null;
                    var attachChecks = 0;

                    function findBestVideo() {
                        var videos = document.querySelectorAll('video');
                        for (var i = 0; i < videos.length; i++) {
                            var v = videos[i];
                            if (v.currentSrc || v.src || v.duration > 0) return v;
                        }
                        return videos.length > 0 ? videos[0] : null;
                    }

                    function reportState() {
                        var v = trackedVideo || findBestVideo();
                        if (!v) return;
                        trackedVideo = v;
                        var buffered = 0;
                        try {
                            if (v.buffered && v.buffered.length > 0) {
                                buffered = v.buffered.end(v.buffered.length - 1);
                            }
                        } catch (e) {}
                        var ready = v.readyState >= 2 || (isFinite(v.duration) && v.duration > 0);
                        var buffering = !v.paused && v.readyState < 3;
                        if (window.VortexVideoBridge) {
                            window.VortexVideoBridge.onVideoState(
                                !v.paused && !v.ended,
                                isFinite(v.currentTime) ? v.currentTime : 0,
                                isFinite(v.duration) ? v.duration : 0,
                                isFinite(buffered) ? buffered : 0,
                                Boolean(v.muted),
                                isFinite(v.volume) ? v.volume : 1,
                                Boolean(ready),
                                Boolean(buffering)
                            );
                        }
                    }

                    window.__vortexVideo = {
                        play: function() {
                            var v = trackedVideo || findBestVideo();
                            if (v) v.play().catch(function(){});
                        },
                        pause: function() {
                            var v = trackedVideo || findBestVideo();
                            if (v) v.pause();
                        },
                        seekTo: function(sec) {
                            var v = trackedVideo || findBestVideo();
                            if (v && isFinite(sec)) v.currentTime = Math.max(0, sec);
                        },
                        setMuted: function(m) {
                            var v = trackedVideo || findBestVideo();
                            if (v) v.muted = Boolean(m);
                        },
                        setVolume: function(vol) {
                            var v = trackedVideo || findBestVideo();
                            if (v && isFinite(vol)) v.volume = Math.max(0, Math.min(1, vol));
                        }
                    };

                    var timer = setInterval(function() {
                        attachChecks++;
                        var v = findBestVideo();
                        if (v) {
                            trackedVideo = v;
                            reportState();
                        } else if (attachChecks === 18 && window.VortexVideoBridge) {
                            window.VortexVideoBridge.onBridgeUnavailable();
                            clearInterval(timer);
                        }
                    }, 450);
                } catch (e) {
                    if (window.VortexVideoBridge) window.VortexVideoBridge.onBridgeUnavailable();
                }
            })();
        """
    }
}

@SuppressLint("SetJavaScriptEnabled")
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
    val latestOnBlocked by rememberUpdatedState(onBlockedCountChanged)
    val latestOnLoading by rememberUpdatedState(onLoadingChanged)
    val latestOnError by rememberUpdatedState(onError)

    var webViewRef by remember { mutableStateOf<WebView?>(null) }
    var lastLoadedKey by remember { mutableStateOf("") }
    var blockedCount by remember(embedUrl, reloadToken) { mutableIntStateOf(0) }

    val mainHandler = remember { Handler(Looper.getMainLooper()) }
    val bridge = remember(embedUrl, reloadToken) {
        VortexAndroidVideoBridge(
            onStateUpdate = { playing, time, dur, buf, muted, vol, ready, buffering ->
                latestController?.updateFromNativeBridge(
                    playing = playing,
                    currentTime = time,
                    duration = dur,
                    buffered = buf,
                    muted = muted,
                    vol = vol,
                    ready = ready,
                    buffering = buffering,
                )
            },
            onNoVideoDetected = {
                latestController?.markBridgeUnavailable()
            },
        )
    }

    DisposableEffect(Unit) {
        onDispose {
            latestController?.detach()
            webViewRef?.let { wv ->
                wv.stopLoading()
                wv.destroy()
            }
            webViewRef = null
        }
    }

    val currentLoadKey = "$embedUrl#$reloadToken"
    val embedHost = remember(embedUrl) { VortexAdShield.hostOf(embedUrl) }

    AndroidView(
        modifier = modifier,
        factory = { context ->
            WebView(context).apply {
                layoutParams = ViewGroup.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT,
                )
                setBackgroundColor(android.graphics.Color.BLACK)
                settings.apply {
                    javaScriptEnabled = true
                    domStorageEnabled = true
                    mediaPlaybackRequiresUserGesture = false
                    allowContentAccess = true
                    allowFileAccess = false
                    setSupportMultipleWindows(true)
                    mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
                    userAgentString =
                        "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 " +
                            "(KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36"
                }

                addJavascriptInterface(bridge, VortexAndroidVideoBridge.BRIDGE_NAME)
                latestController?.attachEvaluator { script ->
                    post { evaluateJavascript(script, null) }
                }

                webChromeClient = object : WebChromeClient() {
                    override fun onCreateWindow(
                        view: WebView?,
                        isDialog: Boolean,
                        isUserGesture: Boolean,
                        resultMsg: Message?,
                    ): Boolean {
                        blockedCount += 1
                        latestOnBlocked(blockedCount)
                        return false
                    }

                    override fun onJsAlert(view: WebView?, url: String?, message: String?, result: JsResult?): Boolean {
                        result?.confirm()
                        return true
                    }

                    override fun onJsConfirm(view: WebView?, url: String?, message: String?, result: JsResult?): Boolean {
                        result?.confirm()
                        return true
                    }

                    override fun onJsPrompt(
                        view: WebView?,
                        url: String?,
                        message: String?,
                        defaultValue: String?,
                        result: JsPromptResult?,
                    ): Boolean {
                        result?.cancel()
                        return true
                    }
                }

                webViewClient = object : WebViewClient() {
                    override fun shouldInterceptRequest(
                        view: WebView?,
                        request: WebResourceRequest?,
                    ): WebResourceResponse? {
                        val reqUrl = request?.url?.toString() ?: return null
                        if (VortexAdShield.isAdUrl(reqUrl)) {
                            mainHandler.post {
                                blockedCount += 1
                                latestOnBlocked(blockedCount)
                            }
                            return WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(ByteArray(0)))
                        }
                        return super.shouldInterceptRequest(view, request)
                    }

                    override fun shouldOverrideUrlLoading(view: WebView?, request: WebResourceRequest?): Boolean {
                        val reqUrl = request?.url?.toString() ?: return true
                        val block = if (request.isForMainFrame) {
                            VortexAdShield.shouldBlockNavigation(reqUrl, embedHost)
                        } else {
                            VortexAdShield.shouldBlockSubframeNavigation(reqUrl)
                        }
                        if (block) {
                            blockedCount += 1
                            latestOnBlocked(blockedCount)
                        }
                        return block
                    }

                    override fun onPageFinished(view: WebView?, url: String?) {
                        super.onPageFinished(view, url)
                        view?.evaluateJavascript(VortexAdShield.ANTI_REDIRECT_JS, null)
                        view?.evaluateJavascript(VortexAndroidVideoBridge.INSTALL_BRIDGE_JS, null)
                        latestOnLoading(false)
                    }

                    override fun onReceivedError(
                        view: WebView?,
                        errorCode: Int,
                        description: String?,
                        failingUrl: String?,
                    ) {
                        super.onReceivedError(view, errorCode, description, failingUrl)
                        if (failingUrl == embedUrl) {
                            latestOnLoading(false)
                            latestOnError(description ?: "Failed to load embed page.")
                        }
                    }
                }

                webViewRef = this
                lastLoadedKey = currentLoadKey
                latestOnLoading(true)
                loadUrl(embedUrl)
            }
        },
        update = { webView ->
            webViewRef = webView
            if (lastLoadedKey != currentLoadKey) {
                lastLoadedKey = currentLoadKey
                latestController?.attachEvaluator { script ->
                    webView.post { webView.evaluateJavascript(script, null) }
                }
                latestOnLoading(true)
                webView.loadUrl(embedUrl)
            }
        },
    )
}
