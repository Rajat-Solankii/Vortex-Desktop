package com.nuvio.app.features.vortex

import com.nuvio.app.features.addons.VortexPlaybackAddon
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class VortexServersAndRaceTest {

    @Test
    fun `priorityOrder matches Android active movie and series servers`() {
        assertEquals(listOf(VortexServer.SERVER2, VortexServer.SERVER1), VortexServers.priorityOrder)
    }

    @Test
    fun `embed URLs are recognised and target parsing reverses all 7 servers`() {
        val movieTarget = VortexEmbedTarget(tmdbId = 1726, isSeries = false)
        val tvTarget = VortexEmbedTarget(tmdbId = 1399, isSeries = true, season = 2, episode = 5)
        for (server in VortexServer.entries) {
            val movieUrl = server.embedUrl(movieTarget)
            val tvUrl = server.embedUrl(tvTarget)
            assertTrue(VortexServers.isEmbedUrl(movieUrl), server.name)
            assertTrue(VortexServers.isEmbedUrl(tvUrl), server.name)
            assertEquals(movieTarget, VortexServers.targetForUrl(movieUrl), server.name)
            assertEquals(tvTarget, VortexServers.targetForUrl(tvUrl), server.name)
        }
        assertFalse(VortexServers.isEmbedUrl("https://cdn.example.com/video.mp4"))
        assertEquals(2, VortexServers.sourcesFor(movieTarget).size)
    }

    @Test
    fun `videoIds parse into embed targets and resolveTarget works without TMDB key`() = runTest {
        assertEquals(
            VortexEmbedTarget(tmdbId = 1399, isSeries = true, season = 3, episode = 4),
            VortexServers.targetFromVideoId("tmdb:1399:3:4", "series"),
        )
        assertEquals(
            VortexEmbedTarget(tmdbId = 550, isSeries = false),
            VortexServers.targetFromVideoId("tmdb:550", "movie"),
        )
        assertNull(VortexServers.targetFromVideoId("tt0137523", "movie"))

        val resolved = VortexServers.resolveTarget(
            videoId = "tmdb:27205",
            parentMetaId = null,
            type = "movie",
            season = null,
            episode = null,
        )
        assertEquals(VortexEmbedTarget(tmdbId = 27205, isSeries = false), resolved)
    }

    @Test
    fun `instantStreamsFor produces two movie-series servers and six anime servers`() {
        val seriesStreams = VortexBuiltinAddon.instantStreamsFor(
            type = "series",
            videoId = "tmdb:1399:2:5",
            parentMetaId = "tmdb:1399",
            season = 2,
            episode = 5,
        )
        assertEquals(2, seriesStreams.size)
        assertEquals("Vortex Server 1", seriesStreams.first().name)
        assertEquals("Vortex Server 2", seriesStreams.last().name)

        val animeStreams = VortexBuiltinAddon.instantStreamsFor(
            type = "series",
            videoId = "anilist:21:1:10",
            parentMetaId = "anilist:21",
            season = 1,
            episode = 10,
        )
        assertEquals(6, animeStreams.size)
        assertTrue(animeStreams.first().url?.startsWith("anilumos://") == true)
    }

    @Test
    fun `player lists Android server choices without resolving each source`() = runTest {
        val streams = VortexPlaybackAddon.playerSources("series", "tmdb:1399:2:5", 2, 5)
        assertEquals(
            listOf(
                "https://rozgarlelo.modiplay.xyz/embed/tmdb/tv?id=1399&s=2&e=5",
                "https://nxsha.space/embed/tv/1399/2/5",
            ),
            streams.map { it.url },
        )
    }

    @Test
    fun `adShield blocks ad domains and off-site navigation while allowing embed hosts`() {
        assertTrue(VortexAdShield.isAdUrl("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js"))
        assertTrue(VortexAdShield.isAdUrl("https://video.example/popup.js"))
        assertFalse(VortexAdShield.isAdUrl("https://vidrock.net/embed/movie/550"))
        assertTrue(VortexAdShield.shouldBlockNavigation("market://details?id=x", "vidrock.net"))
        assertTrue(VortexAdShield.shouldBlockNavigation("https://random-casino.example/", "vidrock.net"))
        assertFalse(VortexAdShield.shouldBlockNavigation("https://vidrock.net/embed/tv/1/1/1", "vidrock.net"))
    }

    @Test
    fun `raceInPriorityOrder starts next immediately when lead fails and cancels losers on win`() = runTest {
        assertNull(raceInPriorityOrder<String>(emptyList(), staggerMs = 50L) { it })

        val started = mutableListOf<String>()
        val winner = raceInPriorityOrder(
            candidates = listOf("slow-fail", "fast-win", "never-needed"),
            staggerMs = 5_000L,
            leadHeadStartMs = 5_000L,
        ) { candidate ->
            started += candidate
            when (candidate) {
                "slow-fail" -> {
                    delay(10L)
                    null
                }
                "fast-win" -> {
                    delay(15L)
                    "ok"
                }
                else -> {
                    delay(500L)
                    "late"
                }
            }
        }
        assertEquals("ok", winner)
        assertEquals(listOf("slow-fail", "fast-win"), started)
    }
}
