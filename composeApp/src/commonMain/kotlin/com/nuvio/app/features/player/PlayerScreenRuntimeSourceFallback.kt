package com.nuvio.app.features.player

import co.touchlab.kermit.Logger
import com.nuvio.app.features.addons.AddonRepository
import com.nuvio.app.features.addons.PenguPlaySource
import com.nuvio.app.features.addons.httpRequestRaw
import com.nuvio.app.features.addons.enabledAddons
import com.nuvio.app.features.debrid.DebridSettingsRepository
import com.nuvio.app.features.debrid.DirectDebridPlayableResult
import com.nuvio.app.features.debrid.DirectDebridPlaybackResolver
import com.nuvio.app.features.streams.StreamAutoPlaySelector
import com.nuvio.app.core.ui.NuvioToastController
import com.nuvio.app.features.streams.StreamItem
import com.nuvio.app.features.streams.StreamsUiState
import com.nuvio.app.isDesktop
import com.nuvio.app.features.usenet.UsenetPlayback
import com.nuvio.app.features.vortex.AnilumosAnimeBackend
import com.nuvio.app.features.vortex.VortexBuiltinAddon
import com.nuvio.app.features.vortex.VortexEmbedTarget
import com.nuvio.app.features.vortex.VortexExtractedMedia
import com.nuvio.app.features.vortex.VortexMediaExtractor
import com.nuvio.app.features.vortex.VortexServer
import com.nuvio.app.features.vortex.VortexServers
import com.nuvio.app.features.vortex.raceInPriorityOrder
import com.nuvio.app.isIos
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import nuvio.composeapp.generated.resources.Res
import nuvio.composeapp.generated.resources.player_error_stream_interrupted_fallback
import org.jetbrains.compose.resources.getString

private const val SOURCE_FALLBACK_POLL_COUNT = 30
private const val SOURCE_FALLBACK_POLL_INTERVAL_MS = 500L

private val log = Logger.withTag("PlayerSourceFallback")

internal fun PlayerScreenRuntime.preservePlaybackPositionForSourceSwitch(): Long {
    val positionMs = if (initialLoadCompleted && playbackSnapshot.positionMs > 0L) {
        playbackSnapshot.positionMs.coerceAtLeast(0L)
    } else {
        activeInitialPositionMs.coerceAtLeast(0L)
    }
    activeInitialPositionMs = positionMs
    if (initialLoadCompleted && positionMs > 0L) {
        activeInitialProgressFraction = null
    }
    return positionMs
}

/**
 * Plays [stream] at [url] in place of the current source. Before playback has started the
 * pending resume position is kept, otherwise playback continues from the current position.
 */
internal fun PlayerScreenRuntime.playReplacementSource(stream: StreamItem, url: String, videoId: String) {
    if (playerSettingsUiState.streamReuseLastLinkEnabled) {
        saveDirectStreamForReuse(stream, url, videoId, activeSeasonNumber, activeEpisodeNumber)
    }
    if (activeSourceUrl == autoSelectedSourceUrl) autoSelectedSourceUrl = url
    preservePlaybackPositionForSourceSwitch()
    flushWatchProgress()
    stopActiveP2pStream()
    // A newer engine session has already replaced it; otherwise the source it played is left.
    UsenetPlayback.release(activeSourceUrl)
    clearWebEmbedFallback()
    isExtractingStream = false
    extractionServerLabel = null
    activeVortexEmbedUrl = stream.externalUrl?.takeIf { VortexMediaExtractor.isResolvableUrl(it) }
        ?: stream.playableDirectUrl?.takeIf { VortexMediaExtractor.isResolvableUrl(it) }
    externalSubtitles = stream.externalSubtitles
    activeSourceUrl = url
    activeSourceAudioUrl = null
    activeSourceHeaders = sanitizePlaybackHeaders(stream.behaviorHints.proxyHeaders?.request)
    activeSourceResponseHeaders = sanitizePlaybackResponseHeaders(stream.behaviorHints.proxyHeaders?.response)
    activeStreamType = stream.streamType
    activeSourceIdentityKey = stream.playerSourceIdentityKey() ?: activeSourceIdentityKey
    activeSourceFilename = stream.behaviorHints.filename
    activeStreamTitle = stream.streamLabel
    activeStreamSubtitle = stream.streamSubtitle
    activeStreamFilename = streamPlaybackFilename(stream, url)
    activeProviderName = stream.addonName
    activeProviderAddonId = stream.addonId
    activeStream = stream
    currentStreamBingeGroup = stream.behaviorHints.bingeGroup
    activeSubtitleExtras = SubtitleRequestExtras.from(stream.behaviorHints, url)
    currentStreamFilename = stream.behaviorHints.filename
    currentStreamInfoHash = stream.infoHash
    showSourcesPanel = false
    controlsVisible = true
}

/** Shows [message] as the playback error unless the next matching source is tried instead. */
internal fun PlayerScreenRuntime.showErrorUnlessSourceFallback(message: String?) {
    if (tryNextUsenetReleaseAfterError(message)) return
    if (tryFallbackToNextSourceAfterError(message)) return
    errorMessage = message
    controlsVisible = !playerControlsLocked
}

/**
 * When the engine gave up on the Usenet release playing now, plays the next release of its
 * automatic Usenet fallback, from the current position. It applies to releases the user picked
 * too, and only while Automatic Usenet fallback is on.
 *
 * Returns `true` when a fallback was started and the error must not be shown yet.
 */
internal fun PlayerScreenRuntime.tryNextUsenetReleaseAfterError(message: String?): Boolean {
    if (usenetFallbackJob?.isActive == true) return true
    val failedUrl = activeSourceUrl
    if (!UsenetPlayback.failedForGood(failedUrl)) return false
    val session = usenetFallbackSession?.takeIf { it.ownsPlayback(failedUrl) }
        ?: UsenetPlayback.takeFallback(failedUrl)?.also { usenetFallbackSession = it }
        ?: return false
    if (!session.canFallbackFrom(failedUrl)) return false
    val videoId = activeVideoId ?: return false
    val season = activeSeasonNumber
    val episode = activeEpisodeNumber
    session.playbackFailed()
    errorMessage = null

    usenetFallbackJob = scope.launch {
        val next = session.resolveNext { candidate, attempt ->
            NuvioToastController.show(UsenetPlayback.nextReleaseMessage(attempt, session.lastFailureReason))
            UsenetPlayback.prepare(candidate, season, episode)
        }
        // The user switched source or left meanwhile; that choice wins.
        if (activeSourceUrl != failedUrl || usenetFallbackSession !== session) return@launch
        val url = next?.playableDirectUrl
        if (next == null || url.isNullOrBlank()) {
            errorMessage = UsenetPlayback.exhaustedMessage(session, otherwise = message)
            controlsVisible = !playerControlsLocked
            return@launch
        }
        log.i { "Usenet release failed, falling back to the next release from ${next.addonName}" }
        playReplacementSource(next, url, videoId)
    }
    return true
}

/**
 * When the auto-selected source fails before playback starts, quietly plays the next source that
 * auto source selection would pick, up to the configured number of further sources. It never
 * applies to a source the user picked, and it excludes the engine switch on error.
 *
 * Returns `true` when a fallback was started and the error must not be shown yet.
 */
internal fun PlayerScreenRuntime.tryFallbackToNextSourceAfterError(message: String?): Boolean {
    if (sourceFallbackJob?.isActive == true) return true
    val settings = playerSettingsUiState
    if (!settings.streamAutoPlayFallbackActive) return false
    if (!isIos && !isDesktop && settings.autoSwitchPlaybackEngineOnError) return false
    if (initialLoadCompleted) return false
    val failedUrl = activeSourceUrl
    if (failedUrl.isBlank() || failedUrl != autoSelectedSourceUrl) return false
    if (sourceFallbackAttempts >= settings.streamAutoPlayFallbackMaxSources) return false
    val videoId = activeVideoId ?: return false

    activeStream?.playerSourceIdentityKey()?.let(sourceFallbackTriedKeys::add)
    val failedInfoHash = activeStream?.p2pInfoHash ?: currentStreamInfoHash
    val failedAddonId = activeProviderAddonId
    val season = activeSeasonNumber
    val episode = activeEpisodeNumber
    errorMessage = null

    sourceFallbackJob = scope.launch {
        try {
            // Joins the shared source search, so results the stream screen already found are reused.
            PlayerStreamsRepository.loadSources(
                type = contentType ?: parentMetaType,
                parentMetaId = parentMetaId,
                videoId = videoId,
                season = season,
                episode = episode,
            )
            var polls = 0
            while (sourceFallbackAttempts < playerSettingsUiState.streamAutoPlayFallbackMaxSources) {
                val state = PlayerStreamsRepository.sourceState.value
                val next = nextSourceFallbackCandidate(
                    streams = state.groups.flatMap { it.streams },
                    settings = playerSettingsUiState,
                    triedKeys = sourceFallbackTriedKeys,
                    failedAddonId = failedAddonId,
                    failedInfoHash = failedInfoHash,
                )
                if (next == null) {
                    val searchDone = state.emptyStateReason != null || (!state.isAnyLoading && state.groups.isNotEmpty())
                    if (searchDone || polls >= SOURCE_FALLBACK_POLL_COUNT) break
                    delay(SOURCE_FALLBACK_POLL_INTERVAL_MS)
                    polls++
                    continue
                }
                next.playerSourceIdentityKey()?.let(sourceFallbackTriedKeys::add)
                sourceFallbackAttempts++

                val playable = if (next.needsUsenetPreparation) {
                    try {
                        UsenetPlayback.prepare(next, season, episode)
                    } catch (e: CancellationException) {
                        throw e
                    } catch (_: Exception) {
                        // The engine remembered a release that cannot play; the next one is tried.
                        null
                    }
                } else {
                    when (val resolved = DirectDebridPlaybackResolver.resolveToPlayableStream(next, season, episode)) {
                        is DirectDebridPlayableResult.Success -> resolved.stream
                        else -> null
                    }
                }
                val url = playable?.playableDirectUrl
                if (playable == null || url.isNullOrBlank() || url == failedUrl) {
                    log.d { "Fallback source from ${next.addonName} has no playable link, trying the next one" }
                    continue
                }
                log.i { "Source failed to start, falling back to ${playable.streamLabel} from ${playable.addonName}" }
                playReplacementSource(playable, url, videoId)
                return@launch
            }
        } finally {
            PlayerStreamsRepository.stopSourcesLoading()
        }
        // The last source that failed may have been saved for reuse.
        removeFailedStreamFromCache()
        errorMessage = message
        controlsVisible = !playerControlsLocked
    }
    return true
}

/**
 * The best stream auto source selection would pick from [streams], leaving out the sources
 * already tried and other copies of the torrent that failed.
 */
internal fun nextSourceFallbackCandidate(
    streams: List<StreamItem>,
    settings: PlayerSettingsUiState,
    triedKeys: Set<String>,
    failedAddonId: String?,
    failedInfoHash: String?,
    installedAddonNames: Set<String> = AddonRepository.uiState.value.addons.enabledAddons().map { it.displayTitle }.toSet() +
        UsenetPlayback.autoPlayAddonNames(),
    debridEnabled: Boolean = DebridSettingsRepository.snapshot().canResolvePlayableLinks,
    activeResolverProviderId: String? = DebridSettingsRepository.snapshot().activeResolverProviderId,
): StreamItem? {
    val untried = streams.filterNot { stream ->
        val key = stream.playerSourceIdentityKey()
        (key != null && key in triedKeys) ||
            (failedInfoHash != null && stream.addonId == failedAddonId &&
                stream.p2pInfoHash.equals(failedInfoHash, ignoreCase = true))
    }
    return StreamAutoPlaySelector.evaluateAutoPlayStream(
        streams = untried,
        mode = settings.streamAutoPlayMode,
        regexPattern = settings.streamAutoPlayRegex,
        source = settings.streamAutoPlaySource,
        installedAddonNames = installedAddonNames,
        selectedAddons = settings.streamAutoPlaySelectedAddons,
        selectedPlugins = settings.streamAutoPlaySelectedPlugins,
        debridEnabled = debridEnabled,
        activeResolverProviderId = activeResolverProviderId,
    ).readyStreams.firstOrNull()
}

internal data class VortexBackupResolution(
    val resolvedMedia: VortexExtractedMedia? = null,
    val addonFallbackStream: StreamItem? = null,
    val anilumosFallbackUrl: String? = null,
    val webFallbackUrl: String? = null,
)

internal fun PlayerScreenRuntime.clearWebEmbedFallback() {
    webFallbackEmbedUrl = null
    webFallbackLoading = false
    webFallbackBlockedCount = 0
}

internal fun PlayerScreenRuntime.activateWebEmbedFallback(
    embedUrl: String,
    serverLabel: String? = null,
) {
    if (isDesktop) return
    isExtractingStream = false
    extractionServerLabel = null
    errorMessage = null
    audioOnlyFallbackAvailable = false
    initialLoadCompleted = false
    activeSourceUrl = ""
    activeSourceAudioUrl = null
    activeVortexEmbedUrl = embedUrl
    val resolvedLabel = serverLabel?.takeIf { it.isNotBlank() }
        ?: VortexServers.serverFor(embedUrl)?.displayName
        ?: "Vortex Web Player"
    activeStreamTitle = resolvedLabel
    activeProviderName = resolvedLabel
    activeProviderAddonId = VortexBuiltinAddon.ADDON_ID
    webFallbackEmbedUrl = embedUrl
    webFallbackLoading = true
    webFallbackBlockedCount = 0
    controlsVisible = true
}

internal fun PlayerScreenRuntime.nextAddonFallbackStream(
    excludeUrl: String? = activeSourceUrl,
    state: StreamsUiState = PlayerStreamsRepository.sourceState.value,
): StreamItem? {
    val normalizedExclude = excludeUrl?.trim()
    return state.groups.asSequence()
        .filter { it.addonId != VortexBuiltinAddon.ADDON_ID }
        .sortedBy { !PenguPlaySource.matchesSource(it.addonId, it.addonName) }
        .flatMap { it.streams.asSequence() }
        .firstOrNull { stream ->
            val url = stream.playableDirectUrl?.trim()?.takeIf { it.isNotBlank() }
            url != null &&
                url != normalizedExclude &&
                url != activeSourceUrl &&
                url !in errorNextServerTriedUrls &&
                !VortexMediaExtractor.isResolvableUrl(url) &&
                !isP2pStream(stream)
        }
}

internal suspend fun PlayerScreenRuntime.resolveNativeSourceWithFallback(
    embedUrl: String,
    forceRefresh: Boolean,
    skipFailedServer: Boolean = false,
): VortexBackupResolution {
    val primary = withTimeoutOrNull(15_000L) {
        resolveVortexOrAnilumosWithBackup(
            embedUrl = embedUrl,
            forceRefresh = forceRefresh,
            autoSwitchOnFailure = true,
            skipFailedServer = skipFailedServer,
            preferFastest = skipFailedServer,
            includeAddonFallback = false,
        )
    } ?: VortexBackupResolution()
    if (primary.resolvedMedia != null) return primary
    val sources = PlayerStreamsRepository.sourceState
    val state = withTimeoutOrNull(3_000L) {
        sources.first { state ->
            val fallback = nextAddonFallbackStream(embedUrl, state)
            val penguLoading = state.groups.any { it.isLoading && PenguPlaySource.matchesSource(it.addonId, it.addonName) }
            !state.isAnyLoading || fallback != null &&
                (!penguLoading || PenguPlaySource.matchesSource(fallback.addonId, fallback.addonName))
        }
    } ?: sources.value
    return primary.copy(addonFallbackStream = nextAddonFallbackStream(embedUrl, state))
}

internal suspend fun PlayerScreenRuntime.resolveVortexTarget(): VortexEmbedTarget? {
    val activeEmbed = activeVortexEmbedUrl
    if (!activeEmbed.isNullOrBlank()) {
        VortexServers.targetForUrl(activeEmbed)?.let { return it }
    }
    if (VortexServers.isEmbedUrl(activeSourceUrl)) {
        VortexServers.targetForUrl(activeSourceUrl)?.let { return it }
    }
    val type = contentType ?: parentMetaType
    val vid = activeVideoId ?: parentMetaId
    return VortexServers.resolveTarget(
        videoId = vid,
        parentMetaId = parentMetaId,
        type = type,
        season = activeSeasonNumber,
        episode = activeEpisodeNumber,
    )
}

internal suspend fun PlayerScreenRuntime.resolveVortexOrAnilumosWithBackup(
    embedUrl: String,
    forceRefresh: Boolean,
    autoSwitchOnFailure: Boolean,
    skipFailedServer: Boolean = false,
    preferFastest: Boolean = false,
    includeAddonFallback: Boolean = true,
): VortexBackupResolution {
    currentCoroutineContext().ensureActive()
    val failedMediaUrls = if (forceRefresh) emptySet() else errorNextServerTriedUrls.toSet()
    val acceptMedia: suspend (VortexExtractedMedia) -> Boolean = {
        if (!isDesktop) true
        else if (it.url in failedMediaUrls) false
        else if (skipFailedServer) canStartResolvedMedia(it, allowOnProbeTimeout = true)
        else true
    }

    // 1. Anime backend URLs (`anilumos://...`)
    val anilumosTarget = AnilumosAnimeBackend.parseAnilistTarget(
        videoId = activeVideoId,
        parentMetaId = parentMetaId,
        episode = activeEpisodeNumber,
    )
    if (AnilumosAnimeBackend.isAnilumosStreamUrl(embedUrl) || anilumosTarget != null) {
        val targetUrl = if (!AnilumosAnimeBackend.isAnilumosStreamUrl(embedUrl) && anilumosTarget != null) {
            AnilumosAnimeBackend.autoStreamUrl(anilumosTarget.anilistId, anilumosTarget.episode)
        } else {
            embedUrl
        }
        if (forceRefresh) AnilumosAnimeBackend.invalidateStream(targetUrl)
        val spec = AnilumosAnimeBackend.parseStreamUrl(targetUrl)
        val media = if (spec?.provider == "auto") {
            AnilumosAnimeBackend.extractBestForTarget(
                anilistId = spec.anilistId,
                episode = spec.episode,
                failedUrls = triedAnilumosUrls,
                preferDub = spec.audio == "dub",
                preferFastest = preferFastest,
                accept = acceptMedia,
            )
        } else if (!skipFailedServer) {
            AnilumosAnimeBackend.extractUrl(targetUrl)?.takeIf { acceptMedia(it) }
        } else {
            null
        }
        if (media != null) {
            return VortexBackupResolution(resolvedMedia = media)
        }
        triedAnilumosUrls.add(targetUrl)
        if (autoSwitchOnFailure && (!preferFastest || spec?.provider != "auto")) {
            val candidates = AnilumosAnimeBackend.fallbackCandidatesFor(targetUrl).filterNot(triedAnilumosUrls::contains)
            if (preferFastest) {
                val backup = raceInPriorityOrder(candidates, staggerMs = 0L) {
                    AnilumosAnimeBackend.extractUrl(it)?.takeIf { media -> acceptMedia(media) }
                }
                if (backup != null) return VortexBackupResolution(resolvedMedia = backup)
            } else {
                for (candidate in candidates) {
                    currentCoroutineContext().ensureActive()
                    val backupMedia = AnilumosAnimeBackend.extractUrl(candidate)
                    if (backupMedia != null && acceptMedia(backupMedia)) {
                        return VortexBackupResolution(resolvedMedia = backupMedia)
                    }
                    triedAnilumosUrls.add(candidate)
                }
            }
        }
        val addonFallback = if (includeAddonFallback) nextAddonFallbackStream(targetUrl) else null
        if (addonFallback != null) {
            return VortexBackupResolution(addonFallbackStream = addonFallback)
        }
        return VortexBackupResolution()
    }

    // 2. Movie/Series Vortex servers or pending extraction
    val target = if (VortexServers.isEmbedUrl(embedUrl)) {
        VortexServers.targetForUrl(embedUrl) ?: resolveVortexTarget()
    } else {
        resolveVortexTarget()
    }

    if (!skipFailedServer && VortexServers.isEmbedUrl(embedUrl)) {
        val server = VortexServers.serverFor(embedUrl)
        val extracted = VortexMediaExtractor.extract(embedUrl, forceRefresh = forceRefresh)
        if (extracted != null && acceptMedia(extracted)) {
            return VortexBackupResolution(resolvedMedia = extracted)
        }
        if (server != null) triedVortexServers.add(server)
    }

    if (target != null && (autoSwitchOnFailure || embedUrl == VortexMediaExtractor.PENDING_EXTRACT_URL)) {
        val preferred = VortexServers.serverFor(embedUrl) ?: VortexServers.preferredServer
        val raceWinner = VortexMediaExtractor.extractBestForTarget(
            target = target,
            preferredServer = preferred,
            excludedServers = triedVortexServers,
            preferFastest = preferFastest,
            accept = acceptMedia,
        )
        if (raceWinner != null) {
            return VortexBackupResolution(resolvedMedia = raceWinner)
        }
    }

    val addonFallback = if (includeAddonFallback) nextAddonFallbackStream(embedUrl) else null
    if (addonFallback != null) {
        return VortexBackupResolution(addonFallbackStream = addonFallback)
    }

    val fallbackEmbed = if (isDesktop) null else resolveWebFallbackEmbedUrl(embedUrl, target)
    return VortexBackupResolution(webFallbackUrl = fallbackEmbed)
}

internal fun PlayerScreenRuntime.nextBackupServerCandidate(
    target: VortexEmbedTarget?,
): VortexServer? {
    val activeServer = VortexServers.serverFor(activeVortexEmbedUrl ?: activeSourceUrl)
    val excluded = triedVortexServers + listOfNotNull(activeServer)
    val remaining = VortexServers.priorityOrder.filter { it !in excluded }
    return remaining.firstOrNull()
        ?: target?.let { VortexServers.preferredServer.takeIf { s -> s != activeServer } }
}

internal fun PlayerScreenRuntime.resolveWebFallbackEmbedUrl(
    currentUrl: String?,
    target: VortexEmbedTarget?,
): String? {
    val direct = currentUrl?.takeIf { VortexServers.isEmbedUrl(it) }
    if (direct != null) return direct
    val activeEmbed = activeVortexEmbedUrl?.takeIf { VortexServers.isEmbedUrl(it) }
    if (activeEmbed != null) return activeEmbed
    val resolvedTarget = target ?: return null
    val nextServer = nextBackupServerCandidate(resolvedTarget) ?: VortexServers.preferredServer
    return nextServer.embedUrl(resolvedTarget)
}

internal fun PlayerScreenRuntime.openWebPlayerFallback() {
    vortexExtractionJob?.cancel()
    vortexExtractionJob = null
    preservePlaybackPositionForSourceSwitch()
    flushWatchProgress()
    scope.launch {
        val target = resolveVortexTarget()
        val url = resolveWebFallbackEmbedUrl(activeVortexEmbedUrl ?: activeSourceUrl, target)
        if (url != null) {
            val label = VortexServers.serverFor(url)?.displayName ?: extractionServerLabel
            activateWebEmbedFallback(url, label)
        } else {
            NuvioToastController.show("No web embed player available for this title.")
        }
    }
}

internal fun PlayerScreenRuntime.retryCurrentServerExtraction() {
    errorMessage = null
    audioOnlyFallbackAvailable = false
    val embedUrl = activeVortexEmbedUrl ?: activeSourceUrl.takeIf { VortexMediaExtractor.isResolvableUrl(it) }
    if (embedUrl != null && VortexMediaExtractor.isResolvableUrl(embedUrl)) {
        vortexExtractionJob?.cancel()
        vortexExtractionJob = null
        clearWebEmbedFallback()
        VortexMediaExtractor.invalidate(embedUrl, activeSourceUrl.takeIf { it != embedUrl })
        isExtractingStream = true
        extractionServerLabel = VortexServers.serverFor(embedUrl)?.displayName
            ?: AnilumosAnimeBackend.displayNameForStreamUrl(embedUrl)
            ?: extractionServerLabel
        if (activeSourceUrl == embedUrl) {
            retryNonce += 1
        } else {
            activeSourceUrl = embedUrl
        }
        return
    }
    initialLoadCompleted = false
    retryNonce += 1
    shouldPlay = true
}

internal suspend fun canStartResolvedMedia(
    media: VortexExtractedMedia,
    allowOnProbeTimeout: Boolean = false,
): Boolean {
    val probeHeaders = if (media.headers.keys.any { it.equals("Range", true) }) {
        media.headers
    } else {
        media.headers + mapOf("Range" to "bytes=0-4095")
    }
    var sawTransientFailure = false
    repeat(2) { attempt ->
        val response = try {
            withTimeoutOrNull(3_500L) {
                httpRequestRaw(
                    method = "GET",
                    media.url,
                    probeHeaders,
                    body = "",
                    maxResponseBodyBytes = 4096,
                    requestTimeoutMs = 2_500L,
                )
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            null
        }
        if (response == null || response.status in 500..599 || response.status == 408) {
            sawTransientFailure = true
            if (attempt == 0) delay(200L)
            return@repeat
        }
        if (response.status !in 200..299 && response.status != 206) return false
        val contentType = response.headers.entries.firstOrNull { it.key.equals("Content-Type", true) }?.value.orEmpty()
        if (contentType.startsWith("text/html", true)) return false
        return !media.streamType.equals("hls", true) ||
            response.body.trimStart('\uFEFF', ' ', '\r', '\n', '\t').startsWith("#EXTM3U")
    }
    return allowOnProbeTimeout && sawTransientFailure
}

private const val SAME_SERVER_REEXTRACT_TIMEOUT_MS = 8_000L
private const val MIN_RESUME_STARTUP_TIMEOUT_SECONDS = 25
private const val DEFAULT_INTERRUPTED_FALLBACK_MESSAGE =
    "Playback was interrupted and backup servers could not resume. Try Next Server or Retry."

internal fun effectiveStartupTimeoutSeconds(
    configuredSeconds: Int,
    isDesktop: Boolean,
    initialPositionMs: Long,
    isRecoveringMidPlayback: Boolean,
): Int {
    val safeConfigured = configuredSeconds.coerceAtLeast(1)
    return if (isDesktop && (initialPositionMs > 0L || isRecoveringMidPlayback)) {
        maxOf(safeConfigured, MIN_RESUME_STARTUP_TIMEOUT_SECONDS)
    } else {
        safeConfigured
    }
}

internal fun hasPlaybackAdvancedDuringOpen(
    snapshot: PlayerPlaybackSnapshot,
    initialPositionMs: Long,
): Boolean {
    if (!snapshot.isLoading) return true
    if (snapshot.durationMs > 0L && snapshot.positionMs > initialPositionMs + 500L) return true
    if (snapshot.durationMs > 0L && snapshot.bufferedPositionMs > snapshot.positionMs + 2_000L) return true
    return false
}

internal fun isStartupTimeoutErrorMessage(message: String?): Boolean {
    val text = message?.trim().orEmpty()
    return text.contains("did not start within", ignoreCase = true) ||
        text.contains("did not respond within", ignoreCase = true)
}

internal fun PlayerScreenRuntime.currentPlaybackVideoIdentityKey(): String =
    activeVideoId ?: "${parentMetaType}:${parentMetaId}:${activeSeasonNumber ?: -1}:${activeEpisodeNumber ?: -1}"

internal fun PlayerScreenRuntime.markPlaybackStartedInCurrentSession() {
    playbackStartedVideoKey = currentPlaybackVideoIdentityKey()
    hasPlaybackStartedForVideo = true
    midPlaybackRecoveryActive = false
}

internal fun PlayerScreenRuntime.hasStartedPlaybackForCurrentVideo(): Boolean {
    val key = currentPlaybackVideoIdentityKey()
    if (playbackStartedVideoKey != null && playbackStartedVideoKey != key) {
        hasPlaybackStartedForVideo = false
        midPlaybackRecoveryActive = false
        return false
    }
    return hasPlaybackStartedForVideo && playbackStartedVideoKey == key
}

internal fun PlayerScreenRuntime.markEmbedFailedForCurrentEpisode(embedUrl: String) {
    VortexServers.serverFor(embedUrl)?.let(triedVortexServers::add)
    if (AnilumosAnimeBackend.isAnilumosStreamUrl(embedUrl)) {
        triedAnilumosUrls.add(embedUrl)
    } else if (VortexServers.serverFor(embedUrl) == VortexServer.SERVER2) {
        AnilumosAnimeBackend.parseAnilistTarget(activeVideoId, parentMetaId, activeEpisodeNumber)?.let { anime ->
            triedAnilumosUrls.add("anilumos://vortex2/${anime.anilistId}/${anime.episode}/multi")
        }
    }
}

internal fun PlayerScreenRuntime.shouldAttemptSameServerRefreshOnError(
    activeEmbed: String?,
    wasInitialLoadCompleted: Boolean,
    message: String?,
): Boolean {
    if (!isDesktop || !wasInitialLoadCompleted) return false
    if (isStartupTimeoutErrorMessage(message)) return false
    val embed = activeEmbed?.takeIf { it.isNotBlank() && it != VortexMediaExtractor.PENDING_EXTRACT_URL } ?: return false
    val videoKey = currentPlaybackVideoIdentityKey()
    if (sameServerErrorRefreshVideoKey != videoKey) {
        sameServerErrorRefreshTriedUrls.clear()
        sameServerErrorRefreshVideoKey = videoKey
    }
    return embed !in sameServerErrorRefreshTriedUrls
}

internal fun PlayerScreenRuntime.tryFallbackToNextVortexServerAfterError(message: String?): Boolean {
    val activeEmbed = activeVortexEmbedUrl
    val currentUrl = activeSourceUrl
    val isAnilumos = AnilumosAnimeBackend.isAnilumosStreamUrl(activeEmbed) ||
        AnilumosAnimeBackend.isAnilumosStreamUrl(currentUrl)
    val isVortex = VortexServers.isEmbedUrl(activeEmbed) ||
        VortexServers.isEmbedUrl(currentUrl) ||
        activeEmbed == VortexMediaExtractor.PENDING_EXTRACT_URL ||
        activeProviderAddonId == VortexBuiltinAddon.ADDON_ID
    val isAutomaticDesktopSource = isDesktop && currentUrl.isNotBlank() && currentUrl == autoSelectedSourceUrl
    if (!isAnilumos && !isVortex && !isAutomaticDesktopSource) return false
    if (vortexExtractionJob?.isActive == true) return true

    val wasAlreadyPlaying = initialLoadCompleted || hasStartedPlaybackForCurrentVideo() || midPlaybackRecoveryActive
    val trySameServerRefresh = shouldAttemptSameServerRefreshOnError(
        activeEmbed = activeEmbed,
        wasInitialLoadCompleted = initialLoadCompleted,
        message = message,
    )

    vortexExtractionJob?.cancel()
    vortexExtractionJob = null
    if (!trySameServerRefresh && !isStartupTimeoutErrorMessage(message) && activeEmbed != null) {
        val alternate = VortexMediaExtractor.consumeAlternate(activeEmbed, failedMediaUrl = currentUrl.takeIf { it != activeEmbed })
        if (alternate != null && alternate.url.isNotBlank() && alternate.url != currentUrl) {
            preservePlaybackPositionForSourceSwitch()
            if (wasAlreadyPlaying) midPlaybackRecoveryActive = true
            errorMessage = null
            audioOnlyFallbackAvailable = false
            clearWebEmbedFallback()
            val altItem = VortexMediaExtractor.toDirectStreamItem(alternate)
            activeVortexEmbedUrl = alternate.embedUrl
            if (currentUrl == autoSelectedSourceUrl) {
                autoSelectedSourceUrl = alternate.url
            }
            activeSourceHeaders = sanitizePlaybackHeaders(alternate.headers)
            activeSourceResponseHeaders = emptyMap()
            activeStreamType = alternate.streamType
            externalSubtitles = (alternate.subtitles + externalSubtitles).distinctBy { it.url }
            activeStreamTitle = altItem.streamLabel
            activeStreamSubtitle = altItem.streamSubtitle
            activeProviderName = altItem.addonName
            activeProviderAddonId = altItem.addonId
            activeStream = altItem
            currentStreamBingeGroup = altItem.behaviorHints.bingeGroup
            activeSourceUrl = alternate.url
            return true
        }
    }
    VortexMediaExtractor.invalidate(activeEmbed, currentUrl.takeIf { it != activeEmbed })

    if (trySameServerRefresh && activeEmbed != null) {
        sameServerErrorRefreshTriedUrls.add(activeEmbed)
    } else {
        if (isDesktop) recordErrorTriedSource()
        activeEmbed?.let(::markEmbedFailedForCurrentEpisode)
    }

    preservePlaybackPositionForSourceSwitch()
    if (wasAlreadyPlaying) {
        midPlaybackRecoveryActive = true
    }
    errorMessage = null
    audioOnlyFallbackAvailable = false
    clearWebEmbedFallback()
    isExtractingStream = true
    extractionServerLabel = if (trySameServerRefresh) "Reconnecting server" else "Backup server"

    val startVideoId = activeVideoId
    val startNonce = retryNonce
    vortexExtractionJob = scope.launch {
        val embed = activeEmbed ?: VortexMediaExtractor.PENDING_EXTRACT_URL
        val refreshedSameServer = if (trySameServerRefresh) {
            runCatching {
                withTimeoutOrNull(SAME_SERVER_REEXTRACT_TIMEOUT_MS) {
                    VortexMediaExtractor.extract(embed, forceRefresh = true)
                }?.takeIf { canStartResolvedMedia(it) }
            }.onFailure { if (it is CancellationException) throw it }.getOrNull()
        } else {
            null
        }
        if (activeVideoId != startVideoId || activeSourceUrl != currentUrl || retryNonce != startNonce) return@launch

        if (refreshedSameServer != null) {
            isExtractingStream = false
            extractionServerLabel = null
            val streamItem = VortexMediaExtractor.toDirectStreamItem(refreshedSameServer)
            activeVortexEmbedUrl = refreshedSameServer.embedUrl
            if (currentUrl == autoSelectedSourceUrl) {
                autoSelectedSourceUrl = refreshedSameServer.url
            }
            activeSourceHeaders = sanitizePlaybackHeaders(refreshedSameServer.headers)
            activeSourceResponseHeaders = emptyMap()
            activeStreamType = refreshedSameServer.streamType
            externalSubtitles = (refreshedSameServer.subtitles + externalSubtitles).distinctBy { it.url }
            activeStreamTitle = streamItem.streamLabel
            activeStreamSubtitle = streamItem.streamSubtitle
            activeProviderName = streamItem.addonName
            activeProviderAddonId = streamItem.addonId
            activeStream = streamItem
            currentStreamBingeGroup = streamItem.behaviorHints.bingeGroup
            if (refreshedSameServer.url == currentUrl) {
                retryNonce += 1
            } else {
                activeSourceUrl = refreshedSameServer.url
            }
            return@launch
        }

        if (trySameServerRefresh) {
            if (isDesktop) recordErrorTriedSource()
            activeEmbed?.let(::markEmbedFailedForCurrentEpisode)
            extractionServerLabel = "Backup server"
        }

        val resolution = if (isDesktop) {
            resolveNativeSourceWithFallback(embed, forceRefresh = false, skipFailedServer = activeEmbed != null)
        } else {
            resolveVortexOrAnilumosWithBackup(embed, forceRefresh = true, autoSwitchOnFailure = true)
        }
        if (activeVideoId != startVideoId || activeSourceUrl != currentUrl || retryNonce != startNonce) return@launch
        val media = resolution.resolvedMedia
        if (media != null) {
            isExtractingStream = false
            extractionServerLabel = null
            val streamItem = VortexMediaExtractor.toDirectStreamItem(media)
            activeVortexEmbedUrl = media.embedUrl
            if (currentUrl == autoSelectedSourceUrl) {
                autoSelectedSourceUrl = media.url
            }
            activeSourceHeaders = sanitizePlaybackHeaders(media.headers)
            activeSourceResponseHeaders = emptyMap()
            activeStreamType = media.streamType
            externalSubtitles = (media.subtitles + externalSubtitles).distinctBy { it.url }
            activeStreamTitle = streamItem.streamLabel
            activeStreamSubtitle = streamItem.streamSubtitle
            activeProviderName = streamItem.addonName
            activeProviderAddonId = streamItem.addonId
            activeStream = streamItem
            currentStreamBingeGroup = streamItem.behaviorHints.bingeGroup
            activeSourceUrl = media.url
            return@launch
        }
        val addon = resolution.addonFallbackStream
        val addonUrl = addon?.playableDirectUrl
        if (addon != null && !addonUrl.isNullOrBlank()) {
            isExtractingStream = false
            extractionServerLabel = null
            playReplacementSource(addon, addonUrl, startVideoId ?: parentMetaId)
            return@launch
        }
        val webUrl = resolution.webFallbackUrl
        if (!webUrl.isNullOrBlank()) {
            activateWebEmbedFallback(webUrl, VortexServers.serverFor(webUrl)?.displayName)
            return@launch
        }
        midPlaybackRecoveryActive = false
        isExtractingStream = false
        extractionServerLabel = null
        removeFailedStreamFromCache()
        val interruptedFallbackMessage = if (wasAlreadyPlaying) {
            try {
                getString(Res.string.player_error_stream_interrupted_fallback)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Throwable) {
                DEFAULT_INTERRUPTED_FALLBACK_MESSAGE
            }
        } else {
            null
        }
        errorMessage = if (wasAlreadyPlaying && (message.isNullOrBlank() || isStartupTimeoutErrorMessage(message))) {
            interruptedFallbackMessage ?: DEFAULT_INTERRUPTED_FALLBACK_MESSAGE
        } else {
            message ?: interruptedFallbackMessage ?: "Playback failed across available Vortex servers."
        }
        controlsVisible = !playerControlsLocked
    }
    return true
}
