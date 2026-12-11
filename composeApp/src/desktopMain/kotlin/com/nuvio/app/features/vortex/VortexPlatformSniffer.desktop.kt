package com.nuvio.app.features.vortex

import co.touchlab.kermit.Logger
import com.nuvio.app.features.player.desktop.DesktopHostOs
import com.nuvio.app.features.player.desktop.NativePlayerBridge
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

internal actual object VortexPlatformSniffer {
    private val log = Logger.withTag("VortexPlatformSniffer")
    private val json = Json { ignoreUnknownKeys = true }
    private val sniffSlots = Semaphore(2)

    private const val DESKTOP_SNIFFER_UA =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 " +
            "(KHTML, like Gecko) Chrome/137.0.0.0 Safari/537.36"

    actual suspend fun sniff(embedUrl: String, timeoutMs: Long): VortexExtractedMedia? {
        if (DesktopHostOs.current != DesktopHostOs.WINDOWS) return null
        if (embedUrl.isBlank() || timeoutMs <= 0L) return null

        return sniffSlots.withPermit {
            val origin = VortexMediaExtractor.originOf(embedUrl)
            val headerLines = buildList {
                origin?.let { add("Referer: $it/") }
                add("User-Agent: $DESKTOP_SNIFFER_UA")
            }.toTypedArray()

            val rawJson = withTimeoutOrNull(timeoutMs + 2_500L) {
                withContext(Dispatchers.IO) {
                    runCatching {
                        NativePlayerBridge.ensureLoaded()
                        NativePlayerBridge.sniffMediaUrl(embedUrl, headerLines, timeoutMs)
                    }.onFailure { error ->
                        if (error is CancellationException) throw error
                        log.w(error) { "Windows WebView2 sniffer failed for ${VortexAdShield.hostOf(embedUrl)}" }
                    }.getOrNull()
                }
            }?.trim().orEmpty()

            if (rawJson.isEmpty()) return@withPermit null
            parseSnifferResultJson(embedUrl, rawJson)
        }
    }

    internal fun parseSnifferResultJson(embedUrl: String, rawJson: String): VortexExtractedMedia? {
        val root = runCatching { json.parseToJsonElement(rawJson) as? JsonObject }.getOrNull() ?: return null
        val url = (root["url"] as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val streamType = (root["streamType"] as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
            ?: VortexMediaExtractor.inferStreamType(url)
        val headersObj = root["headers"] as? JsonObject
        val headers = headersObj?.entries?.mapNotNull { (key, value) ->
            val v = (value as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() } ?: return@mapNotNull null
            key to v
        }?.toMap().orEmpty()

        return VortexExtractedMedia(
            url = url,
            headers = headers,
            subtitles = emptyList(),
            streamType = streamType,
            embedUrl = embedUrl,
        )
    }
}
