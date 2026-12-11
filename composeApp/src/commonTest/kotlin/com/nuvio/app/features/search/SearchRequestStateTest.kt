package com.nuvio.app.features.search

import com.nuvio.app.features.addons.AddonCatalog
import com.nuvio.app.features.addons.AddonExtraProperty
import com.nuvio.app.features.addons.AddonManifest
import com.nuvio.app.features.addons.AddonResource
import com.nuvio.app.features.addons.ManagedAddon
import com.nuvio.app.features.addons.VORTEX_ANIME
import com.nuvio.app.features.addons.VORTEX_CINEMETA
import com.nuvio.app.features.home.MetaPreview
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class SearchRequestStateTest {
    @Test
    fun `matching request reuses completed state`() {
        assertTrue(
            canReuseRequestState(
                forceRefresh = false,
                requestKey = "query:addons:settings",
                cachedRequestKey = "query:addons:settings",
            ),
        )
    }

    @Test
    fun `changed or forced request reloads state`() {
        assertFalse(
            canReuseRequestState(
                forceRefresh = false,
                requestKey = "new-query",
                cachedRequestKey = "old-query",
            ),
        )
        assertFalse(
            canReuseRequestState(
                forceRefresh = true,
                requestKey = "same-query",
                cachedRequestKey = "same-query",
            ),
        )
    }

    @Test
    fun `preferred discover catalog is restored ahead of current fallback`() {
        val fallback = discoverCatalog(key = "fallback", type = "movie")
        val preferred = discoverCatalog(key = "preferred", type = "series")

        val selected = resolveDiscoverCatalog(
            sources = listOf(fallback, preferred),
            preferredCatalogKey = preferred.key,
            currentCatalogKey = fallback.key,
        )

        assertEquals(preferred, selected)
    }

    @Test
    fun `current discover catalog remains when preference is unavailable`() {
        val current = discoverCatalog(key = "current", type = "movie")

        val selected = resolveDiscoverCatalog(
            sources = listOf(discoverCatalog(key = "first", type = "movie"), current),
            preferredCatalogKey = "unavailable",
            currentCatalogKey = current.key,
        )

        assertEquals(current, selected)
    }

    @Test
    fun `unresolved addon stays loading before surfacing manifest failure`() {
        val pendingAddon = ManagedAddon(
            manifestUrl = "https://pending.example/manifest.json",
            isRefreshing = true,
        )
        val failedAddon = pendingAddon.copy(
            isRefreshing = false,
            errorMessage = "Timed out",
        )

        try {
            SearchRepository.reset()
            SearchRepository.search(query = "movie", addons = listOf(pendingAddon))
            SearchRepository.refreshDiscover(addons = listOf(pendingAddon))

            assertTrue(SearchRepository.uiState.value.isLoading)
            assertEquals(null, SearchRepository.uiState.value.emptyStateReason)
            assertTrue(SearchRepository.discoverUiState.value.isLoading)
            assertEquals(null, SearchRepository.discoverUiState.value.emptyStateReason)

            SearchRepository.search(query = "movie", addons = listOf(failedAddon))
            SearchRepository.refreshDiscover(addons = listOf(failedAddon))

            assertFalse(SearchRepository.uiState.value.isLoading)
            assertEquals(SearchEmptyStateReason.RequestFailed, SearchRepository.uiState.value.emptyStateReason)
            assertEquals("Timed out", SearchRepository.uiState.value.errorMessage)
            assertFalse(SearchRepository.discoverUiState.value.isLoading)
            assertEquals(
                DiscoverEmptyStateReason.RequestFailed,
                SearchRepository.discoverUiState.value.emptyStateReason,
            )
            assertEquals("Timed out", SearchRepository.discoverUiState.value.errorMessage)
        } finally {
            SearchRepository.reset()
        }
    }

    @Test
    fun `discover defaults to combined All catalog spanning movie series and anime without type filter`() {
        val cinemeta = ManagedAddon(
            manifestUrl = VORTEX_CINEMETA,
            manifest = AddonManifest(
                id = "cinemeta",
                name = "Cinemeta",
                description = "",
                version = "1.0.0",
                resources = listOf(AddonResource(name = "catalog", types = listOf("movie", "series"))),
                types = listOf("movie", "series"),
                catalogs = listOf(
                    AddonCatalog(
                        type = "movie",
                        id = "top",
                        name = "Popular",
                        extra = listOf(AddonExtraProperty(name = "genre", options = listOf("Action", "Sci-Fi"))),
                    ),
                    AddonCatalog(
                        type = "series",
                        id = "top",
                        name = "Popular",
                        extra = listOf(AddonExtraProperty(name = "genre", options = listOf("Drama", "Sci-Fi"))),
                    ),
                ),
                transportUrl = VORTEX_CINEMETA,
            ),
        )
        val anime = ManagedAddon(
            manifestUrl = VORTEX_ANIME,
            manifest = AddonManifest(
                id = "anilist",
                name = "AniList",
                description = "",
                version = "1.0.0",
                resources = listOf(AddonResource(name = "catalog", types = listOf("series"))),
                types = listOf("series"),
                catalogs = listOf(
                    AddonCatalog(
                        type = "series",
                        id = "vortex.anime",
                        name = "Trending Anime",
                        extra = listOf(AddonExtraProperty(name = "genre", options = listOf("Action", "Fantasy"))),
                    ),
                ),
                transportUrl = VORTEX_ANIME,
            ),
        )

        try {
            SearchRepository.reset()
            SearchRepository.refreshDiscover(addons = listOf(cinemeta, anime))

            val state = SearchRepository.discoverUiState.value
            assertTrue(state.typeOptions.isEmpty())
            assertNull(state.selectedType)
            assertEquals(ALL_DISCOVER_CATALOG_KEY, state.selectedCatalogKey)
            assertTrue(state.selectedCatalog?.isAllCombined == true)
            assertEquals(
                listOf(
                    ALL_DISCOVER_CATALOG_KEY,
                    "cinemeta:movie:top",
                    "cinemeta:series:top",
                    "anilist:series:vortex.anime",
                ),
                state.catalogOptions.map(DiscoverCatalogOption::key),
            )
            assertEquals(listOf("Action", "Sci-Fi", "Drama", "Fantasy"), state.genreOptions)
        } finally {
            SearchRepository.reset()
        }
    }

    @Test
    fun `round robin discover items interleaves and deduplicates across types`() {
        val m1 = MetaPreview(id = "tt1", type = "movie", name = "M1")
        val m2 = MetaPreview(id = "tt2", type = "movie", name = "M2")
        val s1 = MetaPreview(id = "tt3", type = "series", name = "S1")
        val a1 = MetaPreview(id = "anilist:1", type = "series", name = "A1")

        val merged = roundRobinDiscoverItems(listOf(listOf(m1, m2), listOf(s1, m1), listOf(a1)))

        assertEquals(listOf(m1, s1, a1, m2), merged)
    }

    @Test
    fun `pending addon settles to catalog capability empty states`() {
        val loadedAddon = ManagedAddon(
            manifestUrl = "https://loaded.example/manifest.json",
            manifest = AddonManifest(
                id = "loaded",
                name = "Loaded",
                description = "",
                version = "1.0.0",
                resources = listOf(AddonResource(name = "meta", types = listOf("movie"))),
                types = listOf("movie"),
                catalogs = emptyList(),
                transportUrl = "https://loaded.example/manifest.json",
            ),
        )
        val pendingAddon = ManagedAddon(
            manifestUrl = "https://pending.example/manifest.json",
            isRefreshing = true,
        )
        val failedAddon = pendingAddon.copy(
            isRefreshing = false,
            errorMessage = "Timed out",
        )

        try {
            SearchRepository.reset()
            SearchRepository.search(query = "movie", addons = listOf(loadedAddon, pendingAddon))
            SearchRepository.refreshDiscover(addons = listOf(loadedAddon, pendingAddon))

            assertTrue(SearchRepository.uiState.value.isLoading)
            assertTrue(SearchRepository.discoverUiState.value.isLoading)

            SearchRepository.search(query = "movie", addons = listOf(loadedAddon, failedAddon))
            SearchRepository.refreshDiscover(addons = listOf(loadedAddon, failedAddon))

            assertFalse(SearchRepository.uiState.value.isLoading)
            assertEquals(SearchEmptyStateReason.NoSearchCatalogs, SearchRepository.uiState.value.emptyStateReason)
            assertFalse(SearchRepository.discoverUiState.value.isLoading)
            assertEquals(
                DiscoverEmptyStateReason.NoDiscoverCatalogs,
                SearchRepository.discoverUiState.value.emptyStateReason,
            )
        } finally {
            SearchRepository.reset()
        }
    }

    private fun discoverCatalog(key: String, type: String): DiscoverCatalogOption =
        DiscoverCatalogOption(
            key = key,
            addonName = "Addon",
            manifestUrl = "https://example.com/manifest.json",
            type = type,
            catalogId = key,
            catalogName = key,
        )
}
