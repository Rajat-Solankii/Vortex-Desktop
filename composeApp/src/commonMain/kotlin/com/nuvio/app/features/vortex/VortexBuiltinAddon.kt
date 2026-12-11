package com.nuvio.app.features.vortex

import com.nuvio.app.features.streams.StreamBehaviorHints
import com.nuvio.app.features.streams.StreamItem
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull

/**
 * Desktop-safe built-in Vortex source helpers (zero `api.watchvortex.me` calls).
 * Exposes the movie, series and Anilumos server choices used by Vortex on Android.
 */
object VortexBuiltinAddon {
    const val ADDON_ID = "local.vortex.streams"
    const val NAME = "Vortex"

    fun instantStreamsFor(
        type: String?,
        videoId: String?,
        parentMetaId: String?,
        season: Int?,
        episode: Int?,
        embedUrlHint: String? = null,
    ): List<StreamItem> {
        AnilumosAnimeBackend.parseAnilistTarget(
            videoId = videoId,
            parentMetaId = parentMetaId,
            episode = episode,
        )?.let { target ->
            return AnilumosAnimeBackend.instantStreamsFor(target.anilistId, target.episode)
        }
        val mediaType = type.orEmpty().ifBlank { if (season != null && episode != null) "series" else "movie" }
        val isSeries = mediaType.equals("series", true) || mediaType.equals("tv", true)
        val directTarget = videoId?.let { VortexServers.targetFromVideoId(it, mediaType) }
            ?: parentMetaId?.let { VortexServers.targetFromVideoId(it, mediaType) }?.let { base ->
                if (isSeries && season != null && episode != null) {
                    base.copy(season = season, episode = episode)
                } else {
                    base
                }
            }
            ?: embedUrlHint?.let(VortexServers::targetForUrl)?.let { base ->
                if (isSeries && season != null && episode != null) {
                    base.copy(season = season, episode = episode)
                } else {
                    base
                }
            }
            ?: return emptyList()

        return VortexServers.sourcesFor(directTarget).map { source ->
            val note = if (source.server.recommendedForAnime) {
                "Direct extract · best for anime"
            } else {
                "Direct extract · fast native stream"
            }
            StreamItem(
                name = source.server.displayName,
                title = source.server.displayName,
                description = note,
                url = source.url,
                addonName = NAME,
                addonId = ADDON_ID,
                behaviorHints = StreamBehaviorHints(
                    bingeGroup = "vortex-${source.server.name.lowercase()}",
                ),
            )
        }
    }

    internal fun isTmdbJapaneseAnime(item: JsonObject): Boolean {
        val genreIds = (item["genre_ids"] as? JsonArray).orEmpty()
            .mapNotNull { (it as? JsonPrimitive)?.intOrNull }
        if (16 !in genreIds) return false
        val lang = (item["original_language"] as? JsonPrimitive)?.contentOrNull?.trim()?.lowercase()
        val countries = (item["origin_country"] as? JsonArray).orEmpty()
            .mapNotNull { (it as? JsonPrimitive)?.contentOrNull?.trim()?.uppercase() }
        return lang == "ja" || "JP" in countries
    }
}

internal fun String.percentDecode(): String {
    if ('%' !in this && '+' !in this) return this
    val bytes = ArrayList<Byte>(length)
    var index = 0
    while (index < length) {
        val char = this[index]
        when {
            char == '%' && index + 2 <= lastIndex -> {
                val value = substring(index + 1, index + 3).toIntOrNull(16)
                if (value != null) {
                    bytes.add(value.toByte()); index += 3; continue
                }
                bytes.add(char.code.toByte())
            }
            char == '+' -> bytes.add(' '.code.toByte())
            else -> char.toString().encodeToByteArray().forEach(bytes::add)
        }
        index++
    }
    return bytes.toByteArray().decodeToString()
}
