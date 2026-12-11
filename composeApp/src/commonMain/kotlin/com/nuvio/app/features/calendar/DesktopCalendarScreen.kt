package com.nuvio.app.features.calendar

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.nuvio.app.core.format.firstDayOfWeek
import com.nuvio.app.features.library.LibraryRepository
import kotlinx.coroutines.CancellationException

private enum class CalendarContent(val label: String) {
    All("All"),
    Movies("Movies"),
    Series("Series"),
    Anime("Anime"),
}

@Composable
internal fun DesktopCalendarScreen(
    followed: CalendarUiState,
    onBack: () -> Unit,
    onOpenSeries: (CalendarEntry) -> Unit,
) {
    val library by LibraryRepository.uiState.collectAsStateWithLifecycle()
    val today = followed.today
    val todayMonth = CalendarMonth.of(today)
    var day by rememberSaveable { mutableLongStateOf(today) }
    var view by rememberSaveable { mutableStateOf(CalendarViewMode.AGENDA) }
    var myList by rememberSaveable { mutableStateOf(false) }
    var content by rememberSaveable { mutableStateOf(CalendarContent.All) }
    val month = CalendarMonth.of(day)
    val firstDay = remember { firstDayOfWeek() }
    val schedules = remember { mutableMapOf<CalendarMonth, List<CalendarDay>>() }
    var scheduled by remember(month) { mutableStateOf(schedules[month]) }
    var loadFailed by remember(month) { mutableStateOf(false) }
    LaunchedEffect(month) {
        if (scheduled != null) return@LaunchedEffect
        try {
            val days = buildCalendarDays(loadDesktopCalendar(month), month.firstDay, month.plus(1).firstDay - 1)
            schedules[month] = days
            scheduled = days
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            loadFailed = true
        }
    }

    val libraryIds = remember(library.items) { library.items.mapTo(HashSet()) { it.id } }
    val displayed = remember(month, followed.daysByDate, scheduled, libraryIds, myList, content) {
        val scheduledByDay = scheduled.orEmpty().associateBy { it.epochDay }
        (month.firstDay until month.plus(1).firstDay).mapNotNull { date ->
            val saved = followed.daysByDate[date]?.entries.orEmpty()
            val explore = scheduledByDay[date]?.entries.orEmpty()
            val entries = (explore + saved)
                .filter { !myList || it.contentId in libraryIds }
                .distinctBy { Triple(it.name.lowercase(), it.episode.season, it.episode.episode) }
                .filter { entry ->
                    val isAnime = entry.contentId.startsWith("anilist:")
                    when (content) {
                        CalendarContent.All -> true
                        CalendarContent.Movies -> !isAnime && entry.contentType == "movie"
                        CalendarContent.Series -> !isAnime && entry.contentType == "series"
                        CalendarContent.Anime -> isAnime
                    }
                }
                .sortedWith(compareBy<CalendarEntry> { it.releasedAt }.thenBy { it.name.lowercase() })
            CalendarDay(date, entries).takeIf { entries.isNotEmpty() }
        }
    }
    val state = followed.copy(
        days = displayed,
        daysByDate = displayed.associateBy { it.epochDay },
        firstMonth = todayMonth.plus(-1),
        lastMonth = todayMonth.plus(4),
        focusDayIndex = displayed.indexOfFirst { it.epochDay >= day }.let { if (it >= 0) it else displayed.lastIndex.coerceAtLeast(0) },
        isRefreshing = (scheduled == null && !loadFailed) || (myList && followed.isRefreshing),
        hasRefreshed = true,
    )
    CalendarWideLayout(
        state = state,
        viewMode = view,
        month = month,
        selectedDay = day,
        firstDayOfWeek = firstDay,
        onViewModeChange = { view = it },
        onMonthChange = { day = if (it == todayMonth) today else it.firstDay },
        onDaySelected = { day = it },
        onEntryClick = onOpenSeries,
        onBack = onBack,
        emptyAgendaMessage = if (loadFailed) "Couldn’t load the schedule" else "Nothing scheduled this month",
        calendarControls = {
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                FilterChip(selected = !myList, onClick = { myList = false }, label = { Text("Explore") })
                FilterChip(selected = myList, onClick = { myList = true }, label = { Text("My List") })
                CalendarContent.entries.forEach { filter ->
                    FilterChip(selected = content == filter, onClick = { content = filter }, label = { Text(filter.label) })
                }
            }
        },
    )
}
