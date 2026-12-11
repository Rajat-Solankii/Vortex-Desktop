package com.nuvio.app.features.player

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Fullscreen
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.nuvio.app.core.ui.NuvioAsyncImage as AsyncImage
import com.nuvio.app.core.ui.PlatformBackHandler
import com.nuvio.app.core.ui.nuvio
import com.nuvio.app.features.addons.PenguPlaySource
import com.nuvio.app.features.addons.VORTEX_ANIME
import com.nuvio.app.features.addons.VORTEX_CINEMETA
import com.nuvio.app.features.catalog.fetchCatalogPage
import com.nuvio.app.features.details.MetaCompany
import com.nuvio.app.features.details.MetaDetails
import com.nuvio.app.features.details.MetaPerson
import com.nuvio.app.features.details.MetaTrailer
import com.nuvio.app.features.details.MetaVideo
import com.nuvio.app.features.details.youtubePlaybackUrl
import com.nuvio.app.features.home.MetaPreview
import com.nuvio.app.features.settings.sourcesSettingsContent
import com.nuvio.app.features.streams.StreamItem
import com.nuvio.app.features.taste.TmdbGenres
import com.nuvio.app.features.vortex.AnilumosAnimeBackend
import com.nuvio.app.features.vortex.VortexServers
import com.nuvio.app.features.watching.application.WatchingState
import com.nuvio.app.features.watchprogress.WatchProgressEntry
import com.nuvio.app.features.watchprogress.buildPlaybackVideoId
import kotlinx.coroutines.CancellationException

private val CompanionBg = Color(0xFF0A0C12)
private val CompanionCardBg = Color(0xFF131722)
private val CompanionCardBorder = Color.White.copy(alpha = 0.09f)
private val CompanionChipBg = Color.White.copy(alpha = 0.08f)
private val CompanionTextPrimary = Color.White
private val CompanionTextSecondary = Color(0xFFA9B3C4)

internal enum class CompanionQuickAction {
    Servers,
    Share,
    Download,
    Fullscreen,
}

internal fun resolveCompanionQuickActions(
    hasShare: Boolean,
    hasDownload: Boolean,
    hasFullscreen: Boolean = false,
): List<CompanionQuickAction> = buildList {
    add(CompanionQuickAction.Servers)
    if (hasShare) add(CompanionQuickAction.Share)
    if (hasDownload) add(CompanionQuickAction.Download)
    if (hasFullscreen) add(CompanionQuickAction.Fullscreen)
}

internal fun StreamItem.displayServerLabel(): String {
    val direct = playableDirectUrl.orEmpty()
    val ext = externalUrl.orEmpty()
    AnilumosAnimeBackend.displayNameForStreamUrl(direct)?.let { return it }
    AnilumosAnimeBackend.displayNameForStreamUrl(ext)?.let { return it }
    VortexServers.serverFor(direct)?.let { return it.displayName }
    VortexServers.serverFor(ext)?.let { return it.displayName }
    return streamLabel.ifBlank { addonName.ifBlank { "Server" } }
}

internal fun resolveSelectedServerIndex(
    servers: List<StreamItem>,
    activeSourceUrl: String,
    activeVortexEmbedUrl: String?,
    activeServerLabel: String?,
): Int {
    if (servers.isEmpty()) return -1
    val candidateUrls = listOfNotNull(
        activeVortexEmbedUrl?.trim()?.takeIf { it.isNotEmpty() },
        activeSourceUrl.trim().takeIf { it.isNotEmpty() },
    )
    for (candidate in candidateUrls) {
        val exactIndex = servers.indexOfFirst { stream ->
            val streamUrls = listOfNotNull(stream.playableDirectUrl?.trim(), stream.externalUrl?.trim())
            candidate in streamUrls
        }
        if (exactIndex >= 0) return exactIndex

        val activeVortexServer = VortexServers.serverFor(candidate)
        if (activeVortexServer != null) {
            val serverIndex = servers.indexOfFirst { stream ->
                stream.playableDirectUrl?.let(VortexServers::serverFor) == activeVortexServer ||
                    stream.externalUrl?.let(VortexServers::serverFor) == activeVortexServer
            }
            if (serverIndex >= 0) return serverIndex
        }

        val activeAnilumos = AnilumosAnimeBackend.parseStreamUrl(candidate)
        if (activeAnilumos != null) {
            val anilumosIndex = servers.indexOfFirst { stream ->
                val spec = AnilumosAnimeBackend.parseStreamUrl(stream.playableDirectUrl)
                    ?: AnilumosAnimeBackend.parseStreamUrl(stream.externalUrl)
                spec != null && spec.provider == activeAnilumos.provider && spec.audio == activeAnilumos.audio
            }
            if (anilumosIndex >= 0) return anilumosIndex
        }
    }

    val normalizedLabel = activeServerLabel?.trim()?.takeIf { it.isNotEmpty() }
    if (normalizedLabel != null) {
        val labelIndex = servers.indexOfFirst { stream ->
            stream.displayServerLabel().equals(normalizedLabel, ignoreCase = true) ||
                stream.streamLabel.equals(normalizedLabel, ignoreCase = true)
        }
        if (labelIndex >= 0) return labelIndex
    }
    return -1
}

@Composable
internal fun PlayerPortraitCompanion(
    title: String,
    logo: String?,
    poster: String?,
    meta: MetaDetails?,
    activeSeasonNumber: Int?,
    activeEpisodeNumber: Int?,
    activeEpisodeTitle: String?,
    activePauseDescription: String?,
    activeServerLabel: String?,
    activeSourceUrl: String,
    activeVortexEmbedUrl: String?,
    isExtractingStream: Boolean,
    allServers: List<StreamItem>,
    isSourcesLoading: Boolean,
    videos: List<MetaVideo>,
    watchProgressByVideoId: Map<String, WatchProgressEntry>,
    watchedKeys: Set<String>,
    blurUnwatchedEpisodes: Boolean,
    parentMetaId: String,
    parentMetaType: String,
    onSelectServer: (index: Int, stream: StreamItem) -> Unit,
    onRefreshServers: () -> Unit,
    onOpenSourcesSheet: () -> Unit,
    onSelectEpisode: (MetaVideo) -> Unit,
    onOpenEpisodesSheet: () -> Unit,
    onOpenMeta: ((MetaPreview) -> Unit)?,
    onShare: (() -> Unit)? = null,
    onDownload: (() -> Unit)? = null,
    onFullscreen: (() -> Unit)? = null,
    qualityOptions: List<Int> = emptyList(),
    penguStatusNote: String? = null,
    allowServerSettings: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val accent = MaterialTheme.nuvio.colors.accent
    val listState = rememberLazyListState()
    val effectiveLogo = meta?.logo?.takeIf { it.isNotBlank() } ?: logo?.takeIf { it.isNotBlank() }
    val effectiveTitle = meta?.name?.takeIf { it.isNotBlank() } ?: title
    val effectiveOverview = activePauseDescription?.takeIf { it.isNotBlank() }
        ?: meta?.description?.takeIf { it.isNotBlank() }
        ?: ""
    var overviewExpanded by remember(effectiveOverview) { mutableStateOf(false) }
    var selectedQuality by remember { mutableStateOf<Int?>(null) }
    var qualityMenuOpen by remember { mutableStateOf(false) }
    var settingsAtOpen by remember { mutableStateOf<PenguPlaySource.State?>(null) }
    val closeServerSettings = {
        val previous = settingsAtOpen
        settingsAtOpen = null
        if (previous != null && PenguPlaySource.snapshot() != previous) {
            onRefreshServers()
        }
    }
    val activeQualityFilter = selectedQuality.takeIf { it in qualityOptions }
    val filteredServers = remember(allServers, activeQualityFilter) {
        if (activeQualityFilter == null) allServers else allServers.filter { it.playbackQuality() == activeQualityFilter }
    }

    val selectedServerIndex = remember(filteredServers, activeSourceUrl, activeVortexEmbedUrl, activeServerLabel) {
        resolveSelectedServerIndex(
            servers = filteredServers,
            activeSourceUrl = activeSourceUrl,
            activeVortexEmbedUrl = activeVortexEmbedUrl,
            activeServerLabel = activeServerLabel,
        )
    }

    val seasons = remember(videos) {
        videos.mapNotNull { it.season }
            .distinct()
            .sortedWith(compareBy { if (it == 0) Int.MAX_VALUE else it })
    }
    var selectedSeason by remember(videos, activeSeasonNumber) {
        mutableStateOf(
            activeSeasonNumber?.takeIf { it in seasons }
                ?: seasons.firstOrNull(),
        )
    }
    LaunchedEffect(activeSeasonNumber, seasons) {
        if (activeSeasonNumber != null && activeSeasonNumber in seasons) {
            selectedSeason = activeSeasonNumber
        } else if (selectedSeason == null && seasons.isNotEmpty()) {
            selectedSeason = seasons.firstOrNull()
        }
    }

    val seasonEpisodes = remember(videos, selectedSeason) {
        val targetSeason = selectedSeason
        if (targetSeason == null) {
            videos
        } else {
            videos.filter { it.season == targetSeason }
        }
    }

    val companies = remember(meta) {
        (meta?.networks.orEmpty() + meta?.productionCompanies.orEmpty()).distinctBy { it.name.lowercase() }
    }
    val quickActions = remember(onShare, onDownload, onFullscreen) {
        resolveCompanionQuickActions(
            hasShare = onShare != null,
            hasDownload = onDownload != null,
            hasFullscreen = onFullscreen != null,
        )
    }
    val moreLikeThis by produceState(meta?.moreLikeThis.orEmpty(), meta) {
        val titleMeta = meta ?: return@produceState
        value = titleMeta.moreLikeThis
        if (value.isNotEmpty()) return@produceState
        val genre = titleMeta.genres.firstOrNull() ?: return@produceState
        val isAnime = titleMeta.id.startsWith("anilist:")
        try {
            value = fetchCatalogPage(
                manifestUrl = if (isAnime) VORTEX_ANIME else VORTEX_CINEMETA,
                type = if (titleMeta.type == "movie") "movie" else "series",
                catalogId = when {
                    isAnime && titleMeta.type == "movie" -> "vortex.anime_movies"
                    isAnime -> "vortex.anime"
                    else -> "top"
                },
                genre = if (isAnime) genre else TmdbGenres.toCinemetaGenre(genre),
                skip = 0,
                maxItems = 16,
            ).items.filter { it.id != titleMeta.id }.distinctBy { it.id }.take(12)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            // Metadata details stay intact if catalog lookup fails.
        }
    }

    PlatformBackHandler(enabled = settingsAtOpen != null, onBack = closeServerSettings)

    if (settingsAtOpen != null) {
        Box(modifier = modifier.background(CompanionBg)) {
            Column(
                modifier = Modifier
                    .widthIn(max = 840.dp)
                    .fillMaxSize()
                    .align(Alignment.TopCenter),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "Server settings",
                        color = CompanionTextPrimary,
                        fontSize = 18.sp,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = closeServerSettings) {
                        Text("Done", color = accent, fontWeight = FontWeight.SemiBold)
                    }
                }
                HorizontalDivider(color = CompanionCardBorder)
                LazyColumn(
                    modifier = Modifier.weight(1f).fillMaxWidth().padding(horizontal = 12.dp),
                ) {
                    sourcesSettingsContent(isTablet = false)
                }
            }
        }
        return
    }

    Box(
        modifier = modifier
            .background(CompanionBg),
    ) {
        LazyColumn(
            state = listState,
            modifier = Modifier
                .fillMaxSize()
                .widthIn(max = 1040.dp)
                .align(Alignment.TopCenter),
            contentPadding = PaddingValues(top = 18.dp, bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            item(key = "hero_info") {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 20.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    if (effectiveLogo != null) {
                        AsyncImage(
                            model = effectiveLogo,
                            contentDescription = effectiveTitle,
                            contentScale = ContentScale.Fit,
                            modifier = Modifier
                                .height(58.dp)
                                .widthIn(max = 280.dp),
                        )
                    } else {
                        Text(
                            text = effectiveTitle,
                            color = CompanionTextPrimary,
                            fontSize = 24.sp,
                            fontWeight = FontWeight.Bold,
                            textAlign = TextAlign.Center,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }

                    CompanionMetaChipsRow(
                        activeSeasonNumber = activeSeasonNumber,
                        activeEpisodeNumber = activeEpisodeNumber,
                        activeServerLabel = activeServerLabel,
                        meta = meta,
                        accent = accent,
                    )

                    val subLineParts = buildList {
                        if (!activeEpisodeTitle.isNullOrBlank()) add(activeEpisodeTitle)
                        val genres = meta?.genres.orEmpty().take(3).joinToString(" · ")
                        if (genres.isNotBlank()) add(genres)
                    }
                    if (subLineParts.isNotEmpty()) {
                        Text(
                            text = subLineParts.joinToString("  •  "),
                            color = CompanionTextSecondary,
                            fontSize = 12.sp,
                            textAlign = TextAlign.Center,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }

                    if (effectiveOverview.isNotBlank()) {
                        Column(
                            modifier = Modifier
                                .widthIn(max = 680.dp)
                                .clickable { overviewExpanded = !overviewExpanded },
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Text(
                                text = effectiveOverview,
                                color = CompanionTextSecondary,
                                fontSize = 13.sp,
                                lineHeight = 19.sp,
                                textAlign = TextAlign.Center,
                                maxLines = if (overviewExpanded) Int.MAX_VALUE else 3,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = if (overviewExpanded) "Show less" else "Read more",
                                color = accent,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.padding(top = 4.dp),
                            )
                        }
                    }

                    CompanionQuickActionsRow(
                        quickActions = quickActions,
                        serverCount = allServers.size,
                        onOpenSourcesSheet = onOpenSourcesSheet,
                        onShare = onShare,
                        onDownload = onDownload,
                        onFullscreen = onFullscreen,
                        accent = accent,
                    )
                }
            }

            item(key = "servers_strip") {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 20.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "Servers",
                            color = CompanionTextPrimary,
                            fontSize = 16.sp,
                            fontWeight = FontWeight.SemiBold,
                        )
                        if (filteredServers.isNotEmpty() || allServers.isNotEmpty()) {
                            Spacer(Modifier.width(8.dp))
                            Surface(
                                shape = RoundedCornerShape(999.dp),
                                color = CompanionChipBg,
                            ) {
                                Text(
                                    text = "${filteredServers.size}",
                                    color = CompanionTextSecondary,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.Medium,
                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                                )
                            }
                        }
                        Spacer(Modifier.weight(1f))
                        if (qualityOptions.isNotEmpty()) {
                            Box {
                                Surface(
                                    onClick = { qualityMenuOpen = true },
                                    shape = RoundedCornerShape(999.dp),
                                    color = if (activeQualityFilter != null) accent.copy(alpha = 0.22f) else CompanionChipBg,
                                    border = BorderStroke(1.dp, if (activeQualityFilter != null) accent else CompanionCardBorder),
                                ) {
                                    Text(
                                        text = activeQualityFilter?.let { "${it}p" } ?: "Quality",
                                        color = if (activeQualityFilter != null) accent else CompanionTextSecondary,
                                        fontSize = 11.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                                    )
                                }
                                DropdownMenu(
                                    expanded = qualityMenuOpen,
                                    onDismissRequest = { qualityMenuOpen = false },
                                ) {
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
                            Spacer(Modifier.width(8.dp))
                        }
                        if (isSourcesLoading) {
                            CircularProgressIndicator(
                                color = accent,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(16.dp),
                            )
                            Spacer(Modifier.width(10.dp))
                        }
                        IconButton(
                            onClick = onRefreshServers,
                            modifier = Modifier.size(30.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Refresh,
                                contentDescription = "Refresh servers",
                                tint = CompanionTextSecondary,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                        if (allowServerSettings) {
                            IconButton(
                                onClick = { settingsAtOpen = PenguPlaySource.snapshot() },
                                modifier = Modifier.size(30.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Settings,
                                    contentDescription = "Server settings",
                                    tint = CompanionTextSecondary,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                        Spacer(Modifier.width(6.dp))
                        Text(
                            text = "All sources",
                            color = accent,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier
                                .clip(RoundedCornerShape(6.dp))
                                .clickable(onClick = onOpenSourcesSheet)
                                .padding(horizontal = 6.dp, vertical = 4.dp),
                        )
                    }

                    if (!penguStatusNote.isNullOrBlank()) {
                        Text(
                            text = penguStatusNote,
                            color = CompanionTextSecondary,
                            fontSize = 12.sp,
                            modifier = Modifier.padding(horizontal = 20.dp),
                        )
                    }

                    if (filteredServers.isEmpty()) {
                        Surface(
                            shape = RoundedCornerShape(12.dp),
                            color = CompanionCardBg,
                            border = BorderStroke(1.dp, CompanionCardBorder),
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 20.dp),
                        ) {
                            Text(
                                text = when {
                                    allServers.isNotEmpty() && activeQualityFilter != null -> "No sources at ${activeQualityFilter}p."
                                    isSourcesLoading -> "Scanning available servers..."
                                    else -> "No servers found yet. Tap refresh to scan."
                                },
                                color = CompanionTextSecondary,
                                fontSize = 13.sp,
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 14.dp),
                            )
                        }
                    } else {
                        LazyRow(
                            contentPadding = PaddingValues(horizontal = 20.dp),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            itemsIndexed(
                                items = filteredServers,
                                key = { index, item -> "${item.addonId}:${item.playableDirectUrl ?: item.externalUrl ?: item.streamLabel}#$index" },
                            ) { index, stream ->
                                CompanionServerCard(
                                    stream = stream,
                                    isSelected = index == selectedServerIndex,
                                    isExtracting = index == selectedServerIndex && isExtractingStream,
                                    accent = accent,
                                    onClick = {
                                        val origIdx = allServers.indexOf(stream).takeIf { it >= 0 } ?: index
                                        onSelectServer(origIdx, stream)
                                    },
                                )
                            }
                        }
                    }
                }
            }

            if (videos.isNotEmpty()) {
                if (seasons.size > 1) {
                    item(key = "seasons_strip") {
                        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            Text(
                                text = "Seasons",
                                color = CompanionTextPrimary,
                                fontSize = 16.sp,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.padding(horizontal = 20.dp),
                            )
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .horizontalScroll(rememberScrollState())
                                    .padding(horizontal = 20.dp),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                seasons.forEach { season ->
                                    val selected = season == selectedSeason
                                    val bgColor by animateColorAsState(
                                        if (selected) accent else CompanionChipBg,
                                    )
                                    Surface(
                                        onClick = { selectedSeason = season },
                                        shape = RoundedCornerShape(999.dp),
                                        color = bgColor,
                                        border = BorderStroke(
                                            1.dp,
                                            if (selected) accent else CompanionCardBorder,
                                        ),
                                    ) {
                                        Text(
                                            text = if (season == 0) "Specials" else "Season $season",
                                            color = CompanionTextPrimary,
                                            fontSize = 12.sp,
                                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 7.dp),
                                        )
                                    }
                                }
                            }
                        }
                    }
                }

                item(key = "episodes_header") {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 20.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "Episodes",
                            color = CompanionTextPrimary,
                            fontSize = 16.sp,
                            fontWeight = FontWeight.SemiBold,
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(
                            text = "${seasonEpisodes.size} in season",
                            color = CompanionTextSecondary,
                            fontSize = 12.sp,
                        )
                        Spacer(Modifier.weight(1f))
                        Surface(
                            onClick = onOpenEpisodesSheet,
                            shape = RoundedCornerShape(999.dp),
                            color = CompanionChipBg,
                            border = BorderStroke(1.dp, CompanionCardBorder),
                        ) {
                            Text(
                                text = "Full list",
                                color = CompanionTextPrimary,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Medium,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 5.dp),
                            )
                        }
                    }
                }

                itemsIndexed(
                    items = seasonEpisodes,
                    key = { index, ep -> "ep:${ep.id}:${ep.season}:${ep.episode}#$index" },
                ) { _, ep ->
                    val isCurrent = ep.season == activeSeasonNumber && ep.episode == activeEpisodeNumber
                    val episodeVideoId = buildPlaybackVideoId(
                        parentMetaId = parentMetaId,
                        seasonNumber = ep.season,
                        episodeNumber = ep.episode,
                        fallbackVideoId = ep.id,
                    )
                    val progressEntry = watchProgressByVideoId[episodeVideoId] ?: watchProgressByVideoId[ep.id]
                    val isWatched = progressEntry?.isEffectivelyCompleted == true ||
                        WatchingState.isEpisodeWatched(
                            watchedKeys = watchedKeys,
                            metaType = parentMetaType,
                            metaId = parentMetaId,
                            episode = ep,
                        )
                    CompanionEpisodeRow(
                        episode = ep,
                        fallbackPoster = meta?.background ?: meta?.poster ?: poster,
                        progressFraction = progressEntry?.progressPercent
                            ?.takeIf { it > 0f && !isWatched }
                            ?.let { (it / 100f).coerceIn(0f, 1f) },
                        isCurrent = isCurrent,
                        isWatched = isWatched,
                        blurUnwatched = blurUnwatchedEpisodes && !isWatched && !isCurrent,
                        accent = accent,
                        onClick = { onSelectEpisode(ep) },
                    )
                }
            }

            val trailers = meta?.trailers.orEmpty()
            if (trailers.isNotEmpty()) {
                item(key = "trailers_section") {
                    CompanionTrailersSection(trailers = trailers)
                }
            }

            val cast = meta?.cast.orEmpty()
            if (cast.isNotEmpty()) {
                item(key = "cast_section") {
                    CompanionCastSection(cast = cast)
                }
            }

            if (companies.isNotEmpty()) {
                item(key = "companies_section") {
                    CompanionCompaniesSection(companies = companies)
                }
            }

            if (moreLikeThis.isNotEmpty()) {
                item(key = "more_like_this_section") {
                    CompanionMoreLikeThisSection(
                        items = moreLikeThis,
                        onOpenMeta = onOpenMeta,
                    )
                }
            }

            item(key = "bottom_inset") {
                Spacer(Modifier.navigationBarsPadding().height(12.dp))
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun CompanionMetaChipsRow(
    activeSeasonNumber: Int?,
    activeEpisodeNumber: Int?,
    activeServerLabel: String?,
    meta: MetaDetails?,
    accent: Color,
) {
    val chips = buildList {
        if (activeSeasonNumber != null && activeEpisodeNumber != null) {
            add("S${activeSeasonNumber} E${activeEpisodeNumber}" to true)
        }
        activeServerLabel?.takeIf { it.isNotBlank() }?.let { add(it to false) }
        meta?.releaseInfo?.takeIf { it.isNotBlank() }?.let { add(it to false) }
        meta?.runtime?.takeIf { it.isNotBlank() }?.let { add(it to false) }
        meta?.imdbRating?.takeIf { it.isNotBlank() }?.let { add("★ $it" to false) }
        meta?.status?.takeIf { it.isNotBlank() }?.let { add(it to false) }
    }
    if (chips.isEmpty()) return

    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        chips.forEach { (label, highlighted) ->
            Surface(
                shape = RoundedCornerShape(999.dp),
                color = if (highlighted) accent.copy(alpha = 0.22f) else CompanionChipBg,
                border = BorderStroke(
                    1.dp,
                    if (highlighted) accent.copy(alpha = 0.5f) else CompanionCardBorder,
                ),
            ) {
                Text(
                    text = label,
                    color = if (highlighted) accent else CompanionTextPrimary,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun CompanionQuickActionsRow(
    quickActions: List<CompanionQuickAction>,
    serverCount: Int,
    onOpenSourcesSheet: () -> Unit,
    onShare: (() -> Unit)?,
    onDownload: (() -> Unit)?,
    onFullscreen: (() -> Unit)?,
    accent: Color,
) {
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally),
        verticalArrangement = Arrangement.spacedBy(8.dp),
        modifier = Modifier.padding(top = 4.dp),
    ) {
        quickActions.forEach { action ->
            when (action) {
                CompanionQuickAction.Servers -> {
                    val label = if (serverCount > 0) "Servers ($serverCount)" else "Servers"
                    CompanionActionPill(
                        icon = Icons.Rounded.Tune,
                        label = label,
                        accent = accent,
                        highlighted = true,
                        onClick = onOpenSourcesSheet,
                    )
                }
                CompanionQuickAction.Share -> {
                    if (onShare != null) {
                        CompanionActionPill(
                            icon = Icons.Rounded.Share,
                            label = "Share",
                            accent = accent,
                            highlighted = false,
                            onClick = onShare,
                        )
                    }
                }
                CompanionQuickAction.Download -> {
                    if (onDownload != null) {
                        CompanionActionPill(
                            icon = Icons.Rounded.Download,
                            label = "Download",
                            accent = accent,
                            highlighted = false,
                            onClick = onDownload,
                        )
                    }
                }
                CompanionQuickAction.Fullscreen -> {
                    if (onFullscreen != null) {
                        CompanionActionPill(
                            icon = Icons.Rounded.Fullscreen,
                            label = "Full player",
                            accent = accent,
                            highlighted = false,
                            onClick = onFullscreen,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun CompanionActionPill(
    icon: ImageVector,
    label: String,
    accent: Color,
    highlighted: Boolean,
    onClick: () -> Unit,
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(999.dp),
        color = if (highlighted) accent.copy(alpha = 0.16f) else CompanionCardBg,
        border = BorderStroke(
            1.dp,
            if (highlighted) accent.copy(alpha = 0.55f) else CompanionCardBorder,
        ),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = label,
                tint = if (highlighted) accent else CompanionTextPrimary,
                modifier = Modifier.size(16.dp),
            )
            Text(
                text = label,
                color = CompanionTextPrimary,
                fontSize = 12.sp,
                fontWeight = FontWeight.SemiBold,
            )
        }
    }
}

@Composable
private fun CompanionServerCard(
    stream: StreamItem,
    isSelected: Boolean,
    isExtracting: Boolean,
    accent: Color,
    onClick: () -> Unit,
) {
    val label = stream.displayServerLabel()
    val subtitle = stream.streamSubtitle?.takeIf { it.isNotBlank() } ?: stream.addonName
    val statusText = when {
        isSelected && isExtracting -> "Extracting..."
        isSelected -> "Playing"
        else -> "Switch"
    }
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(14.dp),
        color = if (isSelected) accent.copy(alpha = 0.14f) else CompanionCardBg,
        border = BorderStroke(
            width = if (isSelected) 1.5.dp else 1.dp,
            color = if (isSelected) accent else CompanionCardBorder,
        ),
        modifier = Modifier.width(168.dp),
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 11.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    text = label,
                    color = CompanionTextPrimary,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
            }
            if (subtitle.isNotBlank()) {
                Text(
                    text = subtitle,
                    color = CompanionTextSecondary,
                    fontSize = 11.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Surface(
                shape = RoundedCornerShape(999.dp),
                color = if (isSelected) accent.copy(alpha = 0.25f) else CompanionChipBg,
            ) {
                Text(
                    text = statusText,
                    color = if (isSelected) accent else CompanionTextSecondary,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                )
            }
        }
    }
}

@Composable
private fun CompanionEpisodeRow(
    episode: MetaVideo,
    fallbackPoster: String?,
    progressFraction: Float?,
    isCurrent: Boolean,
    isWatched: Boolean,
    blurUnwatched: Boolean,
    accent: Color,
    onClick: () -> Unit,
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(14.dp),
        color = if (isCurrent) accent.copy(alpha = 0.12f) else CompanionCardBg,
        border = BorderStroke(
            width = if (isCurrent) 1.4.dp else 1.dp,
            color = if (isCurrent) accent else CompanionCardBorder,
        ),
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp),
    ) {
        Row(
            modifier = Modifier.padding(10.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .width(138.dp)
                    .height(78.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(Color.Black),
            ) {
                val imageModel = episode.thumbnail?.takeIf { it.isNotBlank() }
                    ?: episode.seasonPoster?.takeIf { it.isNotBlank() }
                    ?: fallbackPoster
                if (imageModel != null) {
                    AsyncImage(
                        model = imageModel,
                        contentDescription = episode.title,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier
                            .fillMaxSize()
                            .then(if (blurUnwatched) Modifier.blur(12.dp) else Modifier),
                    )
                }
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(
                            Brush.verticalGradient(
                                listOf(Color.Transparent, Color.Black.copy(alpha = 0.65f)),
                            ),
                        ),
                )
                val epLabel = episode.episode?.let { "E$it" } ?: "EP"
                Surface(
                    shape = RoundedCornerShape(6.dp),
                    color = Color.Black.copy(alpha = 0.72f),
                    modifier = Modifier
                        .align(Alignment.TopStart)
                        .padding(6.dp),
                ) {
                    Text(
                        text = epLabel,
                        color = CompanionTextPrimary,
                        fontSize = 10.sp,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                    )
                }
                if (isWatched) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .padding(6.dp)
                            .size(18.dp)
                            .clip(CircleShape)
                            .background(accent),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Check,
                            contentDescription = "Watched",
                            tint = Color.White,
                            modifier = Modifier.size(12.dp),
                        )
                    }
                }
                if (progressFraction != null && progressFraction > 0f) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(3.dp)
                            .align(Alignment.BottomCenter)
                            .background(Color.White.copy(alpha = 0.25f)),
                    ) {
                        Box(
                            modifier = Modifier
                                .fillMaxHeight()
                                .fillMaxWidth(progressFraction)
                                .background(accent),
                        )
                    }
                }
            }

            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    val numberPrefix = episode.episode?.let { "$it. " }.orEmpty()
                    Text(
                        text = "$numberPrefix${episode.title}",
                        color = CompanionTextPrimary,
                        fontSize = 14.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    if (isCurrent) {
                        Surface(
                            shape = RoundedCornerShape(999.dp),
                            color = accent.copy(alpha = 0.22f),
                        ) {
                            Text(
                                text = "Playing",
                                color = accent,
                                fontSize = 10.sp,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                            )
                        }
                    }
                }
                val runtimeOrDate = listOfNotNull(
                    episode.runtime?.takeIf { it > 0 }?.let { "${it}m" },
                    episode.released?.takeIf { it.isNotBlank() }?.take(10),
                ).joinToString(" · ")
                if (runtimeOrDate.isNotBlank()) {
                    Text(
                        text = runtimeOrDate,
                        color = CompanionTextSecondary,
                        fontSize = 11.sp,
                    )
                }
                val overview = episode.overview?.takeIf { it.isNotBlank() }
                if (overview != null && !blurUnwatched) {
                    Text(
                        text = overview,
                        color = CompanionTextSecondary,
                        fontSize = 12.sp,
                        lineHeight = 16.sp,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@Composable
private fun CompanionTrailersSection(trailers: List<MetaTrailer>) {
    val uriHandler = LocalUriHandler.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(
            text = "Trailers",
            color = CompanionTextPrimary,
            fontSize = 16.sp,
            fontWeight = FontWeight.SemiBold,
            modifier = Modifier.padding(horizontal = 20.dp),
        )
        LazyRow(
            contentPadding = PaddingValues(horizontal = 20.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            itemsIndexed(
                items = trailers,
                key = { index, t -> "${t.id}:${t.key}#$index" },
            ) { _, trailer ->
                val thumb = trailer.thumbnail?.takeIf { it.isNotBlank() }
                    ?: trailer.key.takeIf { it.isNotBlank() && trailer.site.equals("YouTube", ignoreCase = true) }
                        ?.let { "https://img.youtube.com/vi/$it/hqdefault.jpg" }
                Surface(
                    onClick = {
                        runCatching { uriHandler.openUri(trailer.youtubePlaybackUrl()) }
                    },
                    shape = RoundedCornerShape(12.dp),
                    color = CompanionCardBg,
                    border = BorderStroke(1.dp, CompanionCardBorder),
                    modifier = Modifier.width(196.dp),
                ) {
                    Column {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .aspectRatio(16f / 9f)
                                .background(Color.Black),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (thumb != null) {
                                AsyncImage(
                                    model = thumb,
                                    contentDescription = trailer.displayName ?: trailer.name,
                                    contentScale = ContentScale.Crop,
                                    modifier = Modifier.fillMaxSize(),
                                )
                            }
                            Box(
                                modifier = Modifier
                                    .size(38.dp)
                                    .clip(CircleShape)
                                    .background(Color.Black.copy(alpha = 0.68f)),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.PlayArrow,
                                    contentDescription = "Play trailer",
                                    tint = Color.White,
                                    modifier = Modifier.size(22.dp),
                                )
                            }
                        }
                        Column(
                            modifier = Modifier.padding(10.dp),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(
                                text = trailer.displayName?.takeIf { it.isNotBlank() } ?: trailer.name,
                                color = CompanionTextPrimary,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Medium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = trailer.type,
                                color = CompanionTextSecondary,
                                fontSize = 10.sp,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
internal fun CompanionCastSection(cast: List<MetaPerson>) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(
            text = "Cast",
            color = CompanionTextPrimary,
            fontSize = 16.sp,
            fontWeight = FontWeight.SemiBold,
            modifier = Modifier.padding(horizontal = 20.dp),
        )
        LazyRow(
            contentPadding = PaddingValues(horizontal = 20.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            itemsIndexed(
                items = cast,
                key = { index, person -> "${person.name}:${person.tmdbId ?: index}#$index" },
            ) { _, person ->
                Column(
                    modifier = Modifier.width(96.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .size(72.dp)
                            .clip(CircleShape)
                            .background(CompanionCardBg),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (!person.photo.isNullOrBlank()) {
                            AsyncImage(
                                model = person.photo,
                                contentDescription = person.name,
                                contentScale = ContentScale.Crop,
                                modifier = Modifier.fillMaxSize(),
                            )
                        } else {
                            Text(
                                text = person.name.firstOrNull()?.uppercase() ?: "?",
                                color = CompanionTextSecondary,
                                fontSize = 20.sp,
                                fontWeight = FontWeight.Bold,
                            )
                        }
                    }
                    Text(
                        text = person.name,
                        color = CompanionTextPrimary,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                        textAlign = TextAlign.Center,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (!person.role.isNullOrBlank()) {
                        Text(
                            text = person.role,
                            color = CompanionTextSecondary,
                            fontSize = 10.sp,
                            textAlign = TextAlign.Center,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}

@Composable
internal fun CompanionCompaniesSection(companies: List<MetaCompany>) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(
            text = "Network & Studios",
            color = CompanionTextPrimary,
            fontSize = 16.sp,
            fontWeight = FontWeight.SemiBold,
            modifier = Modifier.padding(horizontal = 20.dp),
        )
        LazyRow(
            contentPadding = PaddingValues(horizontal = 20.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            itemsIndexed(
                items = companies,
                key = { index, c -> "${c.name}#$index" },
            ) { _, company ->
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = CompanionCardBg,
                    border = BorderStroke(1.dp, CompanionCardBorder),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        if (!company.logo.isNullOrBlank()) {
                            AsyncImage(
                                model = company.logo,
                                contentDescription = company.name,
                                contentScale = ContentScale.Fit,
                                modifier = Modifier
                                    .widthIn(max = 56.dp)
                                    .height(22.dp),
                            )
                        }
                        Text(
                            text = company.name,
                            color = CompanionTextPrimary,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Medium,
                        )
                    }
                }
            }
        }
    }
}

@Composable
internal fun CompanionMoreLikeThisSection(
    items: List<MetaPreview>,
    onOpenMeta: ((MetaPreview) -> Unit)?,
) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(
            text = "More Like This",
            color = CompanionTextPrimary,
            fontSize = 16.sp,
            fontWeight = FontWeight.SemiBold,
            modifier = Modifier.padding(horizontal = 20.dp),
        )
        LazyRow(
            contentPadding = PaddingValues(horizontal = 20.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            items(
                items = items,
                key = { "${it.type}:${it.id}" },
            ) { item ->
                Surface(
                    onClick = { onOpenMeta?.invoke(item) },
                    enabled = onOpenMeta != null,
                    shape = RoundedCornerShape(12.dp),
                    color = CompanionCardBg,
                    border = BorderStroke(1.dp, CompanionCardBorder),
                    modifier = Modifier.width(124.dp),
                ) {
                    Column {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .aspectRatio(2f / 3f)
                                .background(Color.Black),
                        ) {
                            val posterUrl = item.poster ?: item.landscapePoster
                            if (!posterUrl.isNullOrBlank()) {
                                AsyncImage(
                                    model = posterUrl,
                                    contentDescription = item.name,
                                    contentScale = ContentScale.Crop,
                                    modifier = Modifier.fillMaxSize(),
                                )
                            }
                            val rating = item.imdbRating?.takeIf { it.isNotBlank() }
                            if (rating != null) {
                                Surface(
                                    shape = RoundedCornerShape(6.dp),
                                    color = Color.Black.copy(alpha = 0.74f),
                                    modifier = Modifier
                                        .align(Alignment.TopEnd)
                                        .padding(6.dp),
                                ) {
                                    Row(
                                        modifier = Modifier.padding(horizontal = 5.dp, vertical = 2.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(2.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.Rounded.Star,
                                            contentDescription = null,
                                            tint = Color(0xFFFACC15),
                                            modifier = Modifier.size(10.dp),
                                        )
                                        Text(
                                            text = rating,
                                            color = Color.White,
                                            fontSize = 10.sp,
                                            fontWeight = FontWeight.SemiBold,
                                        )
                                    }
                                }
                            }
                        }
                        Text(
                            text = item.name,
                            color = CompanionTextPrimary,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 8.dp),
                        )
                    }
                }
            }
        }
    }
}
