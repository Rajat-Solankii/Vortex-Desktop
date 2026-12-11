package com.nuvio.app.features.player

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.TabRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.nuvio.app.features.streams.StreamItem
import com.nuvio.app.core.ui.NuvioAsyncImage
import com.nuvio.app.core.ui.PlatformBackHandler
import com.nuvio.app.features.addons.PenguPlaySource
import com.nuvio.app.features.addons.VORTEX_ANIME
import com.nuvio.app.features.addons.VORTEX_CINEMETA
import com.nuvio.app.features.catalog.fetchCatalogPage
import com.nuvio.app.features.details.MetaDetails
import com.nuvio.app.features.home.MetaPreview
import com.nuvio.app.features.settings.sourcesSettingsContent
import com.nuvio.app.features.taste.TmdbGenres
import com.nuvio.app.features.vortex.VortexBuiltinAddon
import kotlinx.coroutines.CancellationException

private val resolutionPattern = Regex("""(?i)\b(?:\d{3,4}[x×])?(4320|2160|1440|1080|720|576|540|480|360)[pi]?\b|\b(8k|4k|uhd|fhd)\b""")

internal fun StreamItem.playbackQuality(): Int? {
    val parsed = clientResolve?.stream?.raw?.parsed
    val labels = listOfNotNull(parsed?.resolution, name, title, description, behaviorHints.filename)
    val resolution = labels.firstNotNullOfOrNull { resolutionPattern.find(it)?.groupValues }
    return when (resolution?.get(2)?.lowercase()) {
        "8k" -> 4320
        "4k", "uhd" -> 2160
        "fhd" -> 1080
        else -> resolution?.get(1)?.toIntOrNull()
    }
}

@Composable
internal fun DesktopPlaybackSidebar(
    title: String,
    poster: String?,
    meta: MetaDetails?,
    episodeLabel: String?,
    serverLabel: String?,
    playbackStatus: String,
    sources: List<PlayerControlSourceItem>,
    qualityOptions: List<Int>,
    isLoading: Boolean,
    onSelectSource: (Int) -> Unit,
    onRefresh: () -> Unit,
    onOpenEpisodes: (() -> Unit)?,
    onDownload: () -> Unit,
    onFullscreen: () -> Unit,
    onOpenMeta: ((MetaPreview) -> Unit)?,
    modifier: Modifier = Modifier,
) {
    var selectedQuality by remember { mutableStateOf<Int?>(null) }
    var qualityMenuOpen by remember { mutableStateOf(false) }
    var showDetails by rememberSaveable { mutableStateOf(false) }
    var settingsAtOpen by remember { mutableStateOf<PenguPlaySource.State?>(null) }
    val closeSettings = {
        val previous = settingsAtOpen
        settingsAtOpen = null
        if (previous != null && PenguPlaySource.snapshot() != previous) onRefresh()
    }
    val quality = selectedQuality.takeIf { it in qualityOptions }
    val visibleSources = sources.filter { quality == null || it.quality == quality }

    val colors = MaterialTheme.colorScheme
    PlatformBackHandler(enabled = settingsAtOpen != null, onBack = closeSettings)
    Surface(modifier = modifier, color = colors.surfaceContainerLow) {
        Column {
            if (settingsAtOpen != null) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Server settings", Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
                    TextButton(onClick = closeSettings) { Text("Done") }
                }
                HorizontalDivider()
                LazyColumn(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 8.dp)) {
                    sourcesSettingsContent(isTablet = false)
                }
                return@Column
            }
            Row(
                modifier = Modifier.fillMaxWidth().padding(16.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (!poster.isNullOrBlank()) {
                    NuvioAsyncImage(
                        model = poster,
                        contentDescription = null,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier.size(48.dp, 68.dp).clip(RoundedCornerShape(6.dp)),
                    )
                }
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    Text(title, style = MaterialTheme.typography.titleMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    episodeLabel?.let {
                        Text(it, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    Text(
                        listOfNotNull(playbackStatus, serverLabel).joinToString(" · "),
                        style = MaterialTheme.typography.labelMedium,
                        color = colors.primary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Row(modifier = Modifier.padding(start = 8.dp, bottom = 6.dp)) {
                TextButton(onClick = onDownload) {
                    Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(18.dp))
                    Text("Download", modifier = Modifier.padding(start = 6.dp))
                }
                if (onOpenEpisodes != null) TextButton(onClick = onOpenEpisodes) { Text("Episodes") }
                TextButton(onClick = onFullscreen) { Text("Full player") }
            }
            TabRow(selectedTabIndex = if (showDetails) 1 else 0, containerColor = colors.surfaceContainerLow) {
                Tab(selected = !showDetails, onClick = { showDetails = false }, text = { Text("Sources") })
                Tab(selected = showDetails, onClick = { showDetails = true }, text = { Text("Details") })
            }
            if (showDetails) {
                DesktopPlaybackDetails(meta, onOpenMeta)
                return@Column
            }
            Row(
                modifier = Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    "${visibleSources.size} sources",
                    modifier = Modifier.weight(1f),
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.onSurfaceVariant,
                )
                if (qualityOptions.isNotEmpty()) {
                    Box {
                        TextButton(onClick = { qualityMenuOpen = true }) {
                            Text(quality?.let { "${it}p" } ?: "Quality")
                        }
                        DropdownMenu(expanded = qualityMenuOpen, onDismissRequest = { qualityMenuOpen = false }) {
                            (listOf<Int?>(null) + qualityOptions).forEach { option ->
                                DropdownMenuItem(
                                    text = { Text(option?.let { "${it}p" } ?: "All qualities") },
                                    onClick = {
                                        selectedQuality = option
                                        qualityMenuOpen = false
                                    },
                                )
                            }
                        }
                    }
                }
                IconButton(onClick = onRefresh, enabled = !isLoading) {
                    Icon(Icons.Rounded.Refresh, contentDescription = "Refresh sources")
                }
                IconButton(onClick = { settingsAtOpen = PenguPlaySource.snapshot() }) {
                    Icon(Icons.Rounded.Settings, contentDescription = "Server settings")
                }
            }
            if (isLoading) LinearProgressIndicator(Modifier.fillMaxWidth().height(2.dp)) else HorizontalDivider()
            LazyColumn(modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp)) {
                visibleSources.groupBy {
                    if (it.filterId == VortexBuiltinAddon.ADDON_ID) VortexBuiltinAddon.NAME else it.addonName
                }.forEach { (addon, entries) ->
                    if (addon.isNotBlank()) item {
                        Text(
                            addon,
                            modifier = Modifier.padding(start = 8.dp, top = 12.dp, bottom = 4.dp),
                            color = colors.onSurfaceVariant,
                            style = MaterialTheme.typography.labelSmall,
                        )
                    }
                    items(entries, key = { it.index }) { source ->
                        val details = listOfNotNull(
                            source.quality?.let { "${it}p" },
                            source.formattedSize.takeIf { it.isNotBlank() },
                        ).joinToString(" · ").ifBlank { source.subtitle }
                        ListItem(
                            headlineContent = { Text(source.label, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            supportingContent = details.takeIf { it.isNotBlank() }?.let {
                                { Text(it, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                            },
                            leadingContent = {
                                Icon(
                                    if (source.isCurrent) Icons.Rounded.Check else Icons.Rounded.PlayArrow,
                                    contentDescription = if (source.isCurrent) "Current source" else null,
                                    tint = if (source.isCurrent) colors.primary else colors.onSurfaceVariant,
                                    modifier = Modifier.size(18.dp),
                                )
                            },
                            colors = ListItemDefaults.colors(
                                containerColor = if (source.isCurrent) colors.secondaryContainer else colors.surfaceContainerLow,
                            ),
                            modifier = Modifier.clip(RoundedCornerShape(8.dp))
                                .clickable(enabled = source.isEnabled && !source.isCurrent) { onSelectSource(source.index) },
                        )
                    }
                }
                if (!isLoading && visibleSources.isEmpty()) item {
                    Text(
                        if (quality == null) "No sources available" else "No sources at this quality",
                        modifier = Modifier.padding(12.dp),
                        color = colors.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

@Composable
private fun DesktopPlaybackDetails(meta: MetaDetails?, onOpenMeta: ((MetaPreview) -> Unit)?) {
    val companies = (meta?.networks.orEmpty() + meta?.productionCompanies.orEmpty())
        .distinctBy { it.name.lowercase() }
    val cast = meta?.cast.orEmpty()
    val recommendations by produceState(meta?.moreLikeThis.orEmpty(), meta) {
        val title = meta ?: return@produceState
        value = title.moreLikeThis
        if (value.isNotEmpty()) return@produceState
        val genre = title.genres.firstOrNull() ?: return@produceState
        val isAnime = title.id.startsWith("anilist:")
        try {
            value = fetchCatalogPage(
                manifestUrl = if (isAnime) VORTEX_ANIME else VORTEX_CINEMETA,
                type = if (title.type == "movie") "movie" else "series",
                catalogId = when {
                    isAnime && title.type == "movie" -> "vortex.anime_movies"
                    isAnime -> "vortex.anime"
                    else -> "top"
                },
                genre = if (isAnime) genre else TmdbGenres.toCinemetaGenre(genre),
                skip = 0,
                maxItems = 16,
            ).items.filter { it.id != title.id }.distinctBy { it.id }.take(12)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            // The title's other metadata is still available.
        }
    }
    LazyColumn(
        modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        meta?.description?.takeIf(String::isNotBlank)?.let { overview ->
            item {
                Text(overview, modifier = Modifier.padding(horizontal = 16.dp), style = MaterialTheme.typography.bodyMedium)
            }
        }
        if (cast.isNotEmpty()) item { CompanionCastSection(cast) }
        if (companies.isNotEmpty()) item { CompanionCompaniesSection(companies) }
        if (recommendations.isNotEmpty()) item { CompanionMoreLikeThisSection(recommendations, onOpenMeta) }
        if (meta?.description.isNullOrBlank() && cast.isEmpty() && companies.isEmpty() && recommendations.isEmpty()) {
            item { Text("Title details are unavailable", modifier = Modifier.padding(horizontal = 16.dp)) }
        }
    }
}
