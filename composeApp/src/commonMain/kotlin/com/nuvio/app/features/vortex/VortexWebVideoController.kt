package com.nuvio.app.features.vortex

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlin.math.max

/**
 * Controls playback inside an active Vortex embed WebView via JS when a site exposes
 * a controllable `<video>` element, and falls back gracefully when cross-origin iframes
 * restrict inspection.
 */
@Stable
class VortexWebVideoController {
    var isPlaying by mutableStateOf(false)
        private set
    var currentTimeSeconds by mutableDoubleStateOf(0.0)
        private set
    var durationSeconds by mutableDoubleStateOf(0.0)
        private set
    var bufferedSeconds by mutableDoubleStateOf(0.0)
        private set
    private var _isMuted by mutableStateOf(false)
    val isMuted: Boolean get() = _isMuted
    private var _volume by mutableDoubleStateOf(1.0)
    val volume: Double get() = _volume
    var isReady by mutableStateOf(false)
        private set
    var hasMediaSource by mutableStateOf(false)
        private set
    var bridgeAvailable by mutableStateOf(true)
        private set
    var isBuffering by mutableStateOf(false)
        private set
    var isFullscreen by mutableStateOf(false)

    private var jsEvaluator: ((String) -> Unit)? = null

    fun attachEvaluator(evaluator: (String) -> Unit) {
        jsEvaluator = evaluator
    }

    fun detach() {
        jsEvaluator = null
    }

    fun markBridgeUnavailable() {
        bridgeAvailable = false
    }

    fun updateFromNativeBridge(
        playing: Boolean,
        currentTime: Double,
        duration: Double,
        buffered: Double,
        muted: Boolean,
        vol: Double,
        ready: Boolean,
        buffering: Boolean = false,
    ) {
        isPlaying = playing
        if (currentTime.isFinite() && currentTime >= 0.0) {
            currentTimeSeconds = currentTime
        }
        if (duration.isFinite() && duration > 0.0) {
            durationSeconds = duration
            hasMediaSource = true
        }
        if (buffered.isFinite() && buffered >= 0.0) {
            bufferedSeconds = buffered
        }
        _isMuted = muted
        if (vol.isFinite()) {
            _volume = vol.coerceIn(0.0, 1.0)
        }
        isReady = ready
        isBuffering = buffering
        bridgeAvailable = true
    }

    fun play() {
        isPlaying = true
        evalJs("try{window.__vortexVideo&&window.__vortexVideo.play();}catch(e){}")
    }

    fun pause() {
        isPlaying = false
        evalJs("try{window.__vortexVideo&&window.__vortexVideo.pause();}catch(e){}")
    }

    fun togglePlayPause() {
        if (isPlaying) pause() else play()
    }

    fun seekTo(seconds: Double) {
        val target = if (durationSeconds > 0.0) {
            seconds.coerceIn(0.0, durationSeconds)
        } else {
            max(0.0, seconds)
        }
        currentTimeSeconds = target
        evalJs("try{window.__vortexVideo&&window.__vortexVideo.seekTo($target);}catch(e){}")
    }

    fun seekBy(deltaSeconds: Double) {
        seekTo(currentTimeSeconds + deltaSeconds)
    }

    fun setMuted(muted: Boolean) {
        _isMuted = muted
        evalJs("try{window.__vortexVideo&&window.__vortexVideo.setMuted($muted);}catch(e){}")
    }

    fun toggleMute() {
        setMuted(!_isMuted)
    }

    fun setVolume(value: Double) {
        val clamped = value.coerceIn(0.0, 1.0)
        _volume = clamped
        evalJs("try{window.__vortexVideo&&window.__vortexVideo.setVolume($clamped);}catch(e){}")
    }

    private fun evalJs(script: String) {
        jsEvaluator?.invoke(script)
    }
}
