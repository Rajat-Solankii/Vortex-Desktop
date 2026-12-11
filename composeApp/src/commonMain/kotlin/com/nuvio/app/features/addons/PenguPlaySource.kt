package com.nuvio.app.features.addons

import com.nuvio.app.features.streams.StreamItem
import com.nuvio.app.features.taste.TasteStorage
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * PenguPlay (pengu.uk), an optional extra stream source. It is off by default and can only be
 * turned on once the viewer pastes their own signed-in PenguPlay addon link: without a signed-in
 * link PenguPlay answers every request with a "You must sign in" placeholder.
 */
object PenguPlaySource {
    const val NAME = "PenguPlay"
    const val HOST = "pengu.uk"
    const val PUBLIC_MANIFEST_URL = "https://pengu.uk/manifest.json"
    const val WEBSITE_URL = "https://pengu.uk/"

    private const val URL_KEY = "pengu_play_manifest_url"
    private const val ENABLED_KEY = "pengu_play_enabled"

    data class State(
        val manifestUrl: String = "",
        val enabled: Boolean = false,
    ) {
        val isConfigured: Boolean get() = manifestUrl.isNotBlank()

        /** The manifest to load as a source, or null while PenguPlay is off. */
        val activeManifestUrl: String? get() = manifestUrl.takeIf { enabled && it.isNotBlank() }
    }

    private val _state = MutableStateFlow(State())
    val state: StateFlow<State> = _state.asStateFlow()
    private var loaded = false

    fun ensureLoaded() {
        if (loaded) return
        loaded = true
        val url = TasteStorage.load(URL_KEY).orEmpty()
        _state.value = State(
            manifestUrl = url,
            enabled = url.isNotBlank() && TasteStorage.load(ENABLED_KEY) == "true",
        )
    }

    fun snapshot(): State {
        ensureLoaded()
        return _state.value
    }

    /**
     * Saves a PenguPlay link and turns the source on. Accepts `stremio://` links, links with or
     * without `/manifest.json`, and returns false for anything that is not a PenguPlay link.
     */
    fun saveLink(raw: String): Boolean {
        val normalized = normalizeManifestUrl(raw) ?: return false
        TasteStorage.save(URL_KEY, normalized)
        TasteStorage.save(ENABLED_KEY, "true")
        loaded = true
        _state.value = State(manifestUrl = normalized, enabled = true)
        AddonRepository.reloadOptionalSources()
        return true
    }

    fun setEnabled(enabled: Boolean) {
        ensureLoaded()
        val current = _state.value
        if (enabled && !current.isConfigured) return
        if (current.enabled == enabled) return
        TasteStorage.save(ENABLED_KEY, enabled.toString())
        _state.value = current.copy(enabled = enabled)
        AddonRepository.reloadOptionalSources()
    }

    fun removeLink() {
        TasteStorage.save(URL_KEY, null)
        TasteStorage.save(ENABLED_KEY, "false")
        loaded = true
        _state.value = State()
        AddonRepository.reloadOptionalSources()
    }

    const val ADDON_ID = "com.penguplay"
    internal fun matchesSource(addonId: String, addonName: String): Boolean =
        addonId.equals(ADDON_ID, ignoreCase = true) ||
            addonName.contains(NAME, ignoreCase = true) ||
            addonId.contains(HOST, ignoreCase = true) ||
            addonId.contains("pengu", ignoreCase = true)

    private val PROMO_WORDS = listOf(
        "support the project", "donate", "donating", "/donate", "ko-fi", "kofi", "patreon", "buy me a coffee",
    )

    /**
     * True for PenguPlay entries that aren't videos of the title: its "support the project" entry
     * and placeholder clips such as the sign-in notice.
     */
    fun isPromoStream(addonId: String, stream: StreamItem): Boolean {
        if (!matchesSource(addonId, stream.addonName)) return false
        val text = listOfNotNull(stream.name, stream.title, stream.description).joinToString(" ").lowercase()
        if (PROMO_WORDS.any { it in text }) return true
        val url = stream.url.orEmpty()
        val host = url.substringAfter("://").substringBefore('/').lowercase()
        val path = url.substringAfter("://").substringAfter('/', "").substringBefore('?').lowercase()
        // Placeholder clips live at the site root, e.g. https://pengu.uk/signin.mp4.
        return host == HOST && !path.contains('/') && path.endsWith(".mp4")
    }

    internal fun normalizeManifestUrl(raw: String): String? {
        var url = raw.trim()
        if (url.isEmpty()) return null
        if (url.startsWith("stremio://", ignoreCase = true)) url = "https://" + url.substring("stremio://".length)
        if (!url.startsWith("https://", ignoreCase = true) && !url.startsWith("http://", ignoreCase = true)) {
            url = "https://$url"
        }
        val hostPart = url.substringAfter("://").substringBefore('/').substringBefore('?').lowercase()
        if (hostPart != HOST && !hostPart.endsWith(".$HOST")) return null
        url = url.substringBefore('#')
        if (!url.substringBefore('?').endsWith("/manifest.json")) {
            val query = url.substringAfter('?', "")
            val path = url.substringBefore('?').trimEnd('/')
            url = "$path/manifest.json" + if (query.isNotEmpty()) "?$query" else ""
        }
        return url
    }
}
