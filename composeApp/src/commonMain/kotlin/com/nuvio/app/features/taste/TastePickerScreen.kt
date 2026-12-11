package com.nuvio.app.features.taste

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import coil3.compose.AsyncImage
import com.nuvio.app.core.ui.NuvioLoadingIndicator
import com.nuvio.app.core.ui.NuvioPrimaryButton
import com.nuvio.app.core.ui.nuvio
import com.nuvio.app.core.ui.nuvioFocusBorder
import com.nuvio.app.isDesktop
import kotlinx.coroutines.delay
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.stringResource

enum class TastePickerMode { Onboarding, Settings }

@Composable
internal fun TastePickerScreen(
    mode: TastePickerMode,
    onFinished: () -> Unit,
    onBack: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.nuvio.colors
    val taste by remember {
        TasteRepository.ensureLoaded()
        TasteRepository.taste
    }.collectAsStateWithLifecycle()

    var tab by rememberSaveable { mutableStateOf("movie") }
    var search by rememberSaveable { mutableStateOf("") }
    var debouncedSearch by remember { mutableStateOf("") }
    LaunchedEffect(search) {
        delay(320)
        debouncedSearch = search.trim()
    }

    val min = TasteRepository.MIN_PICKS_PER_TYPE
    val moviePicks = taste.picksOf("movie")
    val seriesPicks = taste.picksOf("series")
    val canContinue = moviePicks.size >= min && seriesPicks.size >= min

    val candidatesState by produceState<List<TasteCandidate>?>(
        initialValue = null,
        tab,
        debouncedSearch,
    ) {
        value = null
        value = if (debouncedSearch.isNotEmpty()) {
            TasteTmdb.search(tab, debouncedSearch)
        } else {
            val picks = TasteRepository.snapshot().picksOf(tab)
            val similar = if (picks.isNotEmpty()) TasteTmdb.similarTo(tab, picks).take(24) else emptyList()
            val starters = TasteTmdb.starterCandidates(tab)
            (similar + starters).distinctBy { it.id }
        }
    }

    val selectedTabPicks = taste.picksOf(tab)
    val similarSuggestions by produceState<List<TasteCandidate>>(
        initialValue = emptyList(),
        tab,
        selectedTabPicks.size,
    ) {
        value = if (debouncedSearch.isEmpty() && selectedTabPicks.isNotEmpty()) {
            TasteTmdb.similarTo(tab, selectedTabPicks).take(16)
        } else {
            emptyList()
        }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(colors.background)
            .statusBarsPadding()
            .navigationBarsPadding(),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .widthIn(max = if (isDesktop) 960.dp else 640.dp)
                .padding(horizontal = 20.dp, vertical = 16.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (onBack != null) {
                    com.nuvio.app.core.ui.NuvioBackButton(
                        onClick = onBack,
                        modifier = Modifier.padding(end = 12.dp),
                    )
                }
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = stringResource(Res.string.taste_title),
                        style = MaterialTheme.typography.headlineMedium,
                        fontWeight = FontWeight.Bold,
                        color = colors.textPrimary,
                    )
                    Spacer(Modifier.height(4.dp))
                    Text(
                        text = stringResource(Res.string.taste_subtitle, min),
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.textSecondary,
                    )
                }
                if (mode == TastePickerMode.Onboarding) {
                    TextButton(onClick = onFinished) {
                        Text(
                            text = stringResource(Res.string.taste_skip),
                            color = colors.textSecondary,
                        )
                    }
                }
            }

            Spacer(Modifier.height(14.dp))

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(CircleShape)
                    .background(colors.surfaceCard)
                    .padding(4.dp),
            ) {
                TasteTypeTab(
                    label = if (moviePicks.size >= min) {
                        stringResource(Res.string.taste_tab_movies_done)
                    } else {
                        stringResource(Res.string.taste_tab_movies, moviePicks.size, min)
                    },
                    selected = tab == "movie",
                    onClick = { tab = "movie" },
                    modifier = Modifier.weight(1f),
                )
                TasteTypeTab(
                    label = if (seriesPicks.size >= min) {
                        stringResource(Res.string.taste_tab_series_done)
                    } else {
                        stringResource(Res.string.taste_tab_series, seriesPicks.size, min)
                    },
                    selected = tab == "series",
                    onClick = { tab = "series" },
                    modifier = Modifier.weight(1f),
                )
            }

            Spacer(Modifier.height(12.dp))

            OutlinedTextField(
                value = search,
                onValueChange = { search = it },
                modifier = Modifier.fillMaxWidth(),
                singleLine = true,
                shape = RoundedCornerShape(14.dp),
                placeholder = {
                    Text(
                        text = if (tab == "movie") {
                            stringResource(Res.string.taste_search_movies)
                        } else {
                            stringResource(Res.string.taste_search_series)
                        },
                        color = colors.textMuted,
                    )
                },
                leadingIcon = {
                    Icon(
                        imageVector = Icons.Rounded.Search,
                        contentDescription = null,
                        tint = colors.textSecondary,
                    )
                },
                trailingIcon = {
                    if (search.isNotEmpty()) {
                        IconButton(onClick = { search = "" }) {
                            Icon(
                                imageVector = Icons.Rounded.Close,
                                contentDescription = null,
                                tint = colors.textSecondary,
                            )
                        }
                    }
                },
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = colors.borderFocus,
                    unfocusedBorderColor = colors.borderDefault,
                    focusedContainerColor = colors.surfaceCard,
                    unfocusedContainerColor = colors.surfaceCard,
                    cursorColor = colors.accent,
                    focusedTextColor = colors.textPrimary,
                    unfocusedTextColor = colors.textPrimary,
                ),
            )

            Spacer(Modifier.height(10.dp))

            val candidates = candidatesState
            Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
                if (candidates == null) {
                    Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        NuvioLoadingIndicator()
                    }
                } else if (candidates.isEmpty()) {
                    Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        Text(
                            text = if (debouncedSearch.isNotEmpty()) {
                                stringResource(Res.string.taste_no_results)
                            } else {
                                stringResource(Res.string.taste_load_failed)
                            },
                            color = colors.textSecondary,
                            textAlign = TextAlign.Center,
                        )
                    }
                } else {
                    LazyVerticalGrid(
                        columns = GridCells.Adaptive(minSize = 112.dp),
                        contentPadding = PaddingValues(vertical = 8.dp),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                        modifier = Modifier.fillMaxSize(),
                    ) {
                        if (selectedTabPicks.isNotEmpty()) {
                            item(span = { GridItemSpan(maxLineSpan) }) {
                                Column {
                                    Text(
                                        text = stringResource(Res.string.taste_your_picks),
                                        style = MaterialTheme.typography.titleSmall,
                                        fontWeight = FontWeight.SemiBold,
                                        color = colors.textPrimary,
                                    )
                                    Spacer(Modifier.height(8.dp))
                                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                        items(selectedTabPicks, key = { "${it.type}:${it.tmdbId}" }) { pick ->
                                            TastePosterCard(
                                                title = pick.name,
                                                poster = pick.poster,
                                                picked = true,
                                                onClick = { TasteRepository.togglePick(pick) },
                                                modifier = Modifier.width(88.dp),
                                            )
                                        }
                                    }
                                }
                            }
                        }

                        if (similarSuggestions.isNotEmpty()) {
                            item(span = { GridItemSpan(maxLineSpan) }) {
                                Column(modifier = Modifier.padding(top = 6.dp)) {
                                    Text(
                                        text = stringResource(Res.string.taste_more_like_this),
                                        style = MaterialTheme.typography.titleSmall,
                                        fontWeight = FontWeight.SemiBold,
                                        color = colors.textPrimary,
                                    )
                                    Spacer(Modifier.height(8.dp))
                                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                        items(similarSuggestions, key = { "sim_${it.type}:${it.id}" }) { candidate ->
                                            TastePosterCard(
                                                title = candidate.name,
                                                poster = candidate.poster,
                                                picked = taste.isPicked(candidate.type, candidate.id),
                                                onClick = { TasteRepository.togglePick(candidate.toPick()) },
                                                modifier = Modifier.width(88.dp),
                                            )
                                        }
                                    }
                                }
                            }
                        }

                        items(candidates, key = { "cand_${it.type}:${it.id}" }) { candidate ->
                            TastePosterCard(
                                title = candidate.name,
                                poster = candidate.poster,
                                picked = taste.isPicked(candidate.type, candidate.id),
                                onClick = { TasteRepository.togglePick(candidate.toPick()) },
                            )
                        }
                    }
                }
            }

            Spacer(Modifier.height(12.dp))

            val buttonText = when {
                mode == TastePickerMode.Settings -> stringResource(Res.string.taste_save)
                canContinue -> stringResource(Res.string.action_continue)
                else -> stringResource(Res.string.taste_pick_more, min)
            }
            NuvioPrimaryButton(
                text = buttonText,
                enabled = mode == TastePickerMode.Settings || canContinue,
                onClick = onFinished,
            )
        }
    }
}

@Composable
private fun TasteTypeTab(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.nuvio.colors
    Box(
        modifier = modifier
            .clip(CircleShape)
            .background(if (selected) colors.textPrimary else Color.Transparent)
            .nuvioFocusBorder(CircleShape)
            .clickable(onClick = onClick)
            .padding(vertical = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            color = if (selected) colors.background else colors.textSecondary,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.Bold,
            maxLines = 1,
        )
    }
}

@Composable
private fun TastePosterCard(
    title: String,
    poster: String?,
    picked: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.nuvio.colors
    val shape = RoundedCornerShape(12.dp)
    Column(
        modifier = modifier
            .clip(shape)
            .nuvioFocusBorder(shape)
            .clickable(onClick = onClick),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(2f / 3f)
                .clip(shape)
                .background(colors.surfaceCard)
                .border(
                    width = if (picked) 2.5.dp else 1.dp,
                    color = if (picked) colors.accent else colors.borderDefault,
                    shape = shape,
                ),
        ) {
            if (poster != null) {
                AsyncImage(
                    model = poster,
                    contentDescription = title,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize(),
                )
            }
            if (picked) {
                Box(
                    modifier = Modifier
                        .align(Alignment.TopEnd)
                        .padding(6.dp)
                        .size(22.dp)
                        .clip(CircleShape)
                        .background(colors.accent),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Check,
                        contentDescription = null,
                        tint = colors.onAccent,
                        modifier = Modifier.size(14.dp),
                    )
                }
            }
        }
        Spacer(Modifier.height(4.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.labelSmall,
            color = colors.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
