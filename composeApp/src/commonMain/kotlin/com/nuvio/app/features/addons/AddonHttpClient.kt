package com.nuvio.app.features.addons

import kotlinx.coroutines.CancellationException

internal suspend fun fetchAddonResponseText(
    url: String,
    forceRefresh: Boolean = false,
): String {
    val isCacheableBuiltinOrCinemeta = CatalogDiskCache.isCacheable(url) && (
        url.startsWith("https://vortex-anilist.invalid/") ||
            url.startsWith("https://v3-cinemeta.strem.io/")
        )

    if (isCacheableBuiltinOrCinemeta) {
        val cached = CatalogDiskCache.get(url)
        if (!forceRefresh && cached != null && CatalogDiskCache.isFresh(cached)) {
            return cached.second
        }
        return try {
            val fresh = VortexAnimeAddon.response(url)
                ?: VortexPlaybackAddon.response(url)
                ?: if (forceRefresh) {
                    httpGetTextWithHeaders(url = url, headers = mapOf("Cache-Control" to "no-cache"))
                } else {
                    httpGetText(url)
                }
            CatalogDiskCache.put(url, fresh)
            fresh
        } catch (error: CancellationException) {
            throw error
        } catch (error: Throwable) {
            cached?.second ?: throw error
        }
    }

    return VortexAnimeAddon.response(url) ?: VortexPlaybackAddon.response(url) ?: if (forceRefresh) {
        httpGetTextWithHeaders(
            url = url,
            headers = mapOf("Cache-Control" to "no-cache"),
        )
    } else {
        httpGetText(url)
    }
}
