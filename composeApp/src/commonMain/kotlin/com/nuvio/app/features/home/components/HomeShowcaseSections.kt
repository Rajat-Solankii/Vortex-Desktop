package com.nuvio.app.features.home.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.Category
import androidx.compose.material.icons.rounded.ChildCare
import androidx.compose.material.icons.rounded.EmojiEmotions
import androidx.compose.material.icons.rounded.Explore
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.Gavel
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.LocalFireDepartment
import androidx.compose.material.icons.rounded.Movie
import androidx.compose.material.icons.rounded.MusicNote
import androidx.compose.material.icons.rounded.Psychology
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.RocketLaunch
import androidx.compose.material.icons.rounded.SentimentVeryDissatisfied
import androidx.compose.material.icons.rounded.SportsMartialArts
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.TheaterComedy
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil3.compose.AsyncImage
import com.nuvio.app.core.ui.nuvio
import com.nuvio.app.isDesktop
import com.nuvio.app.features.home.HomeCatalogSection
import com.nuvio.app.features.home.MetaPreview
import com.nuvio.app.features.home.stableKey
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.stringResource

// ---- Shared bits --------------------------------------------------------------------------

@Composable
fun ShowcaseSectionHeader(
    title: String,
    icon: ImageVector?,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
) {
    val colors = MaterialTheme.nuvio.colors
    Column(modifier = modifier) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (icon != null) {
                Icon(icon, contentDescription = null, tint = colors.accent, modifier = Modifier.size(24.dp))
                Spacer(Modifier.width(10.dp))
            }
            Text(
                text = title,
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.ExtraBold,
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (subtitle != null) {
            Spacer(Modifier.height(4.dp))
            Text(subtitle, style = MaterialTheme.typography.bodyMedium, color = colors.textSecondary)
        }
    }
}

@Composable
fun RatingBadge(rating: String?, modifier: Modifier = Modifier) {
    val value = rating?.takeIf { it.isNotBlank() && it != "0" && it != "0.0" } ?: return
    Row(
        modifier = modifier
            .clip(RoundedCornerShape(10.dp))
            .background(Color.Black.copy(alpha = 0.65f))
            .padding(horizontal = 7.dp, vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Icons.Rounded.Star, contentDescription = null, tint = Color(0xFFFFC53D), modifier = Modifier.size(13.dp))
        Spacer(Modifier.width(3.dp))
        Text(value, color = Color.White, fontSize = 12.sp, fontWeight = FontWeight.Bold)
    }
}

@Composable
internal fun ArtworkTile(
    item: MetaPreview,
    modifier: Modifier,
    preferLandscape: Boolean = false,
    showTitle: Boolean = true,
    showRating: Boolean = false,
    titleStyle: TextStyle = MaterialTheme.typography.titleSmall,
    onClick: (MetaPreview) -> Unit,
) {
    val colors = MaterialTheme.nuvio.colors
    val shape = RoundedCornerShape(18.dp)
    Box(
        modifier = modifier
            .clip(shape)
            .background(colors.surfaceCard)
            .clickable { onClick(item) },
    ) {
        val image = if (preferLandscape) item.banner ?: item.landscapePoster ?: item.poster else item.poster ?: item.banner
        AsyncImage(
            model = image,
            contentDescription = item.name,
            contentScale = ContentScale.Crop,
            modifier = Modifier.fillMaxSize(),
        )
        if (showTitle) {
            Box(
                Modifier
                    .fillMaxSize()
                    .background(Brush.verticalGradient(0.5f to Color.Transparent, 1f to Color.Black.copy(alpha = 0.85f))),
            )
            Text(
                text = item.name,
                color = Color.White,
                style = titleStyle,
                fontWeight = FontWeight.Bold,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.align(Alignment.BottomStart).padding(12.dp),
            )
        }
        if (showRating) {
            RatingBadge(item.imdbRating, Modifier.align(Alignment.TopEnd).padding(8.dp))
        }
    }
}

@Composable
fun ShowMoreButton(onClick: () -> Unit, modifier: Modifier = Modifier) {
    val colors = MaterialTheme.nuvio.colors
    Row(
        modifier = modifier
            .clip(CircleShape)
            .border(1.dp, colors.borderDefault, CircleShape)
            .clickable(onClick = onClick)
            .padding(horizontal = 22.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Icons.Rounded.KeyboardArrowDown, contentDescription = null, tint = colors.textPrimary, modifier = Modifier.size(20.dp))
        Spacer(Modifier.width(6.dp))
        Text(stringResource(Res.string.home_show_more), color = colors.textPrimary, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.Bold)
    }
}

private fun MetaPreview.yearAndGenre(): String =
    listOfNotNull(releaseInfo?.take(4)?.takeIf { it.isNotBlank() }, genres.firstOrNull()?.uppercase())
        .joinToString(" · ")

// ---- For You mosaic -----------------------------------------------------------------------

/** One big tile with two stacked beside it, then a balanced poster row across the full width. */
@Composable
fun HomeMosaicSection(
    section: HomeCatalogSection,
    sectionPadding: Dp,
    title: String,
    subtitle: String?,
    icon: ImageVector?,
    onPosterClick: (MetaPreview) -> Unit,
    onShowMore: (() -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val items = section.items.distinctBy { it.stableKey() }
    if (items.size < 3) return
    Column(modifier = modifier.fillMaxWidth().padding(horizontal = sectionPadding)) {
        ShowcaseSectionHeader(title = title, icon = icon, subtitle = subtitle)
        Spacer(Modifier.height(14.dp))
        BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
            val availableWidthDp = maxWidth.value
            val desktopColumns = (availableWidthDp / 195f).toInt().coerceIn(3, 6)
            Column(modifier = Modifier.fillMaxWidth()) {
                val topRowModifier = if (isDesktop) {
                    val topHeight = (availableWidthDp * 0.28f).coerceIn(240f, 380f).dp
                    Modifier.fillMaxWidth().height(topHeight)
                } else {
                    Modifier.fillMaxWidth().aspectRatio(1.28f)
                }
                Row(
                    modifier = topRowModifier,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    ArtworkTile(
                        item = items[0],
                        modifier = Modifier.weight(if (isDesktop) 1.4f else 0.73f).fillMaxHeight(),
                        preferLandscape = isDesktop,
                        titleStyle = MaterialTheme.typography.titleMedium,
                        onClick = onPosterClick,
                    )
                    Column(
                        modifier = Modifier.weight(1f).fillMaxHeight(),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        ArtworkTile(item = items[1], modifier = Modifier.weight(1f).fillMaxWidth(), preferLandscape = true, onClick = onPosterClick)
                        ArtworkTile(item = items[2], modifier = Modifier.weight(1f).fillMaxWidth(), preferLandscape = true, onClick = onPosterClick)
                    }
                }
                val bottomCount = if (isDesktop) desktopColumns else 3
                val rest = items.drop(3).take(bottomCount)
                if (rest.size >= 3) {
                    Spacer(Modifier.height(10.dp))
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        rest.forEach { item ->
                            ArtworkTile(
                                item = item,
                                modifier = Modifier.weight(1f).aspectRatio(2f / 3f),
                                showTitle = false,
                                showRating = true,
                                onClick = onPosterClick,
                            )
                        }
                        if (isDesktop) {
                            repeat((bottomCount - rest.size).coerceAtLeast(0)) {
                                Spacer(Modifier.weight(1f))
                            }
                        }
                    }
                }
            }
        }
        if (onShowMore != null) {
            Spacer(Modifier.height(14.dp))
            ShowMoreButton(onClick = onShowMore, modifier = Modifier.align(Alignment.CenterHorizontally))
        }
    }
}

// ---- Top 10 -------------------------------------------------------------------------------

/** A row of posters with a huge outlined rank numeral behind each one. */
@Composable
fun HomeTop10Section(
    section: HomeCatalogSection,
    sectionPadding: Dp,
    title: String,
    onPosterClick: (MetaPreview) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.nuvio.colors
    val items = section.items.distinctBy { it.stableKey() }.take(10)
    if (items.isEmpty()) return
    Column(modifier = modifier.fillMaxWidth()) {
        ShowcaseSectionHeader(
            title = title,
            icon = Icons.Rounded.LocalFireDepartment,
            modifier = Modifier.padding(horizontal = sectionPadding),
        )
        Spacer(Modifier.height(12.dp))
        LazyRow(
            contentPadding = PaddingValues(horizontal = sectionPadding),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            itemsIndexed(items, key = { _, item -> item.stableKey() }) { index, item ->
                Box(modifier = Modifier.width(155.dp).height(166.dp)) {
                    Text(
                        text = (index + 1).toString(),
                        style = TextStyle(
                            fontSize = 112.sp,
                            fontWeight = FontWeight.Black,
                            drawStyle = Stroke(width = 5f),
                            letterSpacing = (-8).sp,
                        ),
                        color = colors.textSecondary.copy(alpha = 0.75f),
                        modifier = Modifier.align(Alignment.BottomStart).offset(y = 19.dp),
                    )
                    Column(modifier = Modifier.align(Alignment.TopEnd).width(98.dp)) {
                        ArtworkTile(
                            item = item,
                            modifier = Modifier.fillMaxWidth().aspectRatio(2f / 3f),
                            showTitle = false,
                            showRating = true,
                            onClick = onPosterClick,
                        )
                        Spacer(Modifier.height(4.dp))
                        Text(
                            text = item.yearAndGenre(),
                            color = colors.textSecondary,
                            style = MaterialTheme.typography.labelSmall,
                            letterSpacing = 1.sp,
                            maxLines = 1,
                        )
                    }
                }
            }
        }
    }
}

// ---- Featured wide cards ------------------------------------------------------------------

@Composable
fun HomeFeaturedSection(
    section: HomeCatalogSection,
    sectionPadding: Dp,
    title: String,
    icon: ImageVector?,
    onPosterClick: (MetaPreview) -> Unit,
    modifier: Modifier = Modifier,
) {
    val items = section.items.distinctBy { it.stableKey() }.take(12)
    if (items.isEmpty()) return
    Column(modifier = modifier.fillMaxWidth()) {
        ShowcaseSectionHeader(title = title, icon = icon, modifier = Modifier.padding(horizontal = sectionPadding))
        Spacer(Modifier.height(12.dp))
        LazyRow(
            contentPadding = PaddingValues(horizontal = sectionPadding),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            items(items, key = { it.stableKey() }) { item ->
                Box(
                    modifier = Modifier
                        .width(300.dp)
                        .aspectRatio(16f / 10f)
                        .clip(RoundedCornerShape(20.dp))
                        .clickable { onPosterClick(item) },
                ) {
                    AsyncImage(
                        model = item.banner ?: item.landscapePoster ?: item.poster,
                        contentDescription = item.name,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier.fillMaxSize(),
                    )
                    Box(
                        Modifier
                            .fillMaxSize()
                            .background(Brush.verticalGradient(0.35f to Color.Transparent, 1f to Color.Black.copy(alpha = 0.9f))),
                    )
                    Column(modifier = Modifier.align(Alignment.BottomStart).padding(14.dp)) {
                        Text(
                            item.name,
                            color = Color.White,
                            style = MaterialTheme.typography.titleLarge,
                            fontWeight = FontWeight.ExtraBold,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        val meta = item.yearAndGenre()
                        if (meta.isNotBlank()) {
                            Text(meta, color = Color.White.copy(alpha = 0.8f), style = MaterialTheme.typography.labelMedium, letterSpacing = 1.sp)
                        }
                    }
                }
            }
        }
    }
}

// ---- Three-column grid --------------------------------------------------------------------

@Composable
fun HomeGridSection(
    section: HomeCatalogSection,
    sectionPadding: Dp,
    title: String,
    icon: ImageVector?,
    onPosterClick: (MetaPreview) -> Unit,
    onShowMore: (() -> Unit)?,
    modifier: Modifier = Modifier,
    rows: Int = 2,
) {
    val colors = MaterialTheme.nuvio.colors
    BoxWithConstraints(modifier.fillMaxWidth().padding(horizontal = sectionPadding)) {
        val columns = if (isDesktop) (maxWidth.value / 160).toInt().coerceIn(3, 7) else 3
        val items = section.items.distinctBy { it.stableKey() }.take(rows * columns)
        if (items.isEmpty()) return@BoxWithConstraints
        Column {
            ShowcaseSectionHeader(title = title, icon = icon)
            Spacer(Modifier.height(12.dp))
            items.chunked(columns).forEach { rowItems ->
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    rowItems.forEach { item ->
                        Column(modifier = Modifier.weight(1f)) {
                            ArtworkTile(
                                item = item,
                                modifier = Modifier.fillMaxWidth().aspectRatio(2f / 3f),
                                showTitle = false,
                                showRating = true,
                                onClick = onPosterClick,
                            )
                            Spacer(Modifier.height(5.dp))
                            Text(
                                text = item.yearAndGenre(),
                                color = colors.textSecondary,
                                style = MaterialTheme.typography.labelSmall,
                                letterSpacing = 1.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    repeat(columns - rowItems.size) { Spacer(Modifier.weight(1f)) }
                }
                Spacer(Modifier.height(12.dp))
            }
            if (onShowMore != null) {
                ShowMoreButton(onClick = onShowMore, modifier = Modifier.align(Alignment.CenterHorizontally))
            }
        }
    }
}

// ---- Genre tiles --------------------------------------------------------------------------

/** Two rows of genre tiles that scroll sideways, each with a large faint icon in the corner. */
@Composable
fun HomeGenreTiles(
    genres: List<String>,
    sectionPadding: Dp,
    onGenreClick: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (genres.isEmpty()) return
    val columns = genres.chunked(2)
    LazyRow(
        modifier = modifier.fillMaxWidth(),
        contentPadding = PaddingValues(horizontal = sectionPadding),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        items(columns, key = { it.joinToString("|") }) { pair ->
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                pair.forEach { genre -> GenreTile(genre = genre, onClick = { onGenreClick(genre) }) }
            }
        }
    }
}

@Composable
fun GenreTile(
    genre: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier.width(158.dp).height(78.dp),
    selected: Boolean = false,
) {
    val colors = MaterialTheme.nuvio.colors
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(18.dp))
            .background(if (selected) colors.accent.copy(alpha = 0.22f) else colors.surfaceCard)
            .border(1.dp, if (selected) colors.accent else Color.Transparent, RoundedCornerShape(18.dp))
            .clickable(onClick = onClick),
    ) {
        Icon(
            imageVector = genreIcon(genre),
            contentDescription = null,
            tint = colors.accent.copy(alpha = 0.32f),
            modifier = Modifier.align(Alignment.BottomEnd).offset(x = 10.dp, y = 12.dp).size(62.dp),
        )
        Text(
            text = genre,
            color = colors.textPrimary,
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(start = 14.dp, top = 12.dp, end = 14.dp),
        )
    }
}

/** Genre chips over a poster row; the selected genre's titles load below. */
@Composable
fun GenreChipRow(
    genres: List<String>,
    selected: String?,
    sectionPadding: Dp,
    onSelect: (String) -> Unit,
) {
    val colors = MaterialTheme.nuvio.colors
    LazyRow(
        contentPadding = PaddingValues(horizontal = sectionPadding),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        items(genres, key = { it }) { genre ->
            val active = genre == selected
            Row(
                modifier = Modifier
                    .clip(CircleShape)
                    .background(if (active) colors.textPrimary else colors.surfaceCard)
                    .clickable { onSelect(genre) }
                    .padding(horizontal = 14.dp, vertical = 9.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    genreIcon(genre),
                    contentDescription = null,
                    tint = if (active) colors.background else colors.accent,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(Modifier.width(6.dp))
                Text(
                    genre,
                    color = if (active) colors.background else colors.textPrimary,
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.SemiBold,
                )
            }
        }
    }
}

@Composable
fun PosterRatingRow(
    items: List<MetaPreview>,
    sectionPadding: Dp,
    onPosterClick: (MetaPreview) -> Unit,
) {
    val colors = MaterialTheme.nuvio.colors
    LazyRow(
        contentPadding = PaddingValues(horizontal = sectionPadding),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        items(items, key = { it.stableKey() }) { item ->
            Column(modifier = Modifier.width(126.dp)) {
                ArtworkTile(
                    item = item,
                    modifier = Modifier.fillMaxWidth().aspectRatio(2f / 3f),
                    showTitle = true,
                    showRating = true,
                    onClick = onPosterClick,
                )
                Spacer(Modifier.height(4.dp))
                Text(
                    item.yearAndGenre(),
                    color = colors.textSecondary,
                    style = MaterialTheme.typography.labelSmall,
                    letterSpacing = 1.sp,
                    maxLines = 1,
                )
            }
        }
    }
}

fun genreIcon(genre: String): ImageVector {
    val g = genre.lowercase()
    return when {
        "action" in g || "martial" in g -> Icons.Rounded.LocalFireDepartment
        "adventure" in g -> Icons.Rounded.Explore
        "anim" in g || "kids" in g || "family" in g -> Icons.Rounded.ChildCare
        "comedy" in g -> Icons.Rounded.EmojiEmotions
        "crime" in g || "politic" in g -> Icons.Rounded.Gavel
        "documentary" in g || "reality" in g -> Icons.Rounded.Visibility
        "drama" in g || "soap" in g -> Icons.Rounded.TheaterComedy
        "fantasy" in g || "magic" in g || "supernatural" in g -> Icons.Rounded.AutoAwesome
        "history" in g || "war" in g || "western" in g -> Icons.Rounded.History
        "horror" in g -> Icons.Rounded.SentimentVeryDissatisfied
        "music" in g -> Icons.Rounded.MusicNote
        "mystery" in g || "thriller" in g || "psycholog" in g -> Icons.Rounded.Psychology
        "romance" in g -> Icons.Rounded.Favorite
        "sci" in g || "mecha" in g -> Icons.Rounded.RocketLaunch
        "sport" in g -> Icons.Rounded.SportsMartialArts
        "slice" in g || "talk" in g -> Icons.Rounded.Public
        "movie" in g -> Icons.Rounded.Movie
        else -> Icons.Rounded.Category
    }
}

