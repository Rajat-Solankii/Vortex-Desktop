package com.nuvio.app.features.vortex

import com.nuvio.app.features.addons.CatalogDiskCache
import com.nuvio.app.features.addons.PenguPlaySource
import com.nuvio.app.features.addons.VORTEX_ANIME
import com.nuvio.app.features.addons.VORTEX_CINEMETA
import com.nuvio.app.features.addons.VORTEX_PLAYBACK
import com.nuvio.app.features.details.MetaDetailsParser
import com.nuvio.app.features.details.MetaDetailsRepository
import com.nuvio.app.features.streams.StreamItem
import com.nuvio.app.features.streams.StreamParser
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class CatalogCacheAndPenguPlayTest {

    @Test
    fun `CatalogDiskCache checks cacheability, skips empty metas, and round-trips entries`() {
        CatalogDiskCache.clearMemoryForTest()
        assertTrue(CatalogDiskCache.isCacheable("https://vortex-anilist.invalid/catalog/series/vortex.anime.json"))
        assertFalse(CatalogDiskCache.isCacheable("https://vortex-anilist.invalid/catalog/series/vortex.anime/search=naruto.json"))
        assertFalse(CatalogDiskCache.isCacheable("https://example/catalog/movie/vortex.for_you.json"))

        val emptyUrl = "https://vortex-anilist.invalid/catalog/series/vortex.test_empty.json"
        CatalogDiskCache.put(emptyUrl, """{"metas":[]}""")
        assertNull(CatalogDiskCache.get(emptyUrl))

        val validUrl = "https://vortex-anilist.invalid/catalog/series/vortex.test_valid_${System.nanoTime()}.json"
        val body = """{"metas":[{"id":"anilist:1","type":"series","name":"Cowboy Bebop"}]}"""
        CatalogDiskCache.put(validUrl, body)
        val cached = CatalogDiskCache.get(validUrl)
        assertNotNull(cached)
        assertEquals(body, cached.second)
        assertTrue(CatalogDiskCache.isFresh(cached))
    }

    @Test
    fun `PenguPlaySource normalizes URLs and filters promo and root mp4 streams`() {
        assertEquals("https://pengu.uk/u/abc/manifest.json", PenguPlaySource.normalizeManifestUrl("stremio://pengu.uk/u/abc"))
        assertEquals("https://pengu.uk/manifest.json", PenguPlaySource.normalizeManifestUrl("pengu.uk"))
        assertNull(PenguPlaySource.normalizeManifestUrl("https://evil.example/pengu.uk/manifest.json"))

        val promoClip = StreamItem(
            name = "Sign in required",
            url = "https://pengu.uk/signin.mp4",
            addonName = "PenguPlay",
            addonId = PenguPlaySource.ADDON_ID,
        )
        val donateEntry = StreamItem(
            name = "Support the project",
            externalUrl = "https://ko-fi.com/pengu",
            addonName = "PenguPlay",
            addonId = PenguPlaySource.ADDON_ID,
        )
        val realStream = StreamItem(
            name = "1080p",
            url = "https://cdn.pengu.uk/streams/movie.mp4",
            addonName = "PenguPlay",
            addonId = PenguPlaySource.ADDON_ID,
        )
        assertTrue(PenguPlaySource.isPromoStream(PenguPlaySource.ADDON_ID, promoClip))
        assertTrue(PenguPlaySource.isPromoStream(PenguPlaySource.ADDON_ID, donateEntry))
        assertFalse(PenguPlaySource.isPromoStream(PenguPlaySource.ADDON_ID, realStream))

        val parsed = StreamParser.parse(
            payload = """
                {
                  "streams": [
                    {"name":"Sign in","url":"https://pengu.uk/signin.mp4"},
                    {"name":"Donate on Ko-Fi","url":"https://cdn.pengu.uk/donate.mp4"},
                    {"name":"1080p","url":"https://cdn.pengu.uk/streams/movie.mp4"}
                  ]
                }
            """.trimIndent(),
            addonName = "PenguPlay",
            addonId = PenguPlaySource.ADDON_ID,
        )
        assertEquals(listOf("1080p"), parsed.map { it.name })
    }

    @Test
    fun `MetaDetailsParser parses networks, studios, released, and moreLikeThis`() {
        val meta = MetaDetailsParser.parse(
            """
            {
              "meta": {
                "id": "anilist:21",
                "type": "series",
                "name": "One Piece",
                "released": "1999-10-20T00:00:00.000Z",
                "networks": [{"name": "Fuji TV", "id": 1}],
                "productionCompanies": [{"name": "Toei Animation"}],
                "moreLikeThis": [
                  {"id": "anilist:20", "type": "series", "name": "Naruto", "poster": "https://img/naruto.jpg"}
                ]
              }
            }
            """.trimIndent(),
        )
        assertEquals("1999-10-20T00:00:00.000Z", meta.released)
        assertEquals(listOf("Fuji TV"), meta.networks.map { it.name })
        assertEquals(listOf("Toei Animation"), meta.productionCompanies.map { it.name })
        assertEquals(listOf("Naruto"), meta.moreLikeThis.map { it.name })
        assertNull(meta.moreLikeThisSource)
    }

    @Test
    fun `default addon constants never reference watchvortex host`() {
        assertFalse(VORTEX_CINEMETA.contains("watchvortex", ignoreCase = true))
        assertFalse(VORTEX_ANIME.contains("watchvortex", ignoreCase = true))
        assertFalse(VORTEX_PLAYBACK.contains("watchvortex", ignoreCase = true))
        assertTrue(MetaDetailsRepository::class != null)
    }
}
