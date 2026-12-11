package com.nuvio.app.features.home

import com.nuvio.app.core.i18n.localizedMediaTypeLabel
import com.nuvio.app.features.addons.AddonCatalog
import com.nuvio.app.features.addons.AddonManifest
import com.nuvio.app.features.addons.ManagedAddon
import com.nuvio.app.features.addons.VORTEX_CINEMETA
import com.nuvio.app.features.addons.enabledAddons
import com.nuvio.app.features.catalog.supportsPagination
import com.nuvio.app.features.servers.ServerCatalog
import com.nuvio.app.features.taste.TasteProfile
import com.nuvio.app.features.taste.TasteRepository
import com.nuvio.app.features.taste.TmdbGenres
import kotlinx.coroutines.runBlocking
import nuvio.composeapp.generated.resources.Res
import nuvio.composeapp.generated.resources.home_catalog_default_title
import nuvio.composeapp.generated.resources.vortex_home_for_you_title
import org.jetbrains.compose.resources.getString

const val FOR_YOU_CATALOG_KEY = "vortex:all:for_you"
const val FOR_YOU_CATALOG_ID = "vortex.for_you"
const val GENRE_ROW_KEY_PREFIX = "vortex:genre:"

data class HomeCatalogDefinition(
    val key: String,
    val defaultTitle: String,
    val catalogName: String,
    val addonName: String,
    val manifestUrl: String,
    val type: String,
    val catalogId: String,
    val supportsPagination: Boolean,
    val descriptorSignature: String,
    val serverConnectionId: String? = null,
    val genre: String? = null,
    val isTasteForYou: Boolean = false,
) {
    val cacheKey: String
        get() = "$key|$descriptorSignature"

    fun titleFor(showCatalogType: Boolean): String =
        if (showCatalogType) defaultTitle else catalogName
}

fun buildAddonCatalogRefreshSignature(addons: List<ManagedAddon>): List<String> =
    addons.enabledAddons().map { addon ->
        val signature = CatalogDescriptorSignature()
        signature.addAddon(addon)
        addon.manifest?.let { manifest ->
            signature.addManifest(manifest)
            manifest.catalogs.forEach(signature::addCatalog)
        }
        signature.value()
    }.sorted()

fun buildHomeCatalogDefinitions(addons: List<ManagedAddon>): List<HomeCatalogDefinition> =
    addons.enabledAddons().mapNotNull { addon ->
        val manifest = addon.manifest ?: return@mapNotNull null
        addon to manifest
    }.flatMap { (addon, manifest) ->
        manifest.catalogs
            .filter { catalog -> catalog.extra.none { it.isRequired } }
            .map { catalog ->
                HomeCatalogDefinition(
                    key = "${manifest.id}:${catalog.type}:${catalog.id}",
                    defaultTitle = runBlocking {
                        getString(
                            Res.string.home_catalog_default_title,
                            catalog.name,
                            localizedMediaTypeLabel(catalog.type),
                        )
                    },
                    catalogName = catalog.name,
                    addonName = addon.displayTitle,
                    manifestUrl = addon.manifestUrl,
                    type = catalog.type,
                    catalogId = catalog.id,
                    supportsPagination = catalog.supportsPagination(),
                    descriptorSignature = buildHomeCatalogDescriptorSignature(addon, manifest, catalog),
                )
            }
    }.distinctBy(HomeCatalogDefinition::key) + ServerCatalog.homeDefinitions()

fun buildTasteHomeCatalogDefinitions(
    addons: List<ManagedAddon>,
    taste: TasteProfile = TasteRepository.snapshot(),
): List<HomeCatalogDefinition> {
    if (taste.picks.isEmpty()) return emptyList()
    val enabled = addons.enabledAddons()
    if (enabled.none { it.manifest != null }) return emptyList()
    val forYouTitle = runBlocking { getString(Res.string.vortex_home_for_you_title) }
    val primaryManifestUrl = enabled.firstOrNull { it.manifestUrl == VORTEX_CINEMETA }?.manifestUrl
        ?: enabled.firstOrNull { it.manifest != null }?.manifestUrl
        ?: VORTEX_CINEMETA
    return listOf(
        HomeCatalogDefinition(
            key = FOR_YOU_CATALOG_KEY,
            defaultTitle = forYouTitle,
            catalogName = forYouTitle,
            addonName = "Vortex",
            manifestUrl = primaryManifestUrl,
            type = "movie",
            catalogId = FOR_YOU_CATALOG_ID,
            supportsPagination = false,
            descriptorSignature = "for_you:${taste.picksSignature}",
            isTasteForYou = true,
        ),
    )
}

fun buildGenreRowHomeCatalogDefinitions(
    addons: List<ManagedAddon>,
    taste: TasteProfile = TasteRepository.snapshot(),
): List<HomeCatalogDefinition> {
    val enabled = addons.enabledAddons().filter { it.manifest != null }
    if (enabled.isEmpty()) return emptyList()

    fun findGenreCatalog(type: String): Pair<ManagedAddon, AddonCatalog>? {
        val cinemeta = enabled.firstOrNull { it.manifestUrl == VORTEX_CINEMETA }
        val cinemetaCatalog = cinemeta?.manifest?.catalogs?.firstOrNull { catalog ->
            catalog.type == type && catalog.extra.none { it.isRequired } &&
                (catalog.id == "top" || catalog.extra.any { it.name == "genre" })
        }
        if (cinemeta != null && cinemetaCatalog != null) {
            return cinemeta to cinemetaCatalog
        }
        for (addon in enabled) {
            val catalog = addon.manifest?.catalogs?.firstOrNull { catalog ->
                catalog.type == type &&
                    catalog.extra.none { it.isRequired } &&
                    catalog.extra.any { it.name == "genre" }
            }
            if (catalog != null) return addon to catalog
        }
        return null
    }

    fun buildRows(type: String, genres: List<String>): List<HomeCatalogDefinition> {
        val (addon, catalog) = findGenreCatalog(type) ?: return emptyList()
        return genres
            .map(String::trim)
            .filter(String::isNotBlank)
            .distinct()
            .map { displayGenre ->
                val mappedGenre = TmdbGenres.toCinemetaGenre(displayGenre)
                val title = runBlocking {
                    getString(
                        Res.string.home_catalog_default_title,
                        displayGenre,
                        localizedMediaTypeLabel(type),
                    )
                }
                HomeCatalogDefinition(
                    key = "$GENRE_ROW_KEY_PREFIX$type:$displayGenre",
                    defaultTitle = title,
                    catalogName = displayGenre,
                    addonName = addon.displayTitle,
                    manifestUrl = addon.manifestUrl,
                    type = type,
                    catalogId = catalog.id,
                    supportsPagination = catalog.supportsPagination(),
                    descriptorSignature = "genre:$type:$mappedGenre:${addon.manifest?.id.orEmpty()}",
                    genre = mappedGenre,
                )
            }
    }

    return buildRows("movie", taste.movieGenreRows) + buildRows("series", taste.seriesGenreRows)
}

private fun buildHomeCatalogDescriptorSignature(
    addon: ManagedAddon,
    manifest: AddonManifest,
    catalog: AddonCatalog,
): String {
    // Only what changes the fetched rows belongs here. The addon's display name and its refresh
    // state used to be part of it, so applying the server's addon list at startup (which brings
    // the names) gave every catalog a new cache key and the home threw away the rows it had
    // already loaded.
    val signature = CatalogDescriptorSignature()
    signature.add(addon.manifestUrl)
    signature.addManifest(manifest)
    signature.addCatalog(catalog)
    return signature.value()
}

private class CatalogDescriptorSignature {
    private var hash = -3750763034362895579L

    fun add(value: String?) {
        val text = value.orEmpty()
        mix(text.length)
        text.forEach { character -> mix(character.code) }
    }

    fun add(value: Boolean) {
        mix(if (value) 1 else 0)
    }

    fun add(value: Int?) {
        mix(value ?: Int.MIN_VALUE)
    }

    fun addAddon(addon: ManagedAddon) {
        add(addon.userSetName)
        add(addon.enabled)
        add(addon.isRefreshing)
        add(addon.errorMessage)
        add(addon.manifestUrl)
    }

    fun addManifest(manifest: AddonManifest) {
        add(manifest.id)
        add(manifest.name)
        add(manifest.version)
        add(manifest.description)
        add(manifest.logoUrl)
        add(manifest.transportUrl)
        manifest.types.forEach(::add)
        manifest.idPrefixes.forEach(::add)
        manifest.resources.forEach { resource ->
            add(resource.name)
            resource.types.forEach(::add)
            resource.idPrefixes.forEach(::add)
        }
        add(manifest.behaviorHints.configurable)
        add(manifest.behaviorHints.configurationRequired)
        add(manifest.behaviorHints.adult)
        add(manifest.behaviorHints.p2p)
    }

    fun addCatalog(catalog: AddonCatalog) {
        add(catalog.type)
        add(catalog.id)
        add(catalog.name)
        add(catalog.supportsPagination())
        catalog.extra.forEach { extra ->
            add(extra.name)
            add(extra.isRequired)
            extra.options.forEach(::add)
            add(extra.optionsLimit)
        }
    }

    fun value(): String = hash.toULong().toString(16)

    private fun mix(value: Int) {
        hash = (hash xor value.toLong()) * 1099511628211L
    }
}

internal fun String.displayLabel(): String = localizedMediaTypeLabel(this)
