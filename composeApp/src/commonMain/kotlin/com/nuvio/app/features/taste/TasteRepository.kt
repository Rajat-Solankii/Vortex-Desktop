package com.nuvio.app.features.taste

import com.nuvio.app.core.storage.ProfileScopedKey
import com.nuvio.app.features.profiles.ProfileRepository
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** A title the viewer said they love, picked during setup or in Settings -> Your taste. */
@Serializable
data class TastePick(
    val tmdbId: Int,
    /** "movie" or "series". */
    val type: String,
    val name: String,
    val poster: String? = null,
    val genreIds: List<Int> = emptyList(),
    val imdbId: String? = null,
    val genres: List<String> = emptyList(),
)

/** Per-profile taste: the picks behind For You and the genre rows shown on Home. */
@Serializable
data class TasteProfile(
    val picks: List<TastePick> = emptyList(),
    /** True once the profile finished (or skipped) the "Pick your taste" step. */
    val completed: Boolean = false,
    /** Genre names shown as rows on Home, in order. */
    val movieGenreRows: List<String> = DEFAULT_MOVIE_GENRE_ROWS,
    /** Genre names shown as rows on Home, in order. */
    val seriesGenreRows: List<String> = DEFAULT_SERIES_GENRE_ROWS,
) {
    fun picksOf(type: String): List<TastePick> = picks.filter { it.type == type }

    fun isPicked(type: String, tmdbId: Int): Boolean = picks.any { it.type == type && it.tmdbId == tmdbId }

    /** A key that changes whenever the picks change, for caches keyed on taste. */
    val picksSignature: String
        get() = picks.joinToString(",") { "${it.type.first()}${it.tmdbId}" }

    companion object {
        val DEFAULT_MOVIE_GENRE_ROWS = listOf("Action", "Comedy", "Horror", "Sci-Fi", "Animation")
        val DEFAULT_SERIES_GENRE_ROWS = listOf("Drama", "Crime", "Sci-Fi", "Comedy")
    }
}

/** App-wide (not per-profile) first-run state. */
@Serializable
data class AppSetupState(
    val acceptedTermsVersion: Int = 0,
    val setupCompleted: Boolean = false,
)

object TasteRepository {
    /** Bump when the Terms text changes in a way people must accept again. */
    const val TERMS_VERSION = 1
    const val MIN_PICKS_PER_TYPE = 5

    private const val TASTE_KEY = "taste_profile"
    private const val SETUP_KEY = "app_setup_state"

    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }

    private val _taste = MutableStateFlow(TasteProfile())
    val taste: StateFlow<TasteProfile> = _taste.asStateFlow()

    private val _setup = MutableStateFlow(AppSetupState())
    val setup: StateFlow<AppSetupState> = _setup.asStateFlow()

    private var loadedProfileId: Int? = null
    private var setupLoaded = false

    /** Loads the active profile's taste (and the app setup state) if not loaded yet. */
    fun ensureLoaded() {
        if (!setupLoaded) {
            setupLoaded = true
            _setup.value = TasteStorage.load(SETUP_KEY)
                ?.let { raw -> runCatching { json.decodeFromString<AppSetupState>(raw) }.getOrNull() }
                ?: AppSetupState()
        }
        val profileId = ProfileRepository.activeProfileId
        if (loadedProfileId == profileId) return
        loadedProfileId = profileId
        _taste.value = loadProfile(profileId)
    }

    /** The taste of [profileId] straight from storage, for gates that run before a profile is active. */
    fun loadProfile(profileId: Int): TasteProfile =
        TasteStorage.load(ProfileScopedKey.of(TASTE_KEY, profileId))
            ?.let { raw -> runCatching { json.decodeFromString<TasteProfile>(raw) }.getOrNull() }
            ?: TasteProfile()

    fun snapshot(): TasteProfile {
        ensureLoaded()
        return _taste.value
    }

    val needsTermsAcceptance: Boolean
        get() {
            ensureLoaded()
            return _setup.value.acceptedTermsVersion < TERMS_VERSION
        }

    fun acceptTerms() = updateSetup { it.copy(acceptedTermsVersion = TERMS_VERSION) }

    fun completeSetup() = updateSetup { it.copy(setupCompleted = true, acceptedTermsVersion = TERMS_VERSION) }

    fun togglePick(pick: TastePick) = updateTaste { current ->
        val picks = if (current.isPicked(pick.type, pick.tmdbId)) {
            current.picks.filterNot { it.type == pick.type && it.tmdbId == pick.tmdbId }
        } else {
            current.picks + pick
        }
        current.copy(picks = picks)
    }

    fun completeTaste() = updateTaste { it.copy(completed = true) }

    fun setGenreRows(type: String, genres: List<String>) = updateTaste { current ->
        val cleaned = genres.distinct()
        if (type == "series") current.copy(seriesGenreRows = cleaned) else current.copy(movieGenreRows = cleaned)
    }

    /** Drops cached state so the next read comes from storage (profile switch, sign-out). */
    fun onProfileChanged() {
        loadedProfileId = null
        ensureLoaded()
    }

    fun clearLocalState() {
        loadedProfileId = null
        setupLoaded = false
        _taste.value = TasteProfile()
        _setup.value = AppSetupState()
        TasteStorage.save(SETUP_KEY, null)
        for (profileId in 1..com.nuvio.app.features.profiles.MAX_PROFILES) {
            TasteStorage.save(ProfileScopedKey.of(TASTE_KEY, profileId), null)
        }
    }

    private fun updateSetup(transform: (AppSetupState) -> AppSetupState) {
        ensureLoaded()
        _setup.update(transform)
        TasteStorage.save(SETUP_KEY, json.encodeToString(AppSetupState.serializer(), _setup.value))
    }

    private fun updateTaste(transform: (TasteProfile) -> TasteProfile) {
        ensureLoaded()
        _taste.update(transform)
        val profileId = loadedProfileId ?: ProfileRepository.activeProfileId
        TasteStorage.save(
            ProfileScopedKey.of(TASTE_KEY, profileId),
            json.encodeToString(TasteProfile.serializer(), _taste.value),
        )
    }
}
