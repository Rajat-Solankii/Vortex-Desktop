package com.nuvio.app.features.player

import androidx.compose.ui.Modifier
import com.nuvio.app.features.addons.AddonManifest
import com.nuvio.app.features.addons.AddonResource
import com.nuvio.app.features.addons.ManagedAddon
import com.nuvio.app.features.streams.AddonStreamGroup
import com.nuvio.app.features.streams.StreamItem
import com.nuvio.app.features.streams.StreamsUiState
import com.nuvio.app.features.streams.effectiveStreamManifest
import com.nuvio.app.features.streams.isPenguPlayManifestUrl
import com.nuvio.app.features.streams.resolveCompatibleAddonStreamTargets
import com.nuvio.app.features.streams.streamAddonsSignature
import com.nuvio.app.features.vortex.VortexBuiltinAddon
import com.nuvio.app.features.vortex.AnilumosAnimeBackend
import com.nuvio.app.features.vortex.VortexMediaExtractor
import com.nuvio.app.features.vortex.VortexExtractedMedia
import com.nuvio.app.features.vortex.VortexServers
import com.sun.net.httpserver.HttpServer
import java.io.File
import java.net.InetSocketAddress
import java.util.concurrent.atomic.AtomicInteger
import com.nuvio.app.features.watchprogress.WatchProgressRepository
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class PlayerCompanionAndServerSwitchTest {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)

    @After
    fun tearDown() {
        WatchProgressRepository.clearProgress(videoId = "tmdb:99999999", parentMetaId = "tmdb:99999999")
        scope.cancel()
    }

    private fun createRuntime(
        sourceUrl: String = "https://cdn.example.com/movie/master.m3u8",
        videoId: String = "tmdb:99999999",
        parentMetaId: String = "tmdb:99999999",
        contentType: String = "movie",
        initialPositionMs: Long = 0L,
    ): PlayerScreenRuntime = PlayerScreenRuntime(
        PlayerScreenArgs(
            profileId = 0,
            title = "Test Movie",
            sourceUrl = sourceUrl,
            sourceAudioUrl = null,
            sourceHeaders = emptyMap(),
            sourceResponseHeaders = emptyMap(),
            streamType = null,
            providerName = VortexBuiltinAddon.NAME,
            streamTitle = "Vortex Server 2",
            streamSubtitle = null,
            initialBingeGroup = null,
            pauseDescription = null,
            onBack = { _ -> },
            onOpenInExternalPlayer = null,
            onOpenExternalUrl = null,
            modifier = Modifier,
            logo = null,
            poster = null,
            background = null,
            seasonNumber = null,
            episodeNumber = null,
            episodeTitle = null,
            episodeThumbnail = null,
            contentType = contentType,
            videoId = videoId,
            parentMetaId = parentMetaId,
            parentMetaType = contentType,
            providerAddonId = VortexBuiltinAddon.ADDON_ID,
            torrentInfoHash = null,
            torrentFileIdx = null,
            torrentFilename = null,
            torrentTrackers = emptyList(),
            initialPositionMs = initialPositionMs,
            initialProgressFraction = null,
        ),
    ).apply {
        scope = this@PlayerCompanionAndServerSwitchTest.scope
        playerSettingsUiState = PlayerSettingsUiState()
    }

    @Test
    fun streamValidationRetriesTemporaryFailuresButRejectsHtml() = runBlocking {
        val attempts = AtomicInteger()
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/playlist") { exchange ->
            val first = attempts.incrementAndGet() == 1
            val content = if (first) "Temporary error" else "#EXTM3U\n#EXT-X-ENDLIST"
            val bytes = content.encodeToByteArray()
            exchange.sendResponseHeaders(if (first) 503 else 200, bytes.size.toLong())
            exchange.responseBody.use { it.write(bytes) }
        }
        server.createContext("/page") { exchange ->
            exchange.responseHeaders.set("Content-Type", "text/html")
            val bytes = "<html>Unavailable</html>".encodeToByteArray()
            exchange.sendResponseHeaders(200, bytes.size.toLong())
            exchange.responseBody.use { it.write(bytes) }
        }
        server.start()
        try {
            val base = "http://127.0.0.1:${server.address.port}"
            val media = VortexExtractedMedia(url = "$base/playlist", embedUrl = base, streamType = "hls")
            assertTrue(canStartResolvedMedia(media))
            assertEquals(2, attempts.get())
            assertFalse(canStartResolvedMedia(media.copy(url = "$base/page")))
        } finally {
            server.stop(0)
        }
    }

    @Test
    fun animeDescriptorsFromAddonAliasesDoNotDuplicateInlineServerOptions() {
        val instant = AnilumosAnimeBackend.instantStreamsFor(171627)
        val addon = StreamItem(url = "https://example.com/video.mp4", addonName = "Other", addonId = "other")
        val merged = mergeInstantStreamsIntoUiState(
            baseState = StreamsUiState(groups = listOf(
                AddonStreamGroup("Vortex Servers", "vortex-alias", instant),
                AddonStreamGroup("Other", "other", listOf(addon)),
            )),
            instantStreams = instant + instant,
        )
        assertEquals(instant + addon, merged.groups.flatMap { it.streams })
    }

    @Test
    fun playerStartsInInAppCompanionModeEvenWithActiveStream() {
        val directRuntime = createRuntime(sourceUrl = "https://cdn.example.com/stream.m3u8")
        assertFalse(directRuntime.isPlayerFullscreen)
        assertFalse(directRuntime.isExtractingStream)

        val pendingRuntime = createRuntime(sourceUrl = VortexMediaExtractor.PENDING_EXTRACT_URL)
        assertFalse(pendingRuntime.isPlayerFullscreen)
        assertTrue(pendingRuntime.isExtractingStream)
    }

    @Test
    fun exhaustedDesktopServerRaceLeavesPlaybackInApp() = runBlocking {
        val runtime = createRuntime(initialPositionMs = 42_000L)
        val target = requireNotNull(VortexServers.targetFromVideoId("tmdb:99999999", "movie"))
        val embedUrl = VortexServers.preferredSource(target).url
        runtime.activeVortexEmbedUrl = embedUrl
        runtime.triedVortexServers.addAll(VortexServers.priorityOrder)

        val result = runtime.resolveVortexOrAnilumosWithBackup(
            embedUrl = embedUrl,
            forceRefresh = false,
            autoSwitchOnFailure = true,
            skipFailedServer = true,
        )
        assertNull(result.webFallbackUrl)

        val originalSource = runtime.activeSourceUrl
        runtime.activateWebEmbedFallback(embedUrl)
        assertNull(runtime.webFallbackEmbedUrl)
        assertEquals(originalSource, runtime.activeSourceUrl)
        assertEquals(42_000L, runtime.activeInitialPositionMs)
    }

    @Test
    fun failedServersStayExcludedAcrossNativeSourceChangesForTheSameEpisode() {
        val runtime = createRuntime()
        runtime.resetIdentityStateIfNeeded()
        val failedUrl = runtime.activeSourceUrl
        runtime.recordErrorTriedSource()
        runtime.triedVortexServers += VortexServers.preferredServer

        runtime.activeSourceUrl = "https://cdn.example.com/backup/master.m3u8"
        runtime.resetIdentityStateIfNeeded()
        assertTrue(failedUrl in runtime.errorNextServerTriedUrls)
        assertTrue(VortexServers.preferredServer in runtime.triedVortexServers)

        runtime.activeVideoId = "tmdb:99999999:1:2"
        runtime.resetIdentityStateIfNeeded()
        assertTrue(runtime.errorNextServerTriedUrls.isEmpty())
        assertTrue(runtime.triedVortexServers.isEmpty())
    }

    @Test
    fun qualityFilterReadsResolutionFromSourceLabelsAndFilenames() {
        val stream = StreamItem(addonName = "PenguPlay", addonId = "com.penguplay")
        assertEquals(2160, stream.copy(title = "4K HDR").playbackQuality())
        assertEquals(1080, stream.copy(name = "Release • 1080p").playbackQuality())
        assertEquals(720, stream.copy(description = "1280x720").playbackQuality())
        assertNull(stream.copy(title = "Web server").playbackQuality())
    }

    @Test
    fun penguPlayIsPreferredAmongAddonFallbacksAndAFailedLinkIsSkipped() {
        val runtime = createRuntime()
        val addon = StreamItem(url = "https://other.example/movie.mp4", addonName = "Other", addonId = "other")
        val pengu = StreamItem(url = "https://pengu.example/movie.mp4", addonName = "PenguPlay", addonId = "com.penguplay")
        val state = StreamsUiState(groups = listOf(
            AddonStreamGroup(addon.addonName, addon.addonId, listOf(addon)),
            AddonStreamGroup(pengu.addonName, pengu.addonId, listOf(pengu)),
        ))
        assertEquals(pengu, runtime.nextAddonFallbackStream(state = state))
        runtime.errorNextServerTriedUrls += requireNotNull(pengu.url)
        assertEquals(addon, runtime.nextAddonFallbackStream(state = state))
    }

    @Test
    fun companionQuickActionsOmitShareAndDownloadWhenCallbacksAreNull() {
        assertEquals(
            listOf(CompanionQuickAction.Servers),
            resolveCompanionQuickActions(hasShare = false, hasDownload = false),
        )
        assertEquals(
            listOf(
                CompanionQuickAction.Servers,
                CompanionQuickAction.Share,
                CompanionQuickAction.Download,
            ),
            resolveCompanionQuickActions(hasShare = true, hasDownload = true),
        )
    }

    @Test
    fun midPlaybackServerSwitchPreservesPositionAndMergesInstantServers() {
        val instant = VortexBuiltinAddon.instantStreamsFor(
            type = "movie",
            videoId = "tmdb:99999999",
            parentMetaId = "tmdb:99999999",
            season = null,
            episode = null,
        )
        assertTrue(instant.size >= 2)

        val addonGroup = AddonStreamGroup(
            addonName = "External Addon",
            addonId = "ext.addon",
            streams = listOf(
                StreamItem(
                    name = "1080p",
                    title = "1080p MKV",
                    url = "https://addon.example.com/stream.mkv",
                    addonName = "External Addon",
                    addonId = "ext.addon",
                ),
            ),
        )
        val merged = mergeInstantStreamsIntoUiState(
            baseState = StreamsUiState(groups = listOf(addonGroup)),
            instantStreams = instant,
        )
        assertEquals(VortexBuiltinAddon.ADDON_ID, merged.groups.first().addonId)
        assertEquals(2, merged.groups.size)

        val runtime = createRuntime(sourceUrl = "https://cdn.example.com/server2/master.m3u8")
        val target = VortexServers.targetFromVideoId("tmdb:99999999", "movie")!!
        val initialEmbed = VortexServers.preferredSource(target).url
        runtime.activeVortexEmbedUrl = initialEmbed
        runtime.initialLoadCompleted = true
        runtime.playbackSnapshot = PlayerPlaybackSnapshot(
            isPlaying = true,
            isLoading = false,
            positionMs = 123_456L,
            durationMs = 2_400_000L,
        )

        val currentIdx = resolveSelectedServerIndex(
            servers = instant,
            activeSourceUrl = runtime.activeSourceUrl,
            activeVortexEmbedUrl = runtime.activeVortexEmbedUrl,
            activeServerLabel = runtime.activeStreamTitle,
        )
        assertTrue(currentIdx >= 0)

        val nextServerStream = instant.first { it.playableDirectUrl != initialEmbed }
        runtime.switchToSource(nextServerStream, saveForReuse = false)

        assertEquals(123_456L, runtime.activeInitialPositionMs)
        assertEquals(nextServerStream.playableDirectUrl, runtime.activeVortexEmbedUrl)
        assertEquals(nextServerStream.playableDirectUrl, runtime.activeSourceUrl)
        assertTrue(runtime.isExtractingStream)
        assertNull(runtime.webFallbackEmbedUrl)
    }

    @Test
    fun continueWatchingGuardBlocksSavingZeroOrResolvableUrlsDuringExtraction() {
        assertFalse(
            shouldPersistWatchProgress(
                isExtractingStream = true,
                activeSourceUrl = "https://cdn.example.com/stream.m3u8",
                webFallbackEmbedUrl = null,
                positionMs = 120_000L,
                initialLoadCompleted = true,
            ),
        )
        assertFalse(
            shouldPersistWatchProgress(
                isExtractingStream = false,
                activeSourceUrl = VortexMediaExtractor.PENDING_EXTRACT_URL,
                webFallbackEmbedUrl = null,
                positionMs = 60_000L,
                initialLoadCompleted = true,
            ),
        )
        assertFalse(
            shouldPersistWatchProgress(
                isExtractingStream = false,
                activeSourceUrl = "https://vidrock.net/embed/movie/550",
                webFallbackEmbedUrl = null,
                positionMs = 60_000L,
                initialLoadCompleted = true,
            ),
        )
        assertFalse(
            shouldPersistWatchProgress(
                isExtractingStream = false,
                activeSourceUrl = "",
                webFallbackEmbedUrl = null,
                positionMs = 60_000L,
                initialLoadCompleted = true,
            ),
        )
        assertFalse(
            shouldPersistWatchProgress(
                isExtractingStream = false,
                activeSourceUrl = "https://cdn.example.com/stream.m3u8",
                webFallbackEmbedUrl = null,
                positionMs = 0L,
                initialLoadCompleted = true,
                isEnded = false,
            ),
        )
        assertTrue(
            shouldPersistWatchProgress(
                isExtractingStream = false,
                activeSourceUrl = "https://cdn.example.com/stream.m3u8",
                webFallbackEmbedUrl = null,
                positionMs = 45_000L,
                initialLoadCompleted = true,
            ),
        )
    }

    @Test
    fun toggleFullscreenControlsEventTransitionsBetweenInlineAndFullscreen() {
        val runtime = createRuntime()
        assertFalse(runtime.isPlayerFullscreen)

        assertTrue(runtime.handlePlayerControlsEvent("toggleFullscreen", 0.0))
        assertTrue(runtime.isPlayerFullscreen)

        // Escape sends value >= 0.5 and exits fullscreen cleanly back to in-app mode.
        assertTrue(runtime.handlePlayerControlsEvent("toggleFullscreen", 1.0))
        assertFalse(runtime.isPlayerFullscreen)

        // Repeated Escape when already inline keeps it inline.
        assertTrue(runtime.handlePlayerControlsEvent("toggleFullscreen", 1.0))
        assertFalse(runtime.isPlayerFullscreen)
    }

    @Test
    fun playerControlsAssetsExposeInAppInlineModeWhileKeepingParityContracts() {
        val loader = PlayerCompanionAndServerSwitchTest::class.java.classLoader
        val html = loader.getResource("player-ui/controls.html")?.readText()
        val css = loader.getResource("player-ui/controls.css")?.readText()
        val js = loader.getResource("player-ui/controls.js")?.readText()

        assertNotNull(html)
        assertNotNull(css)
        assertNotNull(js)

        assertTrue(css.contains(".player.in-app-inline"))
        assertTrue(js.contains("isInAppInlineMode"))
        assertTrue(js.contains("""root.classList.toggle("in-app-inline", isInAppInline)"""))
        // Parity contracts preserved:
        assertTrue(html.contains("""id="toggleSpinner""""))
        assertTrue(html.contains("""id="playbackErrorNextServer""""))
        assertTrue(css.contains(".vortex-transport #toggle"))
        assertTrue(js.contains("""send("toggleFullscreen", fromEscape ? 1 : 0)"""))
    }

    @Test
    fun midPlaybackTimeoutPolicyExtendsResumeAndDetectsBufferedPlayback() {
        assertEquals(
            15,
            effectiveStartupTimeoutSeconds(
                configuredSeconds = 15,
                isDesktop = true,
                initialPositionMs = 0L,
                isRecoveringMidPlayback = false,
            ),
        )
        assertEquals(
            25,
            effectiveStartupTimeoutSeconds(
                configuredSeconds = 15,
                isDesktop = true,
                initialPositionMs = 120_000L,
                isRecoveringMidPlayback = false,
            ),
        )
        assertEquals(
            25,
            effectiveStartupTimeoutSeconds(
                configuredSeconds = 15,
                isDesktop = true,
                initialPositionMs = 0L,
                isRecoveringMidPlayback = true,
            ),
        )
        assertEquals(
            30,
            effectiveStartupTimeoutSeconds(
                configuredSeconds = 30,
                isDesktop = true,
                initialPositionMs = 120_000L,
                isRecoveringMidPlayback = true,
            ),
        )

        assertFalse(
            hasPlaybackAdvancedDuringOpen(
                snapshot = PlayerPlaybackSnapshot(isLoading = true, positionMs = 120_000L, durationMs = 600_000L),
                initialPositionMs = 120_000L,
            ),
        )
        assertTrue(
            hasPlaybackAdvancedDuringOpen(
                snapshot = PlayerPlaybackSnapshot(
                    isLoading = true,
                    positionMs = 120_800L,
                    durationMs = 600_000L,
                ),
                initialPositionMs = 120_000L,
            ),
        )
        assertTrue(
            hasPlaybackAdvancedDuringOpen(
                snapshot = PlayerPlaybackSnapshot(
                    isLoading = true,
                    positionMs = 120_000L,
                    bufferedPositionMs = 125_000L,
                    durationMs = 600_000L,
                ),
                initialPositionMs = 120_000L,
            ),
        )
    }

    @Test
    fun midPlaybackErrorAllowsSingleSameServerRefreshAndAvoidsColdStartTimeoutMessage() = runBlocking {
        val runtime = createRuntime(sourceUrl = "https://cdn.example.com/server2/master.m3u8")
        val target = requireNotNull(VortexServers.targetFromVideoId("tmdb:99999999", "movie"))
        val embedUrl = VortexServers.preferredSource(target).url
        runtime.activeVortexEmbedUrl = embedUrl
        runtime.initialLoadCompleted = true
        runtime.markPlaybackStartedInCurrentSession()
        runtime.playbackSnapshot = PlayerPlaybackSnapshot(
            isPlaying = true,
            isLoading = false,
            positionMs = 180_000L,
            durationMs = 1_440_000L,
        )

        assertTrue(
            runtime.shouldAttemptSameServerRefreshOnError(
                activeEmbed = embedUrl,
                wasInitialLoadCompleted = true,
                message = "Stream connection reset",
            ),
        )
        assertFalse(
            runtime.shouldAttemptSameServerRefreshOnError(
                activeEmbed = embedUrl,
                wasInitialLoadCompleted = false,
                message = "Stream connection reset",
            ),
        )
        assertFalse(
            runtime.shouldAttemptSameServerRefreshOnError(
                activeEmbed = embedUrl,
                wasInitialLoadCompleted = true,
                message = "The source did not start within 15 seconds.",
            ),
        )

        runtime.sameServerErrorRefreshVideoKey = runtime.currentPlaybackVideoIdentityKey()
        runtime.sameServerErrorRefreshTriedUrls.add(embedUrl)
        assertFalse(
            runtime.shouldAttemptSameServerRefreshOnError(
                activeEmbed = embedUrl,
                wasInitialLoadCompleted = true,
                message = "Stream connection reset",
            ),
        )

        // Switching to another episode clears per-episode playback/refresh state cleanly.
        runtime.activeVideoId = "tmdb:99999999:1:2"
        assertFalse(runtime.hasStartedPlaybackForCurrentVideo())
        assertTrue(
            runtime.shouldAttemptSameServerRefreshOnError(
                activeEmbed = embedUrl,
                wasInitialLoadCompleted = true,
                message = "Stream connection reset",
            ),
        )

        // When playback was active on a video and all backup servers fail on a timeout, don't surface
        // the misleading cold-start "The source did not start within 15 seconds." error.
        runtime.markPlaybackStartedInCurrentSession()
        runtime.initialLoadCompleted = false
        runtime.sameServerErrorRefreshTriedUrls.add(embedUrl)
        runtime.triedVortexServers.addAll(VortexServers.priorityOrder)
        assertTrue(runtime.tryFallbackToNextVortexServerAfterError("The source did not start within 15 seconds."))
        runtime.vortexExtractionJob?.join()

        assertFalse(runtime.midPlaybackRecoveryActive)
        val finalError = requireNotNull(runtime.errorMessage)
        assertFalse(finalError.contains("did not start within", ignoreCase = true))
        assertTrue(finalError.contains("interrupted", ignoreCase = true))
    }

    @Test
    fun nativeBridgesUseValidHttp408ReconnectOption() {
        val paths = listOf(
            "desktopMain/native/windows/player_bridge.cpp",
            "desktopMain/native/macos/player_bridge.mm",
        )
        for (rel in paths) {
            val file = listOf(
                File("src/$rel"),
                File("composeApp/src/$rel"),
            ).firstOrNull { it.isFile }
            if (file != null) {
                val text = file.readText()
                assertFalse(text.contains("%23%408"), "Found broken %23%408 reconnect code in ${file.path}")
                assertTrue(
                    text.contains("reconnect_on_http_error=408,429,500,502,503,504"),
                    "Expected valid HTTP 408 reconnect option in ${file.path}",
                )
            }
        }
    }

    @Test
    fun effectiveStreamManifestProvidesFallbackForEnabledPenguPlayAddon() {
        assertTrue(isPenguPlayManifestUrl("https://pengu.uk/manifest.json"))
        assertTrue(isPenguPlayManifestUrl("https://sub.pengu.uk/u/abc/manifest.json"))
        assertFalse(isPenguPlayManifestUrl("https://evilpengu.uk/manifest.json"))

        val pendingPengu = ManagedAddon(
            manifestUrl = "https://pengu.uk/u/testuser/manifest.json",
            enabled = true,
            manifest = null,
            errorMessage = "timeout",
        )
        val fallbackManifest = pendingPengu.effectiveStreamManifest()
        assertNotNull(fallbackManifest)
        assertTrue(fallbackManifest.idPrefixes.contains("tt"))
        assertTrue(fallbackManifest.types.containsAll(listOf("movie", "series")))

        val disabledPengu = pendingPengu.copy(enabled = false)
        assertNull(disabledPengu.effectiveStreamManifest())

        val otherPendingAddon = ManagedAddon(
            manifestUrl = "https://other.example/manifest.json",
            enabled = true,
            manifest = null,
        )
        assertNull(otherPendingAddon.effectiveStreamManifest())

        assertTrue(listOf(pendingPengu).streamAddonsSignature().endsWith(":true"))
    }

    @Test
    fun resolveCompatibleAddonStreamTargetsMapsParentImdbForNonImdbVideoIds() = runBlocking {
        val penguManifest = AddonManifest(
            id = "org.pengu.play",
            name = "PenguPlay",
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
            transportUrl = "https://pengu.uk/u/testuser/manifest.json",
        )
        val penguAddon = ManagedAddon(
            manifestUrl = "https://pengu.uk/u/testuser/manifest.json",
            enabled = true,
            manifest = penguManifest,
        )

        val tmdbTargets = resolveCompatibleAddonStreamTargets(
            addons = listOf(penguAddon),
            type = "series",
            videoId = "tmdb:1399:1:2",
            parentMetaId = "tt0944947",
            season = 1,
            episode = 2,
        )
        assertEquals(1, tmdbTargets.size)
        assertEquals("series", tmdbTargets.first().streamType)
        assertEquals("tt0944947:1:2", tmdbTargets.first().streamVideoId)

        val animeTargets = resolveCompatibleAddonStreamTargets(
            addons = listOf(penguAddon),
            type = "anime",
            videoId = "anilist:21",
            parentMetaId = "tt0388629",
            season = 1,
            episode = 10,
        )
        assertEquals(1, animeTargets.size)
        assertEquals("series", animeTargets.first().streamType)
        assertEquals("tt0388629:1:10", animeTargets.first().streamVideoId)
    }

    @Test
    fun canStartResolvedMediaRejectsHtmlAndAllowsConfiguredTransientFallback() = runBlocking {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/bad.m3u8") { ex ->
            val body = "<html>blocked</html>".toByteArray()
            ex.responseHeaders.add("Content-Type", "text/html; charset=utf-8")
            ex.sendResponseHeaders(200, body.size.toLong())
            ex.responseBody.use { it.write(body) }
        }
        server.createContext("/flaky.m3u8") { ex ->
            val body = "temporarily unavailable".toByteArray()
            ex.sendResponseHeaders(503, body.size.toLong())
            ex.responseBody.use { it.write(body) }
        }
        server.createContext("/good.m3u8") { ex ->
            val body = "#EXTM3U\n#EXT-X-VERSION:3\n".toByteArray()
            ex.responseHeaders.add("Content-Type", "application/vnd.apple.mpegurl")
            ex.sendResponseHeaders(206, body.size.toLong())
            ex.responseBody.use { it.write(body) }
        }
        server.start()
        try {
            val base = "http://127.0.0.1:${server.address.port}"
            assertFalse(
                canStartResolvedMedia(
                    VortexExtractedMedia(url = "$base/bad.m3u8", streamType = "hls", embedUrl = "$base/bad"),
                    allowOnProbeTimeout = true,
                ),
            )
            assertFalse(
                canStartResolvedMedia(
                    VortexExtractedMedia(url = "$base/flaky.m3u8", streamType = "hls", embedUrl = "$base/flaky"),
                    allowOnProbeTimeout = false,
                ),
            )
            assertTrue(
                canStartResolvedMedia(
                    VortexExtractedMedia(url = "$base/flaky.m3u8", streamType = "hls", embedUrl = "$base/flaky"),
                    allowOnProbeTimeout = true,
                ),
            )
            assertTrue(
                canStartResolvedMedia(
                    VortexExtractedMedia(url = "$base/good.m3u8", streamType = "hls", embedUrl = "$base/good"),
                    allowOnProbeTimeout = false,
                ),
            )
        } finally {
            server.stop(0)
        }
    }

    @Test
    fun companionQuickActionsIncludeFullscreenAndDownloadOnDesktop() {
        assertEquals(
            listOf(CompanionQuickAction.Servers, CompanionQuickAction.Download, CompanionQuickAction.Fullscreen),
            resolveCompanionQuickActions(hasShare = false, hasDownload = true, hasFullscreen = true),
        )
        assertEquals(
            listOf(CompanionQuickAction.Servers, CompanionQuickAction.Share),
            resolveCompanionQuickActions(hasShare = true, hasDownload = false, hasFullscreen = false),
        )
    }
}
