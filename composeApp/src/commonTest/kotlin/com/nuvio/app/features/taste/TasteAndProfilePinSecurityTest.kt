package com.nuvio.app.features.taste

import com.nuvio.app.features.player.PlayerControlsState
import com.nuvio.app.features.profiles.PROFILE_PIN_SECURITY_QUESTIONS
import com.nuvio.app.features.profiles.hashSecurityAnswer
import com.nuvio.app.features.profiles.maskPinWithAnswer
import com.nuvio.app.features.profiles.normalizeSecurityAnswer
import com.nuvio.app.features.profiles.unmaskPinWithAnswer
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotEquals
import kotlin.test.assertTrue

class TasteAndProfilePinSecurityTest {
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }

    @Test
    fun `security answer normalization is case and whitespace insensitive`() {
        assertEquals("golden retriever", normalizeSecurityAnswer("  Golden   Retriever  "))
        assertEquals("", normalizeSecurityAnswer("   \t\n  "))
        assertTrue(PROFILE_PIN_SECURITY_QUESTIONS.isNotEmpty())
    }

    @Test
    fun `mask and unmask PIN round-trips all digits including leading zeroes`() {
        val salt = "abcdef123456"
        val answer = "Fluffy"
        for (pin in listOf("0000", "0079", "1234", "9876")) {
            val masked = maskPinWithAnswer(profileIndex = 1, salt = salt, answer = answer, pin = pin)
            assertEquals(4, masked.length)
            assertEquals(pin, unmaskPinWithAnswer(profileIndex = 1, salt = salt, answer = "  fluffy ", masked = masked))
        }
    }

    @Test
    fun `security digest rejects wrong answer`() {
        val salt = "salt123"
        val expected = hashSecurityAnswer(profileIndex = 2, salt = salt, answer = "Tokyo")
        val actual = hashSecurityAnswer(profileIndex = 2, salt = salt, answer = "Osaka")
        assertNotEquals(expected, actual)
    }

    @Test
    fun `taste profile tracks picks per type and serializes cleanly`() {
        val picks = listOf(
            TastePick(tmdbId = 10, type = "movie", name = "Inception", genres = listOf("Sci-Fi", "Action")),
            TastePick(tmdbId = 20, type = "series", name = "Dark", genres = listOf("Sci-Fi", "Drama")),
        )
        val profile = TasteProfile(picks = picks, completed = true)
        assertEquals(1, profile.picksOf("movie").size)
        assertEquals(1, profile.picksOf("series").size)
        assertTrue(profile.isPicked("movie", 10))
        assertFalse(profile.isPicked("series", 10))
        assertEquals("m10,s20", profile.picksSignature)

        val encoded = json.encodeToString(profile)
        val decoded = json.decodeFromString<TasteProfile>(encoded)
        assertEquals(profile, decoded)
    }

    @Test
    fun `app setup state preserves defaults and terms version`() {
        val initial = AppSetupState()
        assertEquals(0, initial.acceptedTermsVersion)
        assertFalse(initial.setupCompleted)

        val updated = AppSetupState(acceptedTermsVersion = TasteRepository.TERMS_VERSION, setupCompleted = true)
        val decoded = json.decodeFromString<AppSetupState>(json.encodeToString(updated))
        assertEquals(updated, decoded)
    }

    @Test
    fun `player controls state includes retry, next server, and lock parity fields`() {
        val defaults = PlayerControlsState()
        assertFalse(defaults.canTryNextServer)
        assertEquals("Next Server", defaults.playbackErrorNextServerLabel)
        assertEquals("Retry", defaults.playbackErrorRetryLabel)
        assertFalse(defaults.isLocked)
        assertFalse(defaults.lockedOverlayVisible)

        val customized = defaults.copy(
            canTryNextServer = true,
            isLocked = true,
            lockedOverlayVisible = true,
        )
        assertTrue(customized.canTryNextServer)
        assertTrue(customized.isLocked)
        assertTrue(customized.lockedOverlayVisible)
    }
}
