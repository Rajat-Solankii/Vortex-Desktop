package com.nuvio.app.features.calendar

import com.nuvio.app.core.time.EpisodeReleaseDatePlatform
import com.nuvio.app.core.time.isoEpochDay
import com.nuvio.app.core.time.parseEpisodeReleaseLocalDate
import com.nuvio.app.features.addons.VORTEX_CINEMETA
import com.nuvio.app.features.addons.fetchAddonResponseText
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

internal suspend fun loadDesktopCalendar(month: CalendarMonth): List<CalendarSeries> = coroutineScope {
    val sources = listOf(
        async { calendarRequest { fetchAnimeCalendar(month) } },
        async { calendarRequest { fetchCinemetaCalendar(month, "movie") } },
        async { calendarRequest { fetchCinemetaCalendar(month, "series") } },
    ).awaitAll()
    if (sources.all { it == null }) error("Calendar sources are unavailable")
    sources.filterNotNull().flatten()
}

private suspend fun calendarRequest(request: suspend () -> List<CalendarSeries>): List<CalendarSeries>? = try {
    request()
} catch (cancelled: CancellationException) {
    throw cancelled
} catch (_: Exception) {
    null
}

private suspend fun fetchCinemetaCalendar(month: CalendarMonth, type: String): List<CalendarSeries> {
    val base = VORTEX_CINEMETA.removeSuffix("manifest.json")
    val response = fetchAddonResponseText("${base}catalog/$type/year.json")
    val root = Json.parseToJsonElement(response) as? JsonObject ?: error("Invalid Cinemeta catalog")
    val titles = root["metas"] as? JsonArray ?: error("Missing Cinemeta catalog")
    val now = EpisodeReleaseDatePlatform.nowEpochMs()
    return titles.filterIsInstance<JsonObject>().mapNotNull { title ->
        val id = title.text("id") ?: return@mapNotNull null
        val date = title.text("released")?.let(::parseEpisodeReleaseLocalDate) ?: return@mapNotNull null
        if (CalendarMonth.of(isoEpochDay(date)) != month) return@mapNotNull null
        val isSeries = type == "series"
        CalendarSeries(
            contentId = id,
            contentType = type,
            name = title.text("name") ?: return@mapNotNull null,
            poster = title.text("poster"),
            background = title.text("background"),
            episodes = listOf(
                CalendarEpisode(
                    videoId = if (isSeries) "$id:1:1" else id,
                    season = if (isSeries) 1 else 0,
                    episode = if (isSeries) 1 else 0,
                    released = date,
                ),
            ),
            fetchedAt = now,
            nextRefreshAt = now + 30 * 60_000L,
        )
    }
}

private fun JsonObject.text(key: String): String? =
    (get(key) as? JsonPrimitive)?.contentOrNull?.takeIf(String::isNotBlank)
