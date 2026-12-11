package com.nuvio.app.features.taste

import co.touchlab.kermit.Logger
import com.nuvio.app.features.addons.httpGetText
import com.nuvio.app.features.addons.httpPostJson
import com.nuvio.app.features.tmdb.TmdbSettingsRepository
import io.ktor.http.encodeURLParameter
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import kotlin.math.abs

data class TasteCandidate(
    val id: Int,
    val type: String,
    val name: String,
    val poster: String?,
    val year: String?,
    val genreIds: List<Int> = emptyList(),
    val imdbId: String? = null,
    val genres: List<String> = emptyList(),
) {
    fun toPick() = TastePick(
        tmdbId = id,
        type = type,
        name = name,
        poster = poster,
        genreIds = genreIds,
        imdbId = imdbId,
        genres = genres,
    )

    fun toMetaPreview() = com.nuvio.app.features.home.MetaPreview(
        id = imdbId ?: "tmdb:$id",
        type = type,
        name = name,
        poster = poster,
        releaseInfo = year,
        genres = genres,
    )
}

/**
 * Taste candidate loading, search, and recommendations backed by Cinemeta (`v3-cinemeta.strem.io`)
 * and AniList (`graphql.anilist.co`), plus direct TMDB v3 API only when a user TMDB API key is
 * configured. Never contacts `api.watchvortex.me`.
 */
object TasteTmdb {
    private val log = Logger.withTag("TasteTmdb")
    private val json = Json { ignoreUnknownKeys = true }
    private const val CINEMETA_BASE = "https://v3-cinemeta.strem.io"
    private const val ANILIST_ENDPOINT = "https://graphql.anilist.co"
    private const val TMDB_BASE = "https://api.themoviedb.org/3"
    private const val TMDB_IMAGE_BASE = "https://image.tmdb.org/t/p"
    private const val MAX_SEEDS_FOR_SIMILAR = 6
    private const val MAX_RECOMMENDATION_CACHE_ENTRIES = 16

    private val starterCache = mutableMapOf<String, List<TasteCandidate>>()
    private val recommendationCacheLock = Mutex()
    private val recommendationCache = LinkedHashMap<String, List<TasteCandidate>>()

    fun clearRecommendationCache() {
        recommendationCache.clear()
    }

    /** Popular & top-rated titles across Cinemeta catalogs so the user gets rich choices immediately. */
    suspend fun starterCandidates(type: String): List<TasteCandidate> {
        starterCache[type]?.let { return it }
        val catalogType = if (type == "series") "series" else "movie"
        val genres = if (catalogType == "series") {
            listOf("Drama", "Sci-Fi", "Action", "Comedy")
        } else {
            listOf("Action", "Sci-Fi", "Thriller", "Comedy")
        }
        val lists = coroutineScope {
            val topDeferred = async { safely { cinemetaCatalog(catalogType, "top") } }
            val ratingDeferred = async { safely { cinemetaCatalog(catalogType, "imdbRating") } }
            val genreDeferreds = genres.map { genre ->
                async { safely { cinemetaCatalog(catalogType, "top", extra = "genre=${genre.encodeURLParameter()}") } }
            }
            val tmdbDeferred = async { safely { tmdbPopular(catalogType) } }
            listOf(topDeferred.await(), ratingDeferred.await(), tmdbDeferred.await()) +
                genreDeferreds.awaitAll()
        }
        val merged = mergeCandidates(lists.flatten())
        if (merged.isNotEmpty()) starterCache[type] = merged
        return merged
    }

    suspend fun search(type: String, query: String): List<TasteCandidate> {
        val trimmed = query.trim()
        if (trimmed.isBlank()) return emptyList()
        val catalogType = if (type == "series") "series" else "movie"
        return coroutineScope {
            val cinemetaDeferred = async {
                safely { cinemetaCatalog(catalogType, "top", extra = "search=${trimmed.encodeURLParameter()}") }
            }
            val tmdbDeferred = async { safely { tmdbSearch(catalogType, trimmed) } }
            val aniListDeferred = async { safely { anilistSearch(catalogType, trimmed) } }
            mergeCandidates(
                tmdbDeferred.await() + cinemetaDeferred.await() + aniListDeferred.await(),
            )
        }
    }

    /** Titles similar to what the viewer already picked, based on overlapping genres and TMDB recs (if keyed). */
    suspend fun similarTo(type: String, picks: List<TastePick>): List<TasteCandidate> {
        val seeds = picks.filter { it.type == type }
        if (seeds.isEmpty()) return emptyList()
        val catalogType = if (type == "series") "series" else "movie"
        val cacheKey = buildString {
            append(catalogType)
            append(':')
            append(seeds.joinToString(",") { "${it.tmdbId}:${it.imdbId.orEmpty()}" })
        }
        recommendationCacheLock.withLock { recommendationCache[cacheKey] }?.let { return it }

        val pickedIds = seeds.map { it.tmdbId }.toSet()
        val pickedImdb = seeds.mapNotNull { it.imdbId }.toSet()

        val tmdbGenreMap = TmdbGenres.forType(catalogType)
        val topGenres = seeds
            .flatMap { seed ->
                val resolved = seed.genres.ifEmpty { seed.genreIds.mapNotNull(tmdbGenreMap::get) }
                resolved.map(TmdbGenres::toCinemetaGenre)
            }
            .filter(String::isNotBlank)
            .groupingBy { it }
            .eachCount()
            .entries
            .sortedByDescending { it.value }
            .take(3)
            .map { it.key }
            .ifEmpty {
                listOf(if (catalogType == "series") "Drama" else "Action", "Adventure", "Comedy")
            }

        val candidates = coroutineScope {
            val tmdbRecs = seeds.takeLast(MAX_SEEDS_FOR_SIMILAR).map { seed ->
                async { safely { tmdbRecommendations(catalogType, seed.tmdbId) } }
            }
            val genreCatalogs = topGenres.map { genre ->
                async {
                    safely { cinemetaCatalog(catalogType, "top", extra = "genre=${genre.encodeURLParameter()}") }
                }
            }
            (tmdbRecs.awaitAll() + genreCatalogs.awaitAll()).flatten()
        }

        val counts = LinkedHashMap<Int, Pair<TasteCandidate, Int>>()
        candidates.forEach { item ->
            if (item.id in pickedIds) return@forEach
            if (item.imdbId != null && item.imdbId in pickedImdb) return@forEach
            val existing = counts[item.id]
            counts[item.id] = item to ((existing?.second ?: 0) + 1)
        }
        val ranked = counts.values.sortedByDescending { it.second }.map { it.first }
        if (ranked.isNotEmpty()) {
            recommendationCacheLock.withLock {
                if (recommendationCache.size >= MAX_RECOMMENDATION_CACHE_ENTRIES) {
                    val oldestKey = recommendationCache.keys.firstOrNull()
                    if (oldestKey != null) recommendationCache.remove(oldestKey)
                }
                recommendationCache[cacheKey] = ranked
            }
        }
        return ranked
    }

    private suspend fun cinemetaCatalog(
        type: String,
        catalogId: String,
        extra: String? = null,
    ): List<TasteCandidate> {
        val url = if (extra.isNullOrBlank()) {
            "$CINEMETA_BASE/catalog/$type/$catalogId.json"
        } else {
            "$CINEMETA_BASE/catalog/$type/$catalogId/$extra.json"
        }
        val raw = httpGetText(url)
        val root = json.parseToJsonElement(raw).jsonObject
        val metas = root["metas"] as? JsonArray ?: return emptyList()
        return metas.mapNotNull { element ->
            val obj = element as? JsonObject ?: return@mapNotNull null
            val imdbId = obj.string("imdb_id") ?: obj.string("id") ?: return@mapNotNull null
            val name = obj.string("name") ?: return@mapNotNull null
            val poster = obj.string("poster")?.takeIf { it.startsWith("http") } ?: return@mapNotNull null
            val moviedbId = obj.int("moviedb_id") ?: stableNumericId(imdbId)
            val year = obj.string("releaseInfo")?.take(4)?.takeIf { it.isNotBlank() }
            val genres = (obj["genres"] as? JsonArray)
                ?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { g -> g.isNotBlank() } }
                .orEmpty()
            TasteCandidate(
                id = moviedbId,
                type = type,
                name = name,
                poster = poster,
                year = year,
                imdbId = imdbId,
                genres = genres,
            )
        }
    }

    private suspend fun anilistSearch(type: String, search: String): List<TasteCandidate> {
        val formatFilter = if (type == "series") "[TV, ONA, OVA]" else "[MOVIE]"
        val query = """
            query (${'$'}search: String) {
              Page(page: 1, perPage: 10) {
                media(search: ${'$'}search, type: ANIME, format_in: $formatFilter, isAdult: false, sort: [POPULARITY_DESC]) {
                  id
                  title { english romaji }
                  coverImage { large }
                  seasonYear
                  genres
                }
              }
            }
        """.trimIndent()
        val body = buildJsonObject {
            put("query", query)
            put("variables", buildJsonObject { put("search", search) })
        }.toString()
        val root = json.parseToJsonElement(httpPostJson(ANILIST_ENDPOINT, body)).jsonObject
        val media = ((root["data"] as? JsonObject)?.get("Page") as? JsonObject)?.get("media") as? JsonArray
            ?: return emptyList()
        return media.mapNotNull { element ->
            val item = element as? JsonObject ?: return@mapNotNull null
            val id = item.int("id") ?: return@mapNotNull null
            val titleObj = item["title"] as? JsonObject ?: return@mapNotNull null
            val name = titleObj.string("english") ?: titleObj.string("romaji") ?: return@mapNotNull null
            val poster = (item["coverImage"] as? JsonObject)?.string("large") ?: return@mapNotNull null
            val year = item.int("seasonYear")?.toString()
            val genres = (item["genres"] as? JsonArray)
                ?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }
                .orEmpty()
            TasteCandidate(
                id = 900_000_000 + id,
                type = type,
                name = name,
                poster = poster,
                year = year,
                imdbId = "anilist:$id",
                genres = genres,
            )
        }
    }

    private suspend fun tmdbPopular(type: String): List<TasteCandidate> {
        val apiKey = TmdbSettingsRepository.effectiveApiKey().trim()
        if (apiKey.isBlank()) return emptyList()
        val kind = if (type == "series") "tv" else "movie"
        return tmdbList("$TMDB_BASE/trending/$kind/week?api_key=${apiKey.encodeURLParameter()}", type)
    }

    private suspend fun tmdbSearch(type: String, query: String): List<TasteCandidate> {
        val apiKey = TmdbSettingsRepository.effectiveApiKey().trim()
        if (apiKey.isBlank()) return emptyList()
        val kind = if (type == "series") "tv" else "movie"
        return tmdbList(
            "$TMDB_BASE/search/$kind?api_key=${apiKey.encodeURLParameter()}&query=${query.encodeURLParameter()}&include_adult=false",
            type,
        )
    }

    private suspend fun tmdbRecommendations(type: String, tmdbId: Int): List<TasteCandidate> {
        val apiKey = TmdbSettingsRepository.effectiveApiKey().trim()
        if (apiKey.isBlank() || tmdbId <= 0 || tmdbId >= 900_000_000) return emptyList()
        val kind = if (type == "series") "tv" else "movie"
        return tmdbList(
            "$TMDB_BASE/$kind/$tmdbId/recommendations?api_key=${apiKey.encodeURLParameter()}&page=1",
            type,
        )
    }

    private suspend fun tmdbList(url: String, type: String): List<TasteCandidate> {
        val root = json.parseToJsonElement(httpGetText(url)).jsonObject
        val results = root["results"]?.jsonArray ?: return emptyList()
        return results.mapNotNull { element ->
            val obj = element as? JsonObject ?: return@mapNotNull null
            val id = obj.int("id") ?: return@mapNotNull null
            val posterPath = obj.string("poster_path") ?: return@mapNotNull null
            val title = obj.string("title") ?: obj.string("name") ?: return@mapNotNull null
            val year = (obj.string("release_date") ?: obj.string("first_air_date"))?.take(4)?.takeIf { it.isNotBlank() }
            val genreIds = (obj["genre_ids"] as? JsonArray)
                ?.mapNotNull { (it as? JsonPrimitive)?.intOrNull }
                .orEmpty()
            val genreNames = genreIds.mapNotNull { TmdbGenres.forType(type)[it] }
            TasteCandidate(
                id = id,
                type = type,
                name = title,
                poster = "$TMDB_IMAGE_BASE/w342$posterPath",
                year = year,
                genreIds = genreIds,
                genres = genreNames,
            )
        }
    }

    private fun mergeCandidates(candidates: List<TasteCandidate>): List<TasteCandidate> {
        val seenIds = mutableSetOf<Int>()
        val seenImdb = mutableSetOf<String>()
        return buildList {
            candidates.forEach { item ->
                val imdb = item.imdbId
                if ((imdb != null && !seenImdb.add(imdb)) || !seenIds.add(item.id)) return@forEach
                add(item)
            }
        }
    }

    private fun stableNumericId(key: String): Int {
        val raw = abs(key.hashCode())
        return if (raw == 0) 1 else raw
    }

    private suspend fun safely(block: suspend () -> List<TasteCandidate>): List<TasteCandidate> =
        try {
            block()
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            log.w(error) { "Taste catalog source failed" }
            emptyList()
        }

    private fun JsonObject.string(key: String): String? =
        (this[key] as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotBlank() }

    private fun JsonObject.int(key: String): Int? =
        (this[key] as? JsonPrimitive)?.intOrNull
}
