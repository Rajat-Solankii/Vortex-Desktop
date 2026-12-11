package com.nuvio.app.features.addons

import com.nuvio.app.features.vortex.AnilumosAnimeBackend
import io.ktor.http.decodeURLPart
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.add
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray

internal const val VORTEX_CINEMETA = "https://v3-cinemeta.strem.io/manifest.json"
internal const val VORTEX_ANIME = "https://vortex-anilist.invalid/manifest.json"

internal object VortexAnimeAddon {
    private const val base = "https://vortex-anilist.invalid/"

    private val manifestJson: String by lazy {
        val season = AnilumosAnimeBackend.currentAnimeSeason()
        val nextSeason = AnilumosAnimeBackend.nextAnimeSeason()
        fun seasonLabel(pair: Pair<String, Int>) =
            pair.first.lowercase().replaceFirstChar { it.uppercase() } + " " + pair.second

        buildJsonObject {
            put("id", "local.vortex.anilist")
            put("version", "1.0.0")
            put("name", "AniList")
            put("description", "Vortex anime catalog powered by AniList, Konoha CDN & AniZip")
            putJsonArray("resources") {
                add("catalog")
                addJsonObject {
                    put("name", "meta")
                    putJsonArray("types") { add("series"); add("movie"); add("anime") }
                    putJsonArray("idPrefixes") { add("anilist:") }
                }
            }
            putJsonArray("types") { add("series"); add("movie"); add("anime") }
            putJsonArray("idPrefixes") { add("anilist:") }
            putJsonArray("catalogs") {
                addJsonObject {
                    put("type", "series")
                    put("id", "vortex.anime")
                    put("name", "Trending Anime")
                    putJsonArray("extra") {
                        addJsonObject { put("name", "search") }
                        addJsonObject {
                            put("name", "genre")
                            putJsonArray("options") { AnilumosAnimeBackend.GENRES.forEach(::add) }
                        }
                        addJsonObject { put("name", "skip") }
                    }
                }
                addJsonObject {
                    put("type", "series")
                    put("id", "vortex.anime_popular")
                    put("name", "Popular Anime")
                    putJsonArray("extra") {
                        addJsonObject {
                            put("name", "genre")
                            putJsonArray("options") { AnilumosAnimeBackend.GENRES.forEach(::add) }
                        }
                        addJsonObject { put("name", "skip") }
                    }
                }
                addJsonObject {
                    put("type", "series")
                    put("id", "vortex.anime_airing")
                    put("name", "Airing Anime")
                    putJsonArray("extra") {
                        addJsonObject { put("name", "skip") }
                    }
                }
                addJsonObject {
                    put("type", "series")
                    put("id", "vortex.anime_season")
                    put("name", "This Season · ${seasonLabel(season)}")
                    putJsonArray("extra") {
                        addJsonObject { put("name", "skip") }
                    }
                }
                addJsonObject {
                    put("type", "series")
                    put("id", "vortex.anime_upcoming")
                    put("name", "Coming Next · ${seasonLabel(nextSeason)}")
                    putJsonArray("extra") {
                        addJsonObject { put("name", "skip") }
                    }
                }
                addJsonObject {
                    put("type", "series")
                    put("id", "vortex.anime_top_rated")
                    put("name", "Top Rated Anime")
                    putJsonArray("extra") {
                        addJsonObject {
                            put("name", "genre")
                            putJsonArray("options") { AnilumosAnimeBackend.GENRES.forEach(::add) }
                        }
                        addJsonObject { put("name", "skip") }
                    }
                }
                addJsonObject {
                    put("type", "movie")
                    put("id", "vortex.anime_movies")
                    put("name", "Anime Movies")
                    putJsonArray("extra") {
                        addJsonObject { put("name", "search") }
                        addJsonObject { put("name", "skip") }
                    }
                }
            }
        }.toString()
    }

    suspend fun response(url: String): String? {
        if (!url.startsWith(base)) return null
        if (url == VORTEX_ANIME) return manifestJson
        val parts = url.removePrefix(base).removeSuffix(".json").split('/', limit = 4)
        require(parts.size >= 3) { "Invalid AniList add-on route" }
        val (resource, type, resourceId) = parts
        if (resource == "meta") {
            val decoded = resourceId.decodeURLPart()
            val id = decoded.removePrefix("anilist:").substringBefore(':').toIntOrNull()
                ?: error("Invalid AniList title ID")
            return AnilumosAnimeBackend.meta("anilist:$id").toString()
        }
        require(resource == "catalog") { "Unsupported AniList resource" }
        val extras = parts.getOrNull(3).orEmpty().split('&').mapNotNull { entry ->
            val index = entry.indexOf('=')
            if (index < 0) null else entry.take(index) to entry.drop(index + 1).decodeURLPart()
        }.toMap()
        val effectiveCatalogId = if (type == "movie" && resourceId == "vortex.anime") {
            "vortex.anime_movies"
        } else {
            resourceId
        }
        val skip = extras["skip"]?.toIntOrNull()?.coerceAtLeast(0) ?: 0
        return AnilumosAnimeBackend.catalog(
            catalogId = effectiveCatalogId,
            skip = skip,
            genre = extras["genre"],
            search = extras["search"],
        ).toString()
    }
}
