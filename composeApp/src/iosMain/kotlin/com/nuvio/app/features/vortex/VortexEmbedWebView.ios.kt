package com.nuvio.app.features.vortex

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.interop.UIKitView
import kotlinx.cinterop.ExperimentalForeignApi
import platform.CoreGraphics.CGRectMake
import platform.Foundation.NSError
import platform.Foundation.NSURL
import platform.Foundation.NSURLRequest
import platform.UIKit.UIColor
import platform.WebKit.WKAudiovisualMediaTypeNone
import platform.WebKit.WKNavigation
import platform.WebKit.WKNavigationAction
import platform.WebKit.WKNavigationActionPolicy
import platform.WebKit.WKNavigationDelegateProtocol
import platform.WebKit.WKUIDelegateProtocol
import platform.WebKit.WKUserContentController
import platform.WebKit.WKUserScript
import platform.WebKit.WKUserScriptInjectionTime
import platform.WebKit.WKWebView
import platform.WebKit.WKWebViewConfiguration
import platform.WebKit.WKWindowFeatures
import platform.darwin.NSObject

@OptIn(ExperimentalForeignApi::class)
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

    var lastLoadedKey by remember { mutableStateOf("") }
    var blockedCount by remember(embedUrl, reloadToken) { mutableIntStateOf(0) }
    val embedHost = remember(embedUrl) { VortexAdShield.hostOf(embedUrl) }

    val navigationDelegate = remember(embedHost) {
        object : NSObject(), WKNavigationDelegateProtocol {
            override fun webView(
                webView: WKWebView,
                decidePolicyForNavigationAction: WKNavigationAction,
                decisionHandler: (WKNavigationActionPolicy) -> Unit,
            ) {
                val targetUrl = decidePolicyForNavigationAction.request.URL?.absoluteString.orEmpty()
                val isMainFrame = decidePolicyForNavigationAction.targetFrame?.mainFrame ?: true
                val block = if (isMainFrame) {
                    VortexAdShield.shouldBlockNavigation(targetUrl, embedHost)
                } else {
                    VortexAdShield.shouldBlockSubframeNavigation(targetUrl)
                }
                if (block) {
                    blockedCount += 1
                    latestOnBlocked(blockedCount)
                    decisionHandler(WKNavigationActionPolicy.WKNavigationActionPolicyCancel)
                } else {
                    decisionHandler(WKNavigationActionPolicy.WKNavigationActionPolicyAllow)
                }
            }

            @Suppress("CONFLICTING_OVERLOADS")
            override fun webView(webView: WKWebView, didFinishNavigation: WKNavigation?) {
                webView.evaluateJavaScript(VortexAdShield.ANTI_REDIRECT_JS, completionHandler = null)
                latestController?.markBridgeUnavailable()
                latestOnLoading(false)
            }

            @Suppress("CONFLICTING_OVERLOADS")
            override fun webView(webView: WKWebView, didFailNavigation: WKNavigation?, withError: NSError) {
                latestOnLoading(false)
                latestOnError(withError.localizedDescription)
            }

            @Suppress("CONFLICTING_OVERLOADS")
            override fun webView(webView: WKWebView, didFailProvisionalNavigation: WKNavigation?, withError: NSError) {
                latestOnLoading(false)
                latestOnError(withError.localizedDescription)
            }
        }
    }

    val uiDelegate = remember {
        object : NSObject(), WKUIDelegateProtocol {
            override fun webView(
                webView: WKWebView,
                createWebViewWithConfiguration: WKWebViewConfiguration,
                forNavigationAction: WKNavigationAction,
                windowFeatures: WKWindowFeatures,
            ): WKWebView? {
                blockedCount += 1
                latestOnBlocked(blockedCount)
                return null
            }
        }
    }

    DisposableEffect(Unit) {
        latestController?.markBridgeUnavailable()
        onDispose {
            latestController?.detach()
        }
    }

    val currentLoadKey = "$embedUrl#$reloadToken"

    UIKitView(
        modifier = modifier,
        factory = {
            val contentController = WKUserContentController().apply {
                addUserScript(
                    WKUserScript(
                        source = VortexAdShield.ANTI_REDIRECT_JS,
                        injectionTime = WKUserScriptInjectionTime.WKUserScriptInjectionTimeAtDocumentEnd,
                        forMainFrameOnly = false,
                    ),
                )
            }
            val config = WKWebViewConfiguration().apply {
                userContentController = contentController
                allowsInlineMediaPlayback = true
                mediaTypesRequiringUserActionForPlayback = WKAudiovisualMediaTypeNone
            }
            WKWebView(frame = CGRectMake(0.0, 0.0, 0.0, 0.0), configuration = config).apply {
                backgroundColor = UIColor.blackColor
                opaque = true
                this.navigationDelegate = navigationDelegate
                this.UIDelegate = uiDelegate
                latestController?.attachEvaluator { js ->
                    evaluateJavaScript(js, completionHandler = null)
                }
                lastLoadedKey = currentLoadKey
                latestOnLoading(true)
                NSURL.URLWithString(embedUrl)?.let { nsUrl ->
                    loadRequest(NSURLRequest.requestWithURL(nsUrl))
                }
            }
        },
        update = { webView ->
            if (lastLoadedKey != currentLoadKey) {
                lastLoadedKey = currentLoadKey
                latestOnLoading(true)
                NSURL.URLWithString(embedUrl)?.let { nsUrl ->
                    webView.loadRequest(NSURLRequest.requestWithURL(nsUrl))
                }
            }
        },
    )
}
