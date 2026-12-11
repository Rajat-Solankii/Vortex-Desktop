package com.nuvio.app.features.vortex

internal expect object VortexPlatformSniffer {
    suspend fun sniff(embedUrl: String, timeoutMs: Long): VortexExtractedMedia?
}
