package com.nuvio.app.features.player.desktop

import com.nuvio.app.features.addons.VORTEX_ANIME
import com.nuvio.app.features.addons.VORTEX_CINEMETA
import com.nuvio.app.features.addons.VORTEX_PLAYBACK
import kotlin.test.Test
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class DesktopPlayerControlsUiParityTest {
    private fun loadPlayerUiResource(name: String): String =
        requireNotNull(this::class.java.classLoader.getResource("player-ui/$name")) {
            "Missing player-ui/$name resource"
        }.readText()

    @Test
    fun `desktop player controls html exposes inline toggle spinner, lock unlock label, and error recovery actions`() {
        val html = loadPlayerUiResource("controls.html")
        assertTrue(html.contains("id=\"toggleSpinner\""))
        assertTrue(html.contains("id=\"pipLockButton\""))
        assertTrue(html.contains("id=\"pipLockBadge\""))
        assertTrue(html.contains("id=\"pipLockUnlockLabel\""))
        assertTrue(html.contains("id=\"playbackErrorNextServer\""))
        assertTrue(html.contains("data-command=\"nextServer\""))
        assertTrue(html.contains("id=\"playbackErrorRetry\""))
        assertTrue(html.contains("data-command=\"retryPlayback\""))
        assertTrue(html.contains("id=\"bufferingMessage\""))
    }

    @Test
    fun `desktop transport sits in the timeline toolbar and keeps seek and lock controls`() {
        val html = loadPlayerUiResource("controls.html")
        assertTrue(Regex("""class="action-row">\s*<div class="vortex-transport"""").containsMatchIn(html))
        val css = loadPlayerUiResource("controls.css")
        assertTrue(css.contains(".vortex-transport #toggle"))
        assertTrue(css.contains("background: var(--theme-accent);"))
        assertTrue(css.contains(".scrub::-webkit-slider-thumb"))
        assertTrue(css.contains("radial-gradient(circle, #ffffff"))
        assertTrue(css.contains(".player.controls-locked"))
        assertTrue(css.contains(".playback-error-actions"))
    }

    @Test
    fun `desktop player js wires loading indicator in play button, lockToggle, and error actions`() {
        val js = loadPlayerUiResource("controls.js")
        assertTrue(js.contains("toggleLoadingIndicator = toggleSpinner ? window.createLoadingIndicator(toggleSpinner) : null"))
        assertTrue(js.contains("send(\"lockToggle\", 0)"))
        assertTrue(js.contains("send(\"revealLockedOverlay\", 0)"))
        assertTrue(js.contains("playbackErrorNextServer"))
        assertTrue(js.contains("playbackErrorRetry"))
        assertTrue(js.contains("isPlaybackControlsLocked"))
    }

    @Test
    fun `default desktop addons avoid watchvortex proxy host`() {
        assertTrue(VORTEX_CINEMETA.startsWith("https://v3-cinemeta.strem.io/"))
        assertFalse(VORTEX_CINEMETA.contains("watchvortex", ignoreCase = true))
        assertFalse(VORTEX_ANIME.contains("watchvortex", ignoreCase = true))
        assertFalse(VORTEX_PLAYBACK.contains("watchvortex", ignoreCase = true))
    }
}
