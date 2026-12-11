package com.nuvio.app.features.vortex

import com.nuvio.app.features.addons.httpGetText
import com.nuvio.app.features.details.MetaDetailsRepository
import com.nuvio.app.features.tmdb.TmdbService
import com.nuvio.app.features.tmdb.TmdbSettingsRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull

/**
 * The Vortex embed servers (1-7). Each server can be directly extracted via HTTP or
 * WebView sniffing, or opened inside an interactive WebView embed fallback.
 */
enum class VortexServer(
    val displayName: String,
    val recommendedForAnime: Boolean = false,
    /** Fastest way to get a playable URL out of this server (see [VortexFetchStrategy]). */
    val fetchStrategy: VortexFetchStrategy,
) {
    // Next.js shell, media is requested from client JS. Shown as "Server 2" (second choice).
    SERVER1("Vortex Server 2", fetchStrategy = VortexFetchStrategy.WEBVIEW_FIRST),
    // Proxy iframe whose master playlist can be read straight from HTML. Shown as "Server 1":
    // it resolves fastest, so it is tried first.
    SERVER2("Vortex Server 1", recommendedForAnime = true, fetchStrategy = VortexFetchStrategy.HTTP_FIRST),
    // Server list comes from a JS fetch, the player picks a host at runtime.
    SERVER3("Vortex Server 3", fetchStrategy = VortexFetchStrategy.WEBVIEW_FIRST),
    // Iframe src is set by JS after an ad check; slow and heavy.
    SERVER4("Vortex Server 4", fetchStrategy = VortexFetchStrategy.WEBVIEW_ONLY),
    // Cloudflare challenge rejects plain HTTP (403); only a real browser passes it.
    SERVER5("Vortex Server 5", fetchStrategy = VortexFetchStrategy.WEBVIEW_ONLY),
    // Vite SPA shell (~1 KB HTML), everything is client-side.
    SERVER6("Vortex Server 6", fetchStrategy = VortexFetchStrategy.WEBVIEW_FIRST),
    // Large obfuscated SPA bundle, media appears only after JS runs.
    SERVER7("Vortex Server 7", fetchStrategy = VortexFetchStrategy.WEBVIEW_FIRST),
    ;

    fun embedUrl(target: VortexEmbedTarget): String {
        val id = target.tmdbId
        val s = target.season
        val e = target.episode
        val tv = target.isSeries
        return when (this) {
            SERVER1 -> if (tv) "https://nxsha.space/embed/tv/$id/$s/$e" else "https://nxsha.space/embed/movie/$id"
            SERVER2 -> if (tv) "https://rozgarlelo.modiplay.xyz/embed/tmdb/tv?id=$id&s=$s&e=$e" else "https://rozgarlelo.modiplay.xyz/embed/tmdb/movie?id=$id"
            SERVER3 -> if (tv) "https://primesrc.me/embed/tv?tmdb=$id&season=$s&episode=$e" else "https://primesrc.me/embed/movie?tmdb=$id"
            SERVER4 -> if (tv) "https://ythd.org/embed/$id/$s-$e" else "https://ythd.org/embed/$id"
            SERVER5 -> if (tv) "https://vixsrc.to/embed/tv/$id/$s/$e" else "https://vixsrc.to/embed/movie/$id"
            SERVER6 -> if (tv) "https://vidcore.io/embed/tv/$id/$s/$e" else "https://vidcore.io/embed/movie/$id"
            SERVER7 -> if (tv) "https://vidrock.net/embed/tv/$id/$s/$e" else "https://vidrock.net/embed/movie/$id"
        }
    }

    val host: String
        get() = VortexAdShield.hostOf(embedUrl(VortexEmbedTarget(tmdbId = 1, isSeries = false))).orEmpty()
}

/**
 * How a server's playable URL is fetched fastest, based on what each embed page returns to a
 * plain HTTP request.
 */
enum class VortexFetchStrategy {
    /** HTML already contains (or proxies to) the playlist: plain HTTP wins, WebView is a backup. */
    HTTP_FIRST,

    /** Page is a JS app: start the WebView sniffer immediately, a cheap HTTP try runs alongside. */
    WEBVIEW_FIRST,

    /** Plain HTTP never works (bot challenge / JS-only); skip it and use the WebView only. */
    WEBVIEW_ONLY,
    ;

    val triesHttp: Boolean get() = this != WEBVIEW_ONLY

    /** Delay before the WebView sniffer starts, giving HTTP a head start only when it usually wins. */
    val snifferHeadStartMs: Long get() = if (this == HTTP_FIRST) 350L else 0L
}

/** What an embed server should play: a movie, or one episode of a series. */
data class VortexEmbedTarget(
    val tmdbId: Int,
    val isSeries: Boolean,
    val season: Int = 1,
    val episode: Int = 1,
)

/** One server choice inside the embed player. */
data class VortexEmbedSource(
    val server: VortexServer,
    val url: String,
)

object VortexServers {
    private val json = Json { ignoreUnknownKeys = true }
    private val serverHosts: Set<String> by lazy { VortexServer.entries.map { it.host }.toSet() }
    private val imdbToTmdbMutex = Mutex()
    private val imdbToTmdbCache = LinkedHashMap<String, Int>()

    // Embed URL -> what it plays, so the player can offer every server for the same title.
    private val targetsByUrl = MutableStateFlow<Map<String, VortexEmbedTarget>>(emptyMap())

    /** True when [url] points at one of the Vortex embed servers (not a direct media file). */
    fun isEmbedUrl(url: String?): Boolean {
        val host = url?.let(VortexAdShield::hostOf) ?: return false
        if (!url.substringBefore('?').contains("/embed/")) return false
        return serverHosts.any { serverHost -> host == serverHost || host.endsWith(".$serverHost") }
    }

    fun serverFor(url: String): VortexServer? {
        val host = VortexAdShield.hostOf(url) ?: return null
        return VortexServer.entries.firstOrNull { host == it.host || host.endsWith(".${it.host}") }
    }

    /**
     * The active movie and series servers offered by Vortex on Android.
     */
    val priorityOrder: List<VortexServer> = listOf(
        VortexServer.SERVER2,
        VortexServer.SERVER1,
    )

    // Series id -> server that last played an episode, so the next episode tries it first.
    private val stickyServerBySeries = MutableStateFlow<Map<Int, VortexServer>>(emptyMap())

    /** Server that last worked for this series (null for movies or when nothing played yet). */
    fun stickyServerFor(target: VortexEmbedTarget?): VortexServer? =
        target?.takeIf { it.isSeries }?.let { stickyServerBySeries.value[it.tmdbId] }

    /** Remembers [server] as the one to continue this series with. */
    fun rememberSticky(target: VortexEmbedTarget, server: VortexServer) {
        if (!target.isSeries || server !in priorityOrder) return
        stickyServerBySeries.update { it + (target.tmdbId to server) }
    }

    /** Servers tried first and given a head start over the rest. */
    private val topTierServers: Set<VortexServer> = setOf(VortexServer.SERVER1, VortexServer.SERVER2)

    /** Server the viewer chose by hand in this session; automatic fallbacks never change it. */
    var userPickedServer: VortexServer? = null

    /** Server the player opens first: the viewer's own pick, otherwise the one that has been fastest. */
    val preferredServer: VortexServer
        get() = userPickedServer?.takeIf { it in priorityOrder } ?: VortexMediaExtractor.fastestOf(priorityOrder)

    /** Servers that get the head start: Servers 1 and 2, plus the viewer's own pick. */
    fun topTier(preferred: VortexServer = preferredServer): Set<VortexServer> = topTierServers + preferred

    /** [sources] sorted by [priorityOrder], with [preferred] first. */
    fun inPriorityOrder(
        sources: List<VortexEmbedSource>,
        preferred: VortexServer = preferredServer,
    ): List<VortexEmbedSource> = sources.sortedBy { source ->
        if (source.server == preferred) -1 else priorityOrder.indexOf(source.server)
    }

    fun preferredSource(target: VortexEmbedTarget): VortexEmbedSource =
        sourcesFor(target).first { it.server == preferredServer }

    fun sourcesFor(target: VortexEmbedTarget): List<VortexEmbedSource> =
        priorityOrder.map { server ->
            val url = server.embedUrl(target)
            remember(url, target)
            VortexEmbedSource(server = server, url = url)
        }

    fun sourcesForUrl(url: String): List<VortexEmbedSource> {
        val target = targetsByUrl.value[url] ?: parseTarget(url)
        if (target != null) return sourcesFor(target)
        val server = serverFor(url) ?: VortexServer.SERVER1
        return listOf(VortexEmbedSource(server = server, url = url))
    }

    /**
     * Embed target for a play request. Uses a `tmdb:` id from the video or its parent title,
     * peeks [MetaDetailsRepository] for `tmdbId`, tries [TmdbService] when a TMDB API key is
     * configured, and falls back to Cinemeta (`moviedb_id`) when the TMDB key is blank.
     */
    suspend fun resolveTarget(
        videoId: String,
        parentMetaId: String?,
        type: String,
        season: Int?,
        episode: Int?,
    ): VortexEmbedTarget? {
        val isSeries = type.equals("series", true) || type.equals("tv", true)
        targetFromVideoId(videoId, type)?.let { direct ->
            return if (isSeries && season != null && episode != null) direct.copy(season = season, episode = episode) else direct
        }
        val metaType = if (isSeries) "series" else "movie"
        val tmdbId = listOfNotNull(parentMetaId, videoId).firstNotNullOfOrNull { id ->
            when {
                id.startsWith("tmdb:") -> id.removePrefix("tmdb:").substringBefore(':').toIntOrNull()
                id.startsWith("tt") -> resolveImdbToTmdbId(id.substringBefore(':'), metaType)
                else -> null
            }
        } ?: return null
        val parts = videoId.split(':')
        return VortexEmbedTarget(
            tmdbId = tmdbId,
            isSeries = isSeries,
            season = season ?: parts.getOrNull(parts.size - 2)?.toIntOrNull() ?: 1,
            episode = episode ?: parts.lastOrNull()?.toIntOrNull() ?: 1,
        )
    }

    private suspend fun resolveImdbToTmdbId(imdbId: String, metaType: String): Int? {
        MetaDetailsRepository.peek(metaType, imdbId)?.tmdbId?.takeIf { it > 0 }?.let { return it }
        val cacheKey = "$metaType:$imdbId"
        imdbToTmdbMutex.withLock {
            imdbToTmdbCache[cacheKey]?.let { return it }
        }
        if (TmdbSettingsRepository.effectiveApiKey().isNotBlank()) {
            val fromTmdb = runCatching {
                TmdbService.ensureTmdbId(imdbId, metaType)?.toIntOrNull()?.takeIf { it > 0 }
            }.onFailure { if (it is CancellationException) throw it }.getOrNull()
            if (fromTmdb != null) {
                cacheImdbToTmdb(cacheKey, fromTmdb)
                return fromTmdb
            }
        }
        val fromCinemeta = runCatching {
            val payload = httpGetText("https://v3-cinemeta.strem.io/meta/$metaType/$imdbId.json")
            val root = json.parseToJsonElement(payload) as? JsonObject
            val meta = root?.get("meta") as? JsonObject
            val raw = meta?.get("moviedb_id") as? JsonPrimitive
            (raw?.intOrNull ?: raw?.contentOrNull?.toIntOrNull())?.takeIf { it > 0 }
        }.onFailure { if (it is CancellationException) throw it }.getOrNull()
        if (fromCinemeta != null) {
            cacheImdbToTmdb(cacheKey, fromCinemeta)
        }
        return fromCinemeta
    }

    private suspend fun cacheImdbToTmdb(key: String, tmdbId: Int) {
        imdbToTmdbMutex.withLock {
            if (imdbToTmdbCache.size >= 128) {
                imdbToTmdbCache.entries.firstOrNull()?.key?.let(imdbToTmdbCache::remove)
            }
            imdbToTmdbCache[key] = tmdbId
        }
    }

    /** What [url] plays, when it is a Vortex embed URL this app built or can parse. */
    fun targetForUrl(url: String): VortexEmbedTarget? = targetsByUrl.value[url] ?: parseTarget(url)

    /** Reads `tmdb:123`, `tmdb:123:1:2`, `movie:123` or a bare id into an embed target. */
    fun targetFromVideoId(videoId: String, type: String): VortexEmbedTarget? {
        val parts = videoId.removePrefix("tmdb:").removePrefix("movie:").removePrefix("series:").split(':')
        val tmdbId = parts.firstOrNull()?.trim()?.toIntOrNull() ?: return null
        val isSeries = type.equals("series", true) || type.equals("tv", true)
        return VortexEmbedTarget(
            tmdbId = tmdbId,
            isSeries = isSeries,
            season = parts.getOrNull(1)?.toIntOrNull() ?: 1,
            episode = parts.getOrNull(2)?.toIntOrNull() ?: 1,
        )
    }

    private fun remember(url: String, target: VortexEmbedTarget) {
        targetsByUrl.update { current ->
            val base = if (current.size > 500) emptyMap() else current
            base + (url to target)
        }
    }

    /** Best-effort reverse of [VortexServer.embedUrl] across all supported server URL patterns. */
    private fun parseTarget(url: String): VortexEmbedTarget? {
        val cleanUrl = url.substringBefore('#')
        val path = cleanUrl.substringAfter("://").substringAfter('/').substringBefore('?')
        val query = cleanUrl.substringAfter('?', "")
        val segments = path.split('/').filter(String::isNotBlank)

        val tvIndex = segments.indexOf("tv")
        if (tvIndex >= 0 && segments.size >= tvIndex + 4) {
            val id = segments[tvIndex + 1].toIntOrNull() ?: return null
            val s = segments[tvIndex + 2].toIntOrNull() ?: return null
            val e = segments[tvIndex + 3].toIntOrNull() ?: return null
            return VortexEmbedTarget(id, isSeries = true, season = s, episode = e)
        }
        val movieIndex = segments.indexOf("movie")
        if (movieIndex >= 0 && segments.size >= movieIndex + 2) {
            val id = segments[movieIndex + 1].toIntOrNull() ?: return null
            return VortexEmbedTarget(id, isSeries = false)
        }

        val params = query.split('&')
            .mapNotNull { pair ->
                val eq = pair.indexOf('=')
                if (eq <= 0) null else pair.substring(0, eq).lowercase() to pair.substring(eq + 1)
            }
            .toMap()
        val queryId = (params["tmdb"] ?: params["id"])?.toIntOrNull()
        if (queryId != null) {
            val isTv = "tv" in segments || params.containsKey("s") || params.containsKey("season")
            val s = (params["s"] ?: params["season"])?.toIntOrNull() ?: 1
            val e = (params["e"] ?: params["episode"])?.toIntOrNull() ?: 1
            return VortexEmbedTarget(queryId, isSeries = isTv, season = s, episode = e)
        }

        val embedIndex = segments.indexOf("embed")
        if (embedIndex >= 0 && segments.size >= embedIndex + 2) {
            val id = segments[embedIndex + 1].toIntOrNull() ?: return null
            val epPart = segments.getOrNull(embedIndex + 2)
            if (epPart != null && '-' in epPart) {
                val s = epPart.substringBefore('-').toIntOrNull() ?: 1
                val e = epPart.substringAfter('-').toIntOrNull() ?: 1
                return VortexEmbedTarget(id, isSeries = true, season = s, episode = e)
            }
            return VortexEmbedTarget(id, isSeries = false)
        }

        return null
    }
}
