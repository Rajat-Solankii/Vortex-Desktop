package com.nuvio.app.features.home

import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.Category
import androidx.compose.material.icons.rounded.EmojiEvents
import androidx.compose.material.icons.rounded.Star
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.nuvio.app.features.addons.VORTEX_ANIME
import com.nuvio.app.features.addons.VORTEX_CINEMETA
import com.nuvio.app.features.catalog.CatalogTarget
import com.nuvio.app.features.catalog.fetchCatalogPage
import com.nuvio.app.features.home.components.*
import com.nuvio.app.features.taste.TmdbGenres
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import nuvio.composeapp.generated.resources.Res
import nuvio.composeapp.generated.resources.vortex_home_browse_by_genre
import nuvio.composeapp.generated.resources.vortex_home_for_you_subtitle
import org.jetbrains.compose.resources.stringResource

enum class HomeContentMode(val type: String, val browseType: String = type) {
    Movies("movie"), Series("series"), Anime("series", "anime")
}

internal fun HomeContentMode.includes(section: HomeCatalogSection): Boolean {
    val target = section.target
    val anime = target is CatalogTarget.Addon && target.manifestUrl == VORTEX_ANIME
    return if (this == HomeContentMode.Anime) anime else !anime && target.contentType == type
}

@Composable
internal fun VortexShowcase(
    section: HomeCatalogSection,
    padding: Dp,
    open: ((MetaPreview) -> Unit)?,
    viewAll: (() -> Unit)?,
): Boolean {
    val target = section.target as? CatalogTarget.Addon ?: return false
    val click: (MetaPreview) -> Unit = { open?.invoke(it) }
    val bottom = Modifier.padding(bottom = 24.dp)
    when (target.catalogId) {
        FOR_YOU_CATALOG_ID -> {
            if (section.items.distinctBy { it.stableKey() }.size < 3) return false
            HomeMosaicSection(
                section = section,
                sectionPadding = padding,
                title = section.title,
                subtitle = stringResource(Res.string.vortex_home_for_you_subtitle),
                icon = Icons.Rounded.AutoAwesome,
                onPosterClick = click,
                onShowMore = viewAll,
                modifier = bottom,
            )
        }
        "top", "vortex.anime" -> HomeTop10Section(section, padding, section.title, click, bottom)
        "vortex.anime_popular" -> {
            if (section.items.distinctBy { it.stableKey() }.size < 3) return false
            HomeMosaicSection(section, padding, section.title, null, Icons.Rounded.EmojiEvents, click, viewAll, bottom)
        }
        "imdbRating" -> HomeFeaturedSection(section, padding, section.title, Icons.Rounded.Star, click, bottom)
        "year", "vortex.anime_airing", "vortex.anime_movies" -> HomeGridSection(section, padding, section.title, null, click, viewAll, bottom)
        else -> return false
    }
    return true
}

@Composable
internal fun VortexGenreShelf(
    mode: HomeContentMode? = null,
    padding: Dp,
    open: ((MetaPreview) -> Unit)?,
    preferredGenres: List<String> = emptyList(),
) {
    val genres = remember(mode, preferredGenres) {
        val base = listOf("Action", "Adventure", "Animation", "Comedy", "Crime", "Drama", "Fantasy", "Horror", "Mystery", "Romance", "Sci-Fi", "Thriller")
        (preferredGenres.map(TmdbGenres::toCinemetaGenre) + base + TmdbGenres.ALL_DISPLAY_GENRES)
            .filter(String::isNotBlank)
            .distinct()
    }
    var genre by rememberSaveable(mode) { mutableStateOf(genres.first()) }
    val items by produceState(emptyList<MetaPreview>(), mode, genre) {
        value = emptyList()
        try {
            value = if (mode == null) {
                val cinemetaGenre = TmdbGenres.toCinemetaGenre(genre)
                coroutineScope {
                    val moviesDeferred = async {
                        safelyFetchGenre(VORTEX_CINEMETA, "movie", "top", cinemetaGenre)
                    }
                    val seriesDeferred = async {
                        safelyFetchGenre(VORTEX_CINEMETA, "series", "top", cinemetaGenre)
                    }
                    val animeDeferred = async {
                        safelyFetchGenre(VORTEX_ANIME, "series", "vortex.anime", genre)
                    }
                    interleaveGenreLists(
                        moviesDeferred.await(),
                        seriesDeferred.await(),
                        animeDeferred.await(),
                    ).distinctBy { it.stableKey() }.take(24)
                }
            } else {
                val mappedGenre = if (mode == HomeContentMode.Anime) genre else TmdbGenres.toCinemetaGenre(genre)
                fetchCatalogPage(
                    manifestUrl = if (mode == HomeContentMode.Anime) VORTEX_ANIME else VORTEX_CINEMETA,
                    type = mode.type,
                    catalogId = if (mode == HomeContentMode.Anime) "vortex.anime" else "top",
                    genre = mappedGenre,
                    maxItems = 18,
                ).items
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            value = emptyList()
        }
    }
    Column(Modifier.fillMaxWidth().padding(bottom = 24.dp)) {
        ShowcaseSectionHeader(
            title = stringResource(Res.string.vortex_home_browse_by_genre),
            icon = Icons.Rounded.Category,
            modifier = Modifier.padding(horizontal = padding),
        )
        Spacer(Modifier.height(12.dp))
        GenreChipRow(genres, genre, padding, onSelect = { genre = it })
        Spacer(Modifier.height(12.dp))
        PosterRatingRow(items, padding, onPosterClick = { open?.invoke(it) })
    }
}

private suspend fun safelyFetchGenre(
    manifestUrl: String,
    type: String,
    catalogId: String,
    genre: String,
): List<MetaPreview> = try {
    fetchCatalogPage(
        manifestUrl = manifestUrl,
        type = type,
        catalogId = catalogId,
        genre = genre,
        maxItems = 12,
    ).items
} catch (cancelled: CancellationException) {
    throw cancelled
} catch (_: Exception) {
    emptyList()
}

private fun interleaveGenreLists(vararg lists: List<MetaPreview>): List<MetaPreview> {
    val iterators = lists.filter { it.isNotEmpty() }.map { it.iterator() }
    if (iterators.isEmpty()) return emptyList()
    return buildList {
        var hasMore = true
        while (hasMore) {
            hasMore = false
            iterators.forEach { iterator ->
                if (iterator.hasNext()) {
                    add(iterator.next())
                    hasMore = true
                }
            }
        }
    }
}
