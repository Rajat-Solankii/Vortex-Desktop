package com.nuvio.app.features.addons

import com.nuvio.app.features.vortex.AnilumosAnimeBackend
import com.nuvio.app.features.vortex.VortexExtractedMedia
import com.nuvio.app.features.vortex.VortexBuiltinAddon
import com.nuvio.app.features.vortex.VortexMediaExtractor
import com.nuvio.app.features.vortex.VortexServer
import com.nuvio.app.features.vortex.VortexServers
import com.nuvio.app.features.streams.StreamItem
import io.ktor.http.Url
import io.ktor.http.decodeURLPart
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.last
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject

internal const val VORTEX_PLAYBACK = "https://vortex-streams.invalid/manifest.json"

internal object VortexPlaybackAddon {
    private const val base = "https://vortex-streams.invalid/"
    private const val manifest =
        """{"id":"local.vortex.streams","version":"1.0.0","name":"Vortex Servers","description":"Vortex native playback sources","resources":["stream"],"types":["movie","series","anime"],"idPrefixes":["tt","tmdb:","anilist:"]}"""

    suspend fun response(url: String): String? {
        if (!url.startsWith(base)) return null
        if (url == VORTEX_PLAYBACK) return manifest
        val parts = url.removePrefix(base).removeSuffix(".json").split('/')
        require(parts.size == 3 && parts[0] == "stream") { "Invalid Vortex playback request" }
        return streamUpdates(parts[1], parts[2].decodeURLPart()).last().payload
    }

    data class StreamUpdate(val payload: String, val isLoading: Boolean)

    // In the player, expose the same server choices Android does and let playback resolve them.
    suspend fun playerSources(type: String, videoId: String, season: Int?, episode: Int?): List<StreamItem> {
        val known = VortexBuiltinAddon.instantStreamsFor(type, videoId, null, season, episode)
        if (known.isNotEmpty()) return known
        val target = attempt(8_000L) { VortexServers.resolveTarget(videoId, null, type, season, episode) }
            ?: return emptyList()
        val titleId = "tmdb:${target.tmdbId}"
        val resolvedVideoId = if (target.isSeries) "$titleId:${target.season}:${target.episode}" else titleId
        return VortexBuiltinAddon.instantStreamsFor(
            type = type,
            videoId = resolvedVideoId,
            parentMetaId = null,
            season = target.season,
            episode = target.episode,
        )
    }

    /**
     * Resolves Movie/Series or Anime servers concurrently and emits
     * incremental [StreamUpdate] payloads in priority order without stalling on slow servers.
     */
    fun streamUpdates(type: String, videoId: String): Flow<StreamUpdate> = flow {
        val anilistTarget = AnilumosAnimeBackend.parseAnilistTarget(videoId = videoId)
        if (anilistTarget != null) {
            val animeStreams = AnilumosAnimeBackend.instantStreamsFor(
                anilistId = anilistTarget.anilistId,
                episode = anilistTarget.episode,
            )
            coroutineScope {
                val results = Channel<Pair<Int, JsonObject?>>(animeStreams.size)
                animeStreams.forEachIndexed { index, item ->
                    launch {
                        val descriptorUrl = item.url ?: return@launch results.send(index to null)
                        val extracted = attempt(12_000L) {
                            AnilumosAnimeBackend.extractUrl(descriptorUrl)
                        }
                        val obj = extracted?.let { media ->
                            toStreamJson(
                                name = item.name ?: media.displayNameOverride ?: "Vortex Anime Server ${index + 1}",
                                media = media,
                                bingeGroup = item.behaviorHints.bingeGroup ?: "vortex-anime-${index + 1}",
                            )
                        }
                        results.send(index to obj)
                    }
                }

                val available = mutableMapOf<Int, JsonObject>()
                repeat(animeStreams.size) { received ->
                    val (idx, result) = results.receive()
                    if (result != null) available[idx] = result
                    val isLoading = received < animeStreams.size - 1
                    if (result != null || !isLoading) {
                        val payload = buildJsonObject {
                            put("streams", JsonArray(animeStreams.indices.mapNotNull(available::get)))
                        }.toString()
                        emit(StreamUpdate(payload, isLoading))
                    }
                }
            }
            return@flow
        }

        val movieTarget = attempt(8_000L) {
            VortexServers.resolveTarget(
                videoId = videoId,
                parentMetaId = null,
                type = type,
                season = null,
                episode = null,
            )
        }
        val servers = if (movieTarget != null) VortexServers.priorityOrder else emptyList()
        if (servers.isEmpty()) {
            emit(StreamUpdate("""{"streams":[]}""", isLoading = false))
            return@flow
        }

        coroutineScope {
            val results = Channel<Pair<VortexServer, JsonObject?>>(servers.size)
            for (server in servers) {
                launch {
                    val embedUrl = server.embedUrl(requireNotNull(movieTarget))
                    val extracted = attempt(12_000L) {
                        VortexMediaExtractor.extract(embedUrl)
                    }
                    val obj = extracted?.let { media ->
                        toStreamJson(
                            name = server.displayName,
                            media = media,
                            bingeGroup = "vortex-${server.name.lowercase()}",
                        )
                    }
                    results.send(server to obj)
                }
            }

            val available = mutableMapOf<VortexServer, JsonObject>()
            repeat(servers.size) { index ->
                val (server, result) = results.receive()
                if (result != null) available[server] = result
                val isLoading = index < servers.size - 1
                if (result != null || !isLoading) {
                    val payload = buildJsonObject {
                        put("streams", JsonArray(servers.mapNotNull(available::get)))
                    }.toString()
                    emit(StreamUpdate(payload, isLoading))
                }
            }
        }
    }

    private fun toStreamJson(
        name: String,
        media: VortexExtractedMedia,
        bingeGroup: String,
    ): JsonObject? {
        val url = httpsUrl(media.url) ?: return null
        return buildJsonObject {
            put("name", name)
            put("url", url)
            media.streamType?.let { put("type", it) }
            if (media.subtitles.isNotEmpty()) {
                putJsonArray("subtitles") {
                    for (subtitle in media.subtitles) {
                        val subtitleUrl = httpsUrl(subtitle.url) ?: continue
                        addJsonObject {
                            put("url", subtitleUrl)
                            put("lang", subtitle.language)
                            subtitle.name?.let { put("label", it) }
                        }
                    }
                }
            }
            putJsonObject("behaviorHints") {
                put("bingeGroup", bingeGroup)
                put("notWebReady", true)
                if (media.headers.isNotEmpty()) {
                    putJsonObject("proxyHeaders") {
                        putJsonObject("request") {
                            media.headers.forEach { (key, value) -> put(key, value) }
                        }
                    }
                }
            }
        }
    }

    private suspend fun <T> attempt(timeout: Long, block: suspend () -> T?): T? = try {
        withTimeoutOrNull(timeout) { block() }
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: Exception) {
        null
    }

    private fun httpsUrl(value: String): String? {
        val text = value.replace("\\/", "/").replace("&amp;", "&").trim()
        if (!text.startsWith("https://") || text.any { it.isWhitespace() || it.isISOControl() }) return null
        val url = runCatching { Url(text) }.getOrNull() ?: return null
        return text.takeIf { url.port == 443 && url.user == null && url.password == null && url.host.contains('.') }
    }
}
