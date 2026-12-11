package com.nuvio.app.features.vortex

import com.nuvio.app.features.addons.httpRequestRaw
import kotlinx.coroutines.test.runTest
import java.net.ServerSocket
import kotlin.system.measureTimeMillis
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.add
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class VortexExtractorAndAnimeTest {

    @Test
    fun `parseDirectMediaFromHtml extracts window masterPlaylist block and subtitles`() {
        val html = """
            <html><body>
            <script>
              window.masterPlaylist = {
                params: { 'token': 'abc123', 'expires': '1799999999' },
                url: 'https://vixsrc.to/playlist/550'
              };
            </script>
            <track src="https://cdn.example/subs/en.vtt" label="English" />
            </body></html>
        """.trimIndent()

        val extracted = VortexMediaExtractor.parseDirectMediaFromHtml(
            embedUrl = "https://vixsrc.to/embed/movie/550",
            html = html,
        )
        assertNotNull(extracted)
        assertEquals("https://vixsrc.to/playlist/550?token=abc123&expires=1799999999&h=1", extracted.url)
        assertEquals("hls", extracted.streamType)
        assertEquals(1, extracted.subtitles.size)
        assertEquals("en", extracted.subtitles.single().language)
    }

    @Test
    fun `parseProxyServerCandidates ranks primary CDNs before fallback frames`() {
        val html = """
            <div class="srv" data-platform="earnvids" data-code="c4"></div>
            <div class="srv" data-platform="filesunny" data-code="c1"></div>
            <div class="srv" data-platform="vidara" data-code="c2"></div>
            <iframe id="playerFrame" src="/proxy.php?p=vidrift&c=c3"></iframe>
        """.trimIndent()

        val candidates = VortexMediaExtractor.parseProxyServerCandidates(
            embedUrl = "https://rozgarlelo.modiplay.xyz/embed/tmdb/movie?id=550",
            outerHtml = html,
        )
        assertEquals(listOf("filesunny", "vidara", "vidrift", "earnvids"), candidates.map { it.platform })
    }

    @Test
    fun `parseProxyPlayerHtml extracts directSrc with SEG_REF headers`() = runTest {
        val proxyHtml = """
            <script>
              var SEG_REF = "https://filesunny.example/embed/abc";
              var directSrc = "https://cdn.filesunny.example/stream/master.txt?t=1";
            </script>
        """.trimIndent()

        val extracted = VortexMediaExtractor.parseProxyPlayerHtml(
            embedUrl = "https://rozgarlelo.modiplay.xyz/embed/tmdb/movie?id=550",
            proxyUrl = "https://rozgarlelo.modiplay.xyz/proxy.php?p=filesunny&c=1",
            proxyHtml = proxyHtml,
            verifyOnline = false,
        )
        assertNotNull(extracted)
        assertEquals("https://cdn.filesunny.example/stream/master.txt?t=1", extracted.url)
        assertEquals("https://filesunny.example/embed/abc", extracted.headers["Referer"])
        assertEquals("https://filesunny.example", extracted.headers["Origin"])
        assertEquals("hls", extracted.streamType)
    }

    @Test
    fun `desktop sniffer JSON parser constructs VortexExtractedMedia`() {
        val raw = """{"url":"https://cdn.nxsha.space/hls/master.m3u8","headers":{"Referer":"https://nxsha.space/","Origin":"https://nxsha.space","User-Agent":"Mozilla/5.0"},"streamType":"hls"}"""
        val media = VortexPlatformSniffer.parseSnifferResultJson("https://nxsha.space/embed/movie/550", raw)
        assertNotNull(media)
        assertEquals("https://cdn.nxsha.space/hls/master.m3u8", media.url)
        assertEquals("hls", media.streamType)
        assertEquals("https://nxsha.space/", media.headers["Referer"])
        assertEquals(VortexServer.SERVER1, media.server)
        assertNull(VortexPlatformSniffer.parseSnifferResultJson("https://nxsha.space/embed/movie/550", "{}"))
    }

    @Test
    fun `AnilumosAnimeBackend parses targets, deduplicates seasons, and parses AnimeHeaven html`() {
        val target = AnilumosAnimeBackend.parseAnilistTarget(
            videoId = "anilist:21:1:1071",
            parentMetaId = "anilist:21",
        )
        assertEquals(AnilumosAnimeBackend.AnilumosTarget(21, 1071), target)
        assertEquals(
            "Vortex Anime Server 1 · Multi-Language",
            AnilumosAnimeBackend.displayNameForStreamUrl("anilumos://vortex2/21/1/multi"),
        )
        assertEquals(5, AnilumosAnimeBackend.fallbackCandidatesFor("anilumos://vortex2/21/1/multi").size)

        fun animeEntry(id: Int, year: Int, prequelId: Int? = null): JsonObject = buildJsonObject {
            put("id", id)
            put("format", "TV")
            put("seasonYear", year)
            putJsonObject("relations") {
                putJsonArray("edges") {
                    if (prequelId != null) {
                        addJsonObject {
                            put("relationType", "PREQUEL")
                            putJsonObject("node") {
                                put("id", prequelId)
                                put("type", "ANIME")
                                put("format", "TV")
                            }
                        }
                    }
                }
            }
        }

        val deduped = AnilumosAnimeBackend.deduplicateAnimeCatalogEntries(
            listOf(animeEntry(200, 2023, prequelId = 100), animeEntry(100, 2020), animeEntry(300, 2024)),
        )
        assertEquals(listOf(100, 300), deduped.mapNotNull { it["id"]?.jsonPrimitive?.intOrNull })

        val searchHtml = """
            <div class="similarimg"><a href="anime.php?a1"><img alt="Frieren" /></a><div class="similarname"><a href="anime.php?a1">Frieren: Beyond Journey&#039;s End</a></div></div>
        """.trimIndent()
        val parsedSearch = AnilumosAnimeBackend.parseAnimeHeavenSearch(searchHtml)
        assertEquals(1, parsedSearch.size)
        assertEquals("anime.php?a1", parsedSearch.single().path)
        assertTrue(parsedSearch.single().title.contains("Frieren"))

        val epHtml = """<a onclick="gatea('abcd1234')"><div class="watch2">3</div></a>"""
        val eps = AnilumosAnimeBackend.parseAnimeHeavenEpisodes(epHtml)
        assertEquals(listOf(AnilumosAnimeBackend.AnimeHeavenEpisode(3, "abcd1234")), eps)

        val gateHtml = """<video><source src="https://cdn.animeheaven.me/v.mp4?abcd1234" type="video/mp4"></video>"""
        assertEquals(
            listOf("https://cdn.animeheaven.me/v.mp4?abcd1234"),
            AnilumosAnimeBackend.parseAnimeHeavenVideoUrls(gateHtml, "abcd1234"),
        )
    }

    @Test
    fun `parseProxyServerCandidates ranks vsembed ahead of iframe wrappers vidrift and earnvids`() {
        val html = """
            <div class="srv" data-platform="earnvids" data-code="c4"></div>
            <div class="srv" data-platform="vidrift" data-code="c3"></div>
            <iframe id="playerFrame" src="/proxy.php?p=vsembed&c=f2qd&noredirect=1"></iframe>
        """.trimIndent()
        val candidates = VortexMediaExtractor.parseProxyServerCandidates(
            embedUrl = "https://rozgarlelo.modiplay.xyz/embed/tmdb/movie?id=27205",
            outerHtml = html,
        )
        assertEquals(listOf("vsembed", "vidrift", "earnvids"), candidates.map { it.platform })
    }

    @Test
    fun `httpRequestRaw with bounded requestTimeoutMs aborts stalled sockets quickly`() = runTest {
        ServerSocket(0).use { blackhole ->
            val acceptThread = Thread {
                runCatching { blackhole.accept().use { Thread.sleep(5_000L) } }
            }.apply { isDaemon = true; start() }
            val elapsedMs = measureTimeMillis {
                val failed = runCatching {
                    httpRequestRaw(
                        method = "GET",
                        url = "http://127.0.0.1:${blackhole.localPort}/hang",
                        headers = emptyMap(),
                        body = "",
                        requestTimeoutMs = 250L,
                    )
                }.isFailure
                assertTrue(failed)
            }
            assertTrue(elapsedMs < 3_000L, "Expected bounded timeout under 3000ms, got ${elapsedMs}ms")
            acceptThread.interrupt()
        }
    }
}
