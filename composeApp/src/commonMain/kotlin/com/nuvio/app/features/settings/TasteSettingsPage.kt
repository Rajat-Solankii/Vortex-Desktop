package com.nuvio.app.features.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.RemoveCircleOutline
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.nuvio.app.core.ui.NuvioAsyncImage as AsyncImage
import com.nuvio.app.core.ui.NuvioPrimaryButton
import com.nuvio.app.core.ui.nuvio
import com.nuvio.app.core.ui.nuvioFocusBorder
import com.nuvio.app.features.taste.TastePick
import com.nuvio.app.features.taste.TastePickerMode
import com.nuvio.app.features.taste.TastePickerScreen
import com.nuvio.app.features.taste.TasteRepository
import com.nuvio.app.features.taste.TmdbGenres
import com.nuvio.app.features.taste.refreshHomeForTaste
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.stringResource

/** Settings -> Your taste: shows saved taste picks and opens TastePickerScreen. */
internal fun LazyListScope.tasteSettingsContent(isTablet: Boolean) {
    item(key = "taste_settings") {
        val colors = MaterialTheme.nuvio.colors
        val taste by remember {
            TasteRepository.ensureLoaded()
            TasteRepository.taste
        }.collectAsStateWithLifecycle()
        var editing by remember { mutableStateOf(false) }

        SettingsSection(title = stringResource(Res.string.taste_settings_title), isTablet = isTablet) {
            SettingsGroup(isTablet = isTablet) {
                Column(modifier = Modifier.fillMaxWidth().padding(vertical = 14.dp)) {
                    Text(
                        text = stringResource(Res.string.taste_settings_description) + " " +
                            stringResource(
                                Res.string.taste_settings_summary,
                                taste.picksOf("movie").size,
                                taste.picksOf("series").size,
                            ),
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.textSecondary,
                        modifier = Modifier.padding(horizontal = 16.dp),
                    )
                    listOf(
                        "movie" to Res.string.taste_movies_label,
                        "series" to Res.string.taste_series_label,
                    ).forEach { (type, label) ->
                        val picks = taste.picksOf(type)
                        if (picks.isNotEmpty()) {
                            Text(
                                text = stringResource(label),
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.Bold,
                                color = colors.textPrimary,
                                modifier = Modifier.padding(start = 16.dp, top = 14.dp, bottom = 8.dp),
                            )
                            LazyRow(
                                contentPadding = PaddingValues(horizontal = 16.dp),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                items(picks, key = { "${it.type}:${it.tmdbId}" }) { pick ->
                                    TastePickThumb(pick)
                                }
                            }
                        }
                    }
                    Box(Modifier.padding(start = 16.dp, end = 16.dp, top = 16.dp)) {
                        NuvioPrimaryButton(
                            text = stringResource(Res.string.taste_title),
                            onClick = { editing = true },
                        )
                    }
                }
            }
        }

        if (editing) {
            Dialog(
                onDismissRequest = { editing = false },
                properties = DialogProperties(usePlatformDefaultWidth = false),
            ) {
                Box(Modifier.fillMaxSize().background(colors.background)) {
                    TastePickerScreen(
                        mode = TastePickerMode.Settings,
                        onFinished = {
                            editing = false
                            TasteRepository.completeTaste()
                            refreshHomeForTaste()
                        },
                        onBack = { editing = false },
                    )
                }
            }
        }
    }
}

@Composable
private fun TastePickThumb(pick: TastePick) {
    Column(modifier = Modifier.width(78.dp)) {
        AsyncImage(
            model = pick.poster,
            contentDescription = pick.name,
            contentScale = ContentScale.Crop,
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(2f / 3f)
                .clip(RoundedCornerShape(10.dp)),
        )
        Text(
            text = pick.name,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.nuvio.colors.textSecondary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(top = 4.dp),
        )
    }
}

/** Settings → Customize genre rows: which genre rows Home shows, in order, per type. */
@OptIn(ExperimentalLayoutApi::class)
internal fun LazyListScope.genreRowsSettingsContent(isTablet: Boolean) {
    item(key = "genre_rows_settings") {
        val colors = MaterialTheme.nuvio.colors
        val taste by remember {
            TasteRepository.ensureLoaded()
            TasteRepository.taste
        }.collectAsStateWithLifecycle()
        var type by rememberSaveable { mutableStateOf("movie") }
        val chosen = if (type == "series") taste.seriesGenreRows else taste.movieGenreRows
        val all = TmdbGenres.forType(type).values.toList()
        fun update(list: List<String>) {
            TasteRepository.setGenreRows(type, list)
        }
        SettingsSection(title = stringResource(Res.string.genre_rows_title), isTablet = isTablet) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(CircleShape)
                    .background(colors.surfaceCard)
                    .padding(4.dp),
            ) {
                listOf("movie" to Res.string.home_tab_movies, "series" to Res.string.home_tab_series).forEach { (key, label) ->
                    val active = key == type
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .clip(CircleShape)
                            .background(if (active) colors.textPrimary else colors.surfaceCard)
                            .nuvioFocusBorder(CircleShape)
                            .clickable { type = key }
                            .padding(vertical = 10.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = stringResource(label),
                            color = if (active) colors.background else colors.textSecondary,
                            fontWeight = FontWeight.Bold,
                        )
                    }
                }
            }
            Spacer(Modifier.size(14.dp))
            Text(
                text = stringResource(Res.string.genre_rows_on_home).uppercase(),
                style = MaterialTheme.typography.labelMedium,
                color = colors.textMuted,
                modifier = Modifier.padding(start = 4.dp, bottom = 6.dp),
            )
            if (chosen.isNotEmpty()) {
                SettingsGroup(isTablet = isTablet) {
                    chosen.forEachIndexed { index, genre ->
                        if (index > 0) SettingsGroupDivider(isTablet = isTablet)
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(start = if (isTablet) 20.dp else 16.dp, end = 4.dp, top = 2.dp, bottom = 2.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = genre,
                                color = colors.textPrimary,
                                style = MaterialTheme.typography.titleMedium,
                                modifier = Modifier.weight(1f),
                            )
                            IconButton(
                                enabled = index > 0,
                                onClick = { update(chosen.toMutableList().apply { add(index - 1, removeAt(index)) }) },
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.KeyboardArrowUp,
                                    contentDescription = "Move $genre up",
                                    tint = if (index > 0) colors.textSecondary else colors.textDisabled,
                                )
                            }
                            IconButton(
                                enabled = index < chosen.lastIndex,
                                onClick = { update(chosen.toMutableList().apply { add(index + 1, removeAt(index)) }) },
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.KeyboardArrowDown,
                                    contentDescription = "Move $genre down",
                                    tint = if (index < chosen.lastIndex) colors.textSecondary else colors.textDisabled,
                                )
                            }
                            IconButton(onClick = { update(chosen - genre) }) {
                                Icon(
                                    imageVector = Icons.Rounded.RemoveCircleOutline,
                                    contentDescription = "Remove $genre",
                                    tint = colors.danger,
                                )
                            }
                        }
                    }
                }
            }
            Spacer(Modifier.size(16.dp))
            Text(
                text = stringResource(Res.string.genre_rows_available).uppercase(),
                style = MaterialTheme.typography.labelMedium,
                color = colors.textMuted,
                modifier = Modifier.padding(start = 4.dp, bottom = 8.dp),
            )
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                all.filterNot { it in chosen }.forEach { genre ->
                    val chipShape = RoundedCornerShape(12.dp)
                    Row(
                        modifier = Modifier
                            .clip(chipShape)
                            .border(1.dp, colors.borderDefault, chipShape)
                            .nuvioFocusBorder(chipShape)
                            .clickable { update(chosen + genre) }
                            .padding(horizontal = 12.dp, vertical = 9.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Rounded.Add, contentDescription = null, tint = colors.accent, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(genre, color = colors.textPrimary, style = MaterialTheme.typography.labelLarge)
                    }
                }
            }
        }
    }
}
