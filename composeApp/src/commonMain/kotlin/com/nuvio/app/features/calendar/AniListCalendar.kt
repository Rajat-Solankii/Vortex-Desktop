package com.nuvio.app.features.calendar

import com.nuvio.app.core.time.EpisodeReleaseDatePlatform
import com.nuvio.app.core.time.isoDateFromEpochDay
import com.nuvio.app.features.vortex.AnilumosAnimeBackend
import com.nuvio.app.features.watchprogress.CurrentDateProvider
import kotlinx.serialization.json.*
import kotlin.time.Instant

internal suspend fun fetchAnimeCalendar(month: CalendarMonth): List<CalendarSeries> {
    val now = EpisodeReleaseDatePlatform.nowEpochMs()
    val start = CurrentDateProvider.localStartOfDayEpochMs(isoDateFromEpochDay(month.firstDay))
        ?: month.firstDay * CALENDAR_DAY_MS
    val endDay = month.plus(1).firstDay
    val end = CurrentDateProvider.localStartOfDayEpochMs(isoDateFromEpochDay(endDay))
        ?: endDay * CALENDAR_DAY_MS
    val query = """
        query(${'$'}page:Int!,${'$'}start:Int!,${'$'}end:Int!) {
          Page(page:${'$'}page,perPage:50) {
            pageInfo { hasNextPage }
            airingSchedules(airingAt_greater:${'$'}start,airingAt_lesser:${'$'}end,sort:TIME) {
              episode airingAt
              media { id isAdult format title { english userPreferred romaji } coverImage { extraLarge large } bannerImage }
            }
          }
        }
    """.trimIndent()
    val result = linkedMapOf<String, CalendarSeries>()
    for (pageNumber in 1..8) {
        val variables = buildJsonObject {
            put("page", pageNumber)
            put("start", start / 1000 - 1)
            put("end", end / 1000)
        }
        val page = AnilumosAnimeBackend.postAniList(query, variables)
            ?.get("data")?.jsonObject?.get("Page") as? JsonObject
            ?: if (result.isEmpty()) error("AniList schedule unavailable") else break
        val schedules = page["airingSchedules"] as? JsonArray ?: break
        for (schedule in schedules.filterIsInstance<JsonObject>()) {
            val media = schedule["media"] as? JsonObject ?: continue
            if (media["isAdult"]?.jsonPrimitive?.booleanOrNull != false) continue
            val id = media["id"]?.jsonPrimitive?.intOrNull ?: continue
            val episode = schedule["episode"]?.jsonPrimitive?.intOrNull?.takeIf { it > 0 } ?: continue
            val timestamp = schedule["airingAt"]?.jsonPrimitive?.longOrNull ?: continue
            val title = media["title"] as? JsonObject ?: continue
            val name = listOf("english", "userPreferred", "romaji")
                .firstNotNullOfOrNull { title[it]?.jsonPrimitive?.contentOrNull?.takeIf(String::isNotBlank) }
                ?: continue
            val cover = media["coverImage"] as? JsonObject
            val contentId = "anilist:$id"
            val isMovie = media["format"]?.jsonPrimitive?.contentOrNull == "MOVIE"
            val row = CalendarEpisode(
                videoId = "$contentId:1:$episode",
                season = if (isMovie) 0 else 1,
                episode = if (isMovie) 0 else episode,
                released = Instant.fromEpochSeconds(timestamp).toString(),
            )
            val existing = result[contentId]
            result[contentId] = if (existing == null) CalendarSeries(
                contentId = contentId,
                contentType = if (isMovie) "movie" else "series",
                name = name,
                poster = cover?.get("extraLarge")?.jsonPrimitive?.contentOrNull
                    ?: cover?.get("large")?.jsonPrimitive?.contentOrNull,
                background = media["bannerImage"]?.jsonPrimitive?.contentOrNull,
                episodes = listOf(row),
                fetchedAt = now,
                nextRefreshAt = now + 30 * 60_000,
            ) else existing.copy(episodes = (existing.episodes + row).distinctBy(CalendarEpisode::videoId))
        }
        if ((page["pageInfo"] as? JsonObject)?.get("hasNextPage")?.jsonPrimitive?.booleanOrNull != true) break
    }
    return result.values.toList()
}
