package com.nuvio.app.features.profiles

import co.touchlab.kermit.Logger
import com.nuvio.app.features.addons.httpGetText
import com.nuvio.app.features.addons.httpPostJson
import com.nuvio.app.features.tmdb.TmdbSettingsRepository
import io.ktor.http.encodeURLParameter
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

enum class AvatarGalleryCategory { ANIME, MOVIES }

data class GalleryAvatar(
    val id: String,
    val name: String,
    val subtitle: String?,
    val imageUrl: String,
    val category: AvatarGalleryCategory,
)

/**
 * Profile avatars picked from anime characters (AniList GraphQL) and movie/series artwork
 * (Cinemeta `v3-cinemeta.strem.io`, or TMDB direct when a TMDB API key is configured).
 * Never uses `api.watchvortex.me`.
 */
object AvatarGalleryRepository {
    private const val ANILIST_ENDPOINT = "https://graphql.anilist.co"
    private const val CINEMETA_BASE = "https://v3-cinemeta.strem.io"
    private const val TMDB_BASE = "https://api.themoviedb.org/3"
    private const val TMDB_IMAGE_BASE = "https://image.tmdb.org/t/p"
    private const val PAGE_SIZE = 36
    private val log = Logger.withTag("AvatarGallery")
    private val json = Json { ignoreUnknownKeys = true }
    private val cache = mutableMapOf<String, List<GalleryAvatar>>()

    suspend fun load(query: String): List<GalleryAvatar> {
        val key = query.trim().lowercase()
        cache[key]?.let { return it }
        val result = coroutineScope {
            val anime = async { safely { animeCharacters(key) } }
            val movies = async { safely { movieAndSeriesAvatars(key) } }
            anime.await() + movies.await()
        }
        if (result.isNotEmpty()) cache[key] = result
        return result
    }

    private suspend fun animeCharacters(search: String): List<GalleryAvatar> {
        val query = """
            query (${'$'}search: String, ${'$'}perPage: Int) {
              Page(page: 1, perPage: ${'$'}perPage) {
                characters(search: ${'$'}search, sort: [FAVOURITES_DESC]) {
                  id
                  name { full }
                  image { large }
                  media(perPage: 1, sort: [POPULARITY_DESC]) { nodes { title { english romaji } } }
                }
              }
            }
        """.trimIndent()
        val body = buildJsonObject {
            put("query", query)
            put("variables", buildJsonObject {
                if (search.isNotBlank()) put("search", search)
                put("perPage", PAGE_SIZE)
            })
        }.toString()
        val root = json.parseToJsonElement(httpPostJson(ANILIST_ENDPOINT, body)).jsonObject
        val characters = root.obj("data")?.obj("Page")?.get("characters") as? JsonArray ?: return emptyList()
        return characters.mapNotNull { element ->
            val character = element as? JsonObject ?: return@mapNotNull null
            val id = character["id"]?.jsonPrimitive?.intOrNull ?: return@mapNotNull null
            val image = character.obj("image")?.string("large")
                ?.takeUnless { it.contains("/default.") } ?: return@mapNotNull null
            val name = character.obj("name")?.string("full") ?: return@mapNotNull null
            val title = (character.obj("media")?.get("nodes") as? JsonArray)
                ?.firstOrNull()?.jsonObject?.obj("title")
                ?.let { it.string("english") ?: it.string("romaji") }
            GalleryAvatar("anilist:$id", name, title, image, AvatarGalleryCategory.ANIME)
        }
    }

    private suspend fun movieAndSeriesAvatars(search: String): List<GalleryAvatar> {
        val apiKey = TmdbSettingsRepository.effectiveApiKey().trim()
        if (apiKey.isNotBlank()) {
            val stars = tmdbMovieStars(apiKey, search)
            if (stars.isNotEmpty()) return stars
        }
        val movieUrl = if (search.isBlank()) {
            "$CINEMETA_BASE/catalog/movie/top.json"
        } else {
            "$CINEMETA_BASE/catalog/movie/top/search=${search.encodeURLParameter()}.json"
        }
        val seriesUrl = if (search.isBlank()) {
            "$CINEMETA_BASE/catalog/series/top.json"
        } else {
            "$CINEMETA_BASE/catalog/series/top/search=${search.encodeURLParameter()}.json"
        }
        return coroutineScope {
            val moviesDeferred = async { safely { cinemetaAvatars(movieUrl, "Movie") } }
            val seriesDeferred = async { safely { cinemetaAvatars(seriesUrl, "Series") } }
            (moviesDeferred.await() + seriesDeferred.await()).distinctBy { it.id }.take(PAGE_SIZE)
        }
    }

    private suspend fun cinemetaAvatars(url: String, subtitleLabel: String): List<GalleryAvatar> {
        val root = json.parseToJsonElement(httpGetText(url)).jsonObject
        val metas = root["metas"] as? JsonArray ?: return emptyList()
        return metas.mapNotNull { element ->
            val meta = element as? JsonObject ?: return@mapNotNull null
            val id = meta.string("imdb_id") ?: meta.string("id") ?: return@mapNotNull null
            val name = meta.string("name") ?: return@mapNotNull null
            val poster = meta.string("poster")?.takeIf { it.startsWith("http") } ?: return@mapNotNull null
            GalleryAvatar(
                id = "cinemeta:$id",
                name = name,
                subtitle = subtitleLabel,
                imageUrl = poster,
                category = AvatarGalleryCategory.MOVIES,
            )
        }
    }

    private suspend fun tmdbMovieStars(apiKey: String, search: String): List<GalleryAvatar> {
        val url = if (search.isBlank()) {
            "$TMDB_BASE/person/popular?api_key=${apiKey.encodeURLParameter()}"
        } else {
            "$TMDB_BASE/search/person?api_key=${apiKey.encodeURLParameter()}&query=${search.encodeURLParameter()}&include_adult=false"
        }
        val response = json.parseToJsonElement(httpGetText(url)).jsonObject
        val results = response["results"]?.jsonArray ?: return emptyList()
        return results.mapNotNull { element ->
            val person = element as? JsonObject ?: return@mapNotNull null
            val id = person["id"]?.jsonPrimitive?.intOrNull ?: return@mapNotNull null
            val profilePath = person.string("profile_path") ?: return@mapNotNull null
            val image = "$TMDB_IMAGE_BASE/w342$profilePath"
            val name = person.string("name") ?: return@mapNotNull null
            val knownFor = (person["known_for"] as? JsonArray)
                ?.firstOrNull()?.jsonObject
                ?.let { it.string("title") ?: it.string("name") }
            GalleryAvatar("tmdb:$id", name, knownFor, image, AvatarGalleryCategory.MOVIES)
        }.take(PAGE_SIZE)
    }

    private suspend fun safely(block: suspend () -> List<GalleryAvatar>): List<GalleryAvatar> =
        try {
            block()
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            log.w(error) { "Avatar gallery source failed" }
            emptyList()
        }

    private fun JsonObject.obj(key: String): JsonObject? = this[key] as? JsonObject
    private fun JsonObject.string(key: String): String? =
        (this[key] as? kotlinx.serialization.json.JsonPrimitive)?.contentOrNull?.takeIf { it.isNotBlank() }
}
