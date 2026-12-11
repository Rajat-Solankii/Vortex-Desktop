package com.nuvio.app.features.vortex

internal actual object VortexPlatformSniffer {
    actual suspend fun sniff(embedUrl: String, timeoutMs: Long): VortexExtractedMedia? = null
}
