package com.nuvio.app.features.streams

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.nuvio.app.core.build.AppFeaturePolicy
import com.nuvio.app.features.addons.AddonManifest
import com.nuvio.app.features.addons.AddonRepository
import com.nuvio.app.features.addons.AddonResource
import com.nuvio.app.features.addons.ManagedAddon
import com.nuvio.app.features.addons.PenguPlaySource
import com.nuvio.app.features.addons.supportsResource
import com.nuvio.app.features.details.MetaDetailsRepository
import com.nuvio.app.features.downloads.DownloadsRepository
import com.nuvio.app.features.plugins.PluginRepository
import com.nuvio.app.features.plugins.PluginsUiState
import com.nuvio.app.features.servers.ServerRepository
import com.nuvio.app.features.servers.ServerStreams
import com.nuvio.app.features.usenet.UsenetRepository
import com.nuvio.app.features.usenet.UsenetStreamSource
import com.nuvio.app.features.vortex.AnilumosAnimeBackend
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.withTimeoutOrNull

internal fun AddonManifest.supportsStream(type: String, videoId: String): Boolean =
    supportsResource("stream", type, videoId)

internal fun isPenguPlayManifestUrl(url: String): Boolean {
    val host = url.substringAfter("://").substringBefore('/').substringBefore('?').lowercase()
    return host == PenguPlaySource.HOST || host.endsWith(".${PenguPlaySource.HOST}")
}

internal fun ManagedAddon.effectiveStreamManifest(): AddonManifest? {
    manifest?.let { return it }
    if (!enabled || !isPenguPlayManifestUrl(manifestUrl)) return null
    return AddonManifest(
        id = PenguPlaySource.ADDON_ID,
        name = displayTitle.ifBlank { PenguPlaySource.NAME },
        description = "",
        version = "1.0.0",
        resources = listOf(
            AddonResource(
                name = "stream",
                types = listOf("movie", "series"),
                idPrefixes = listOf("tt"),
            ),
        ),
        types = listOf("movie", "series"),
        idPrefixes = listOf("tt"),
        transportUrl = manifestUrl,
    )
}

internal fun List<ManagedAddon>.streamAddonsSignature(): String =
    filter { it.enabled }.joinToString("|") { "${it.manifestUrl}:${it.effectiveStreamManifest() != null}" }

internal suspend fun resolveCompatibleAddonStreamTargets(
    addons: List<ManagedAddon>,
    type: String,
    videoId: String,
    parentMetaId: String?,
    season: Int?,
    episode: Int?,
): List<InstalledStreamAddonTarget> {
    if (addons.isEmpty()) return emptyList()
    var cachedImdbMapping: Pair<String, String>? = null
    var imdbLookupDone = false

    suspend fun resolveImdbFallback(): Pair<String, String>? {
        if (imdbLookupDone) return cachedImdbMapping
        imdbLookupDone = true
        val metaType = parentMetaId?.let {
            if (type.equals("series", true) || type.equals("tv", true) || type.equals("anime", true)) "series" else "movie"
        } ?: type
        val meta = parentMetaId?.let { MetaDetailsRepository.peek(metaType, it) ?: MetaDetailsRepository.peek(type, it) }
            ?: if (parentMetaId != null) {
                try {
                    withTimeoutOrNull(2_500L) { MetaDetailsRepository.fetch(metaType, parentMetaId) }
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Throwable) {
                    null
                }
            } else {
                null
            }
        val matchedVideo = meta?.videos?.firstOrNull { v ->
            v.id == videoId || (season != null && episode != null && v.season == season && v.episode == episode)
        }
        val directVideoImdb = matchedVideo?.imdbId?.takeIf { it.startsWith("tt") }
        if (directVideoImdb != null) {
            val s = matchedVideo.imdbSeason ?: season ?: 1
            val e = matchedVideo.imdbEpisode ?: episode ?: 1
            val mappedType = if (meta?.type == "movie" && season == null) "movie" else "series"
            val mappedId = if (mappedType == "series") "$directVideoImdb:$s:$e" else directVideoImdb
            cachedImdbMapping = mappedType to mappedId
            return cachedImdbMapping
        }

        val anilistTarget = AnilumosAnimeBackend.parseAnilistTarget(videoId, parentMetaId, episode)
        if (anilistTarget != null) {
            val epRef = try {
                withTimeoutOrNull(3_500L) {
                    AnilumosAnimeBackend.introDbEpisodeRef(anilistTarget.anilistId, anilistTarget.episode)
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Throwable) {
                null
            }
            if (epRef != null) {
                val mappedType = if (meta?.type == "movie" && season == null && episode == null) "movie" else "series"
                val mappedId = if (mappedType == "series") "${epRef.imdbId}:${epRef.season}:${epRef.episode}" else epRef.imdbId
                cachedImdbMapping = mappedType to mappedId
                return cachedImdbMapping
            }
        }

        val parentImdb = listOfNotNull(meta?.imdbId, parentMetaId)
            .map { it.substringBefore(':') }
            .firstOrNull { it.startsWith("tt") }
        if (parentImdb != null) {
            val isSeries = type.equals("series", true) || type.equals("tv", true) ||
                (season != null && episode != null)
            val mappedType = if (isSeries) "series" else "movie"
            val mappedId = if (isSeries && season != null && episode != null) {
                "$parentImdb:$season:$episode"
            } else {
                parentImdb
            }
            cachedImdbMapping = mappedType to mappedId
        }
        return cachedImdbMapping
    }

    val targets = mutableListOf<InstalledStreamAddonTarget>()
    for (addon in addons) {
        val manifest = addon.effectiveStreamManifest() ?: continue
        if (manifest.supportsStream(type, videoId)) {
            targets += InstalledStreamAddonTarget(
                addonName = addon.displayTitle.ifBlank { manifest.name },
                addonId = addon.streamAddonInstanceId(manifest.id),
                manifest = manifest,
                manifestUrl = addon.manifestUrl,
                streamType = type,
                streamVideoId = videoId,
            )
            continue
        }
        if (videoId.startsWith("anilist:", ignoreCase = true) ||
            videoId.startsWith("tmdb:", ignoreCase = true) ||
            type.equals("anime", ignoreCase = true)
        ) {
            val fallback = resolveImdbFallback()
            if (fallback != null && manifest.supportsStream(fallback.first, fallback.second)) {
                targets += InstalledStreamAddonTarget(
                    addonName = addon.displayTitle.ifBlank { manifest.name },
                    addonId = addon.streamAddonInstanceId(manifest.id),
                    manifest = manifest,
                    manifestUrl = addon.manifestUrl,
                    streamType = fallback.first,
                    streamVideoId = fallback.second,
                )
            }
        }
    }
    return targets
}

internal fun hasCompatiblePlaybackSource(
    addons: List<ManagedAddon>,
    plugins: PluginsUiState,
    type: String,
    videoId: String,
): Boolean = addons.any { it.enabled && it.effectiveStreamManifest()?.supportsStream(type, videoId) == true } ||
    (plugins.pluginsEnabled && plugins.scrapers.any { it.enabled && it.supportsType(type) })

internal class PlaybackAvailability(
    private val addons: List<ManagedAddon>,
    private val plugins: PluginsUiState,
) {
    fun canStream(type: String, videoId: String): Boolean =
        hasCompatiblePlaybackSource(addons, plugins, type, videoId) ||
            MetaDetailsRepository.findEmbeddedStreams(videoId).isNotEmpty() ||
            ServerStreams.canServe(type, videoId) ||
            // Built-in sources are searched on play, so a title can play even with no addon installed.
            UsenetStreamSource.create(type, videoId, season = null, episode = null) != null

    fun canPlay(
        type: String,
        videoId: String,
        parentMetaId: String,
        seasonNumber: Int? = null,
        episodeNumber: Int? = null,
    ): Boolean = canStream(type, videoId) || DownloadsRepository.findPlayableDownload(
        parentMetaId = parentMetaId,
        seasonNumber = seasonNumber,
        episodeNumber = episodeNumber,
        videoId = videoId,
    ) != null

    companion object {
        fun current(): PlaybackAvailability = PlaybackAvailability(
            addons = AddonRepository.uiState.value.addons,
            plugins = if (AppFeaturePolicy.pluginsEnabled) {
                PluginRepository.uiState.value
            } else {
                PluginsUiState(pluginsEnabled = false)
            },
        )
    }
}

@Composable
internal fun rememberPlaybackAvailability(): PlaybackAvailability {
    val addons by remember {
        AddonRepository.initialize()
        AddonRepository.uiState
    }.collectAsStateWithLifecycle()
    val plugins = if (AppFeaturePolicy.pluginsEnabled) {
        val state by remember {
            PluginRepository.initialize()
            PluginRepository.uiState
        }.collectAsStateWithLifecycle()
        state
    } else {
        PluginsUiState(pluginsEnabled = false)
    }
    val downloads by remember {
        DownloadsRepository.ensureLoaded()
        DownloadsRepository.uiState
    }.collectAsStateWithLifecycle()
    val servers by remember {
        ServerRepository.ensureLoaded()
        ServerRepository.uiState
    }.collectAsStateWithLifecycle()
    val usenet by remember {
        UsenetRepository.ensureLoaded()
        UsenetRepository.uiState
    }.collectAsStateWithLifecycle()
    return remember(addons, plugins, downloads, servers.revision, usenet.sources.ready) {
        PlaybackAvailability(addons.addons, plugins)
    }
}
