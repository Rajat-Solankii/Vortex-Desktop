package com.nuvio.app.features.addons

import com.nuvio.app.features.streams.StreamSubtitle
import com.nuvio.app.features.vortex.AnilumosAnimeBackend

/** Delegates anime playback resolution to [AnilumosAnimeBackend]. */
internal object VortexAnimePlayback {
    data class Media(
        val url: String,
        val headers: Map<String, String>,
        val subtitles: List<StreamSubtitle>,
        val streamType: String,
    )

    suspend fun resolve(id: Int, episode: Int, server: Int, title: String?): Media? {
        val descriptorUrl = when (server) {
            1 -> "anilumos://vortex2/$id/$episode/multi"
            2 -> "anilumos://anipm/$id/$episode/sub"
            3 -> "anilumos://anipm/$id/$episode/dub"
            4 -> "anilumos://anichan/$id/$episode/sub"
            5 -> "anilumos://anichan/$id/$episode/dub"
            6 -> "anilumos://animeheaven/$id/$episode/sub"
            else -> return null
        }
        val extracted = AnilumosAnimeBackend.extractUrl(descriptorUrl) ?: return null
        return Media(
            url = extracted.url,
            headers = extracted.headers,
            subtitles = extracted.subtitles,
            streamType = extracted.streamType ?: if (server == 6) "mp4" else "hls",
        )
    }
}
