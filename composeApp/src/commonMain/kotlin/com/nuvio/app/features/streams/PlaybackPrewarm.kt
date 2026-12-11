package com.nuvio.app.features.streams

import co.touchlab.kermit.Logger
import com.nuvio.app.features.vortex.AnilumosAnimeBackend
import com.nuvio.app.features.vortex.VortexMediaExtractor
import com.nuvio.app.features.vortex.VortexServers
import kotlinx.atomicfu.locks.SynchronizedObject
import kotlinx.atomicfu.locks.synchronized
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Starts resolving a stream for the title the viewer is most likely to play next, so Play
 * starts from cache. Warmup is silent and HTTP-only (see [VortexMediaExtractor.prewarmHttpForTarget]);
 * each target is warmed once per session, and a new request cancels a pending one that has not started.
 */
object PlaybackPrewarm {
    private val log = Logger.withTag("PlaybackPrewarm")
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val lock = SynchronizedObject()
    private val warmed = LinkedHashSet<String>()
    private var pending: Job? = null

    private const val HERO_SETTLE_DELAY_MS = 1_500L
    private const val MAX_REMEMBERED = 64

    /** Warms a movie (or anime film) shown in the hero once the viewer lingers on it. */
    fun prewarmTitle(type: String, id: String) {
        val isSeries = type.equals("series", true) || type.equals("tv", true)
        if (isSeries) return
        schedule(type = type, id = id, season = null, episode = null, delayMs = HERO_SETTLE_DELAY_MS)
    }

    /** Warms the exact movie, anime episode, or series episode a details page will play. */
    fun prewarmPlayback(type: String, id: String, season: Int?, episode: Int?) {
        schedule(type = type, id = id, season = season, episode = episode, delayMs = 250L)
    }

    private fun schedule(type: String, id: String, season: Int?, episode: Int?, delayMs: Long) {
        val key = "$type|$id|$season|$episode"
        synchronized(lock) { if (key in warmed) return }
        pending?.cancel()
        pending = scope.launch {
            delay(delayMs)
            synchronized(lock) {
                if (!warmed.add(key)) return@launch
                if (warmed.size > MAX_REMEMBERED) warmed.remove(warmed.first())
            }
            try {
                warm(type, id, season, episode)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (t: Throwable) {
                log.d { "Prewarm skipped for $key: ${t.message}" }
            }
        }
    }

    private suspend fun warm(type: String, id: String, season: Int?, episode: Int?) {
        AnilumosAnimeBackend.parseAnilistId(id)?.let { anilistId ->
            AnilumosAnimeBackend.prewarm(anilistId, episode ?: 1)
            return
        }
        val target = VortexServers.resolveTarget(
            videoId = id,
            parentMetaId = id,
            type = type,
            season = season,
            episode = episode,
        ) ?: return
        VortexMediaExtractor.prewarmHttpForTarget(target, VortexServers.preferredServer)
    }
}
