package com.nuvio.app.features.search

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.rememberScrollState
import com.nuvio.app.core.ui.NuvioLoadingIndicator
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Shuffle
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.TextButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.nuvio.app.core.network.NetworkCondition
import com.nuvio.app.core.ui.NuvioDropdownChip
import com.nuvio.app.core.ui.NuvioDropdownOption
import com.nuvio.app.core.ui.NuvioNetworkOfflineCard
import com.nuvio.app.core.ui.nuvioDesktopDragScroll
import com.nuvio.app.features.home.MetaPreview
import com.nuvio.app.features.home.components.GenreChipRow
import com.nuvio.app.features.home.components.PosterGridRow
import com.nuvio.app.features.home.components.PosterGridSkeletonRow
import com.nuvio.app.features.home.components.HomeEmptyStateCard
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.stringResource

internal enum class DiscoverSort(val label: org.jetbrains.compose.resources.StringResource) {
    CatalogOrder(Res.string.vortex_discover_catalog_order),
    TopRated(Res.string.vortex_discover_top_rated),
    Newest(Res.string.vortex_discover_newest),
}

internal fun MetaPreview.discoverYear(): Int? =
    releaseInfo?.take(4)?.toIntOrNull() ?: rawReleaseDate?.take(4)?.toIntOrNull()

internal fun LazyListScope.discoverContent(
    state: DiscoverUiState,
    isSourceLoading: Boolean,
    columns: Int,
    networkCondition: NetworkCondition,
    onCatalogSelected: (String) -> Unit,
    onGenreSelected: (String?) -> Unit,
    years: List<Int>,
    selectedYear: Int?,
    sort: DiscoverSort,
    onYearSelected: (Int?) -> Unit,
    onSortSelected: (DiscoverSort) -> Unit,
    onSurprise: () -> Unit,
    sectionPadding: Dp = 16.dp,
    onRetry: (() -> Unit)? = null,
    watchedKeys: Set<String> = emptySet(),
    fullyWatchedSeriesKeys: Set<String> = emptySet(),
    onPosterClick: ((MetaPreview) -> Unit)? = null,
    onPosterLongClick: ((MetaPreview) -> Unit)? = null,
) {
    item {
        DiscoverSectionHeader(
            canSurprise = state.items.isNotEmpty(),
            onSurprise = onSurprise,
            modifier = Modifier.padding(horizontal = sectionPadding),
        )
    }
    item {
        DiscoverFilterRow(
            state = state,
            modifier = Modifier.padding(horizontal = sectionPadding),
            onCatalogSelected = onCatalogSelected,
            onGenreSelected = onGenreSelected,
            years = years,
            selectedYear = selectedYear,
            sort = sort,
            onYearSelected = onYearSelected,
            onSortSelected = onSortSelected,
        )
    }
    if (state.genreOptions.isNotEmpty() && state.selectedCatalog?.genreRequired != true) {
        item(key = "discover_genres") {
            GenreChipRow(
                genres = state.genreOptions,
                selected = state.selectedGenre,
                sectionPadding = sectionPadding,
                onSelect = { genre -> onGenreSelected(genre.takeUnless { it == state.selectedGenre }) },
            )
        }
    }
    state.selectedCatalog?.let { selectedCatalog ->
        item {
            val contextText = if (selectedCatalog.isAllCombined) {
                stringResource(Res.string.vortex_discover_all_context)
            } else {
                stringResource(
                    Res.string.discover_catalog_context,
                    selectedCatalog.addonName,
                    selectedCatalog.browseType.displayTypeLabel(),
                )
            }
            Text(
                text = contextText,
                modifier = Modifier.padding(horizontal = sectionPadding),
                style = MaterialTheme.typography.bodyMedium.copy(
                    fontSize = 14.sp,
                    fontWeight = FontWeight.Medium,
                ),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }

    when {
        (state.isLoading || isSourceLoading) && state.items.isEmpty() -> {
            items(2) {
                PosterGridSkeletonRow(
                    columns = columns,
                    modifier = Modifier.padding(horizontal = sectionPadding),
                )
            }
        }

        state.items.isEmpty() -> {
            item {
                DiscoverEmptyStateCard(
                    reason = state.emptyStateReason,
                    errorMessage = state.errorMessage,
                    networkCondition = networkCondition,
                    onRetry = onRetry,
                    modifier = Modifier.padding(horizontal = sectionPadding),
                )
            }
        }

        else -> {
            items(count = (state.items.size + columns - 1) / columns) { rowIndex ->
                val firstIndex = rowIndex * columns
                PosterGridRow(
                    items = state.items.subList(firstIndex, minOf(firstIndex + columns, state.items.size)),
                    columns = columns,
                    modifier = Modifier.padding(horizontal = sectionPadding),
                    watchedKeys = watchedKeys,
                    fullyWatchedSeriesKeys = fullyWatchedSeriesKeys,
                    onPosterClick = onPosterClick,
                    onPosterLongClick = onPosterLongClick,
                )
            }
            if (state.isLoading) {
                item {
                    CatalogLoadingFooter(
                        modifier = Modifier.padding(horizontal = sectionPadding),
                    )
                }
            }
        }
    }
}

@Composable
private fun DiscoverSectionHeader(
    canSurprise: Boolean,
    onSurprise: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = stringResource(Res.string.compose_search_discover_title),
            style = MaterialTheme.typography.displaySmall,
            color = MaterialTheme.colorScheme.onBackground,
        )
        TextButton(onClick = onSurprise, enabled = canSurprise) {
            Icon(Icons.Rounded.Shuffle, contentDescription = null, modifier = Modifier.size(18.dp))
            Text(stringResource(Res.string.vortex_discover_surprise), modifier = Modifier.padding(start = 8.dp))
        }
    }
}

@Composable
private fun DiscoverFilterRow(
    state: DiscoverUiState,
    onCatalogSelected: (String) -> Unit,
    onGenreSelected: (String?) -> Unit,
    years: List<Int>,
    selectedYear: Int?,
    sort: DiscoverSort,
    onYearSelected: (Int?) -> Unit,
    onSortSelected: (DiscoverSort) -> Unit,
    modifier: Modifier = Modifier,
) {
    val filterScrollState = rememberScrollState()
    Row(
        modifier = modifier
            .nuvioDesktopDragScroll(filterScrollState)
            .horizontalScroll(filterScrollState),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        val selectedCatalogOption = state.selectedCatalog
        val selectedCatalogLabel = when {
            selectedCatalogOption == null -> stringResource(Res.string.discover_catalog)
            selectedCatalogOption.isAllCombined -> stringResource(Res.string.vortex_discover_all_catalogs)
            else -> stringResource(
                Res.string.discover_catalog_context,
                selectedCatalogOption.catalogName,
                selectedCatalogOption.browseType.displayTypeLabel(),
            )
        }
        NuvioDropdownChip(
            title = stringResource(Res.string.discover_select_catalog),
            label = selectedCatalogLabel,
            selectedKey = state.selectedCatalogKey,
            options = state.catalogOptions.map { option ->
                val optionLabel = if (option.isAllCombined) {
                    stringResource(Res.string.vortex_discover_all_catalogs)
                } else {
                    stringResource(
                        Res.string.discover_catalog_context,
                        option.catalogName,
                        option.browseType.displayTypeLabel(),
                    )
                }
                NuvioDropdownOption(key = option.key, label = optionLabel)
            },
            enabled = state.catalogOptions.isNotEmpty(),
            onSelected = { onCatalogSelected(it.key) },
        )

        val selectedCatalog = state.selectedCatalog
        val genreOptions = buildList {
            if (selectedCatalog?.genreRequired != true) {
                add(NuvioDropdownOption(key = "", label = stringResource(Res.string.discover_all_genres)))
            }
            addAll(state.genreOptions.map { genre -> NuvioDropdownOption(key = genre, label = genre) })
        }
        NuvioDropdownChip(
            title = stringResource(Res.string.discover_select_genre),
            label = state.selectedGenre ?: stringResource(Res.string.discover_all_genres),
            selectedKey = state.selectedGenre ?: "",
            options = genreOptions,
            enabled = genreOptions.size > 1 || selectedCatalog?.genreRequired == true,
            onSelected = { option ->
                onGenreSelected(option.key.ifBlank { null })
            },
        )
        if (selectedCatalog?.catalogId != "year") {
            val anyYear = stringResource(Res.string.vortex_discover_any_year)
            NuvioDropdownChip(
                title = stringResource(Res.string.vortex_discover_release_year),
                label = selectedYear?.toString() ?: anyYear,
                selectedKey = selectedYear?.toString().orEmpty(),
                options = listOf(NuvioDropdownOption("", anyYear)) +
                    years.map { year -> NuvioDropdownOption(year.toString(), year.toString()) },
                enabled = years.isNotEmpty(),
                onSelected = { option -> onYearSelected(option.key.toIntOrNull()) },
            )
        }
        NuvioDropdownChip(
            title = stringResource(Res.string.vortex_discover_sort),
            label = stringResource(sort.label),
            selectedKey = sort.name,
            options = DiscoverSort.entries.map { option -> NuvioDropdownOption(option.name, stringResource(option.label)) },
            onSelected = { option -> onSortSelected(DiscoverSort.valueOf(option.key)) },
        )
    }
}

@Composable
private fun CatalogLoadingFooter(modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .padding(vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        NuvioLoadingIndicator(
            modifier = Modifier.size(22.dp),
        )
    }
}

@Composable
private fun DiscoverEmptyStateCard(
    reason: DiscoverEmptyStateReason?,
    errorMessage: String?,
    networkCondition: NetworkCondition,
    onRetry: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    if (
        reason == DiscoverEmptyStateReason.RequestFailed &&
        (networkCondition == NetworkCondition.NoInternet || networkCondition == NetworkCondition.ServersUnreachable)
    ) {
        NuvioNetworkOfflineCard(
            condition = networkCondition,
            modifier = modifier,
            onRetry = onRetry,
        )
        return
    }

    val title: String
    val message: String

    when (reason) {
        DiscoverEmptyStateReason.NoActiveAddons -> {
            title = stringResource(Res.string.home_empty_no_sources_title)
            message = stringResource(Res.string.search_empty_no_sources_message)
        }

        DiscoverEmptyStateReason.NoDiscoverCatalogs -> {
            title = stringResource(Res.string.discover_empty_no_catalogs_title)
            message = stringResource(Res.string.discover_empty_no_catalogs_message)
        }

        DiscoverEmptyStateReason.RequestFailed -> {
            title = stringResource(Res.string.discover_empty_load_failed_title)
            message = errorMessage ?: stringResource(Res.string.discover_empty_load_failed_message)
        }

        DiscoverEmptyStateReason.NoResults, null -> {
            title = stringResource(Res.string.discover_empty_no_results_title)
            message = stringResource(Res.string.discover_empty_no_results_message)
        }
    }

    HomeEmptyStateCard(
        modifier = modifier,
        title = title,
        message = message,
        actionLabel = if (reason == DiscoverEmptyStateReason.RequestFailed) {
            stringResource(Res.string.action_retry)
        } else {
            null
        },
        onActionClick = if (reason == DiscoverEmptyStateReason.RequestFailed) onRetry else null,
    )
}

@Composable
private fun String.displayTypeLabel(): String =
    when (lowercase()) {
        "movie" -> stringResource(Res.string.media_movies)
        "series" -> stringResource(Res.string.media_series)
        "anime" -> stringResource(Res.string.media_anime)
        "channel" -> stringResource(Res.string.media_channels)
        "tv" -> stringResource(Res.string.media_tv)
        else -> replaceFirstChar { if (it.isLowerCase()) it.titlecase() else it.toString() }
    }
