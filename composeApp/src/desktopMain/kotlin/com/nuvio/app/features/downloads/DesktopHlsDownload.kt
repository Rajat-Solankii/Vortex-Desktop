package com.nuvio.app.features.downloads

import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.concurrent.TimeUnit

internal suspend fun saveDesktopHlsDownload(
    request: DownloadPlatformRequest,
    destination: File,
    onProgress: (Long, Long?) -> Unit,
): Long {
    val partial = Files.createTempFile(destination.parentFile.toPath(), ".hls-", ".part")
    var process: Process? = null
    try {
        val headers = request.sourceHeaders.entries
            .filter { (key, value) -> key.none { it == ':' || it.isISOControl() } && value.none(Char::isISOControl) }
            .joinToString(separator = "", transform = { (key, value) -> "$key: $value\r\n" })
        val command = buildList {
            addAll(listOf("ffmpeg", "-nostdin", "-y", "-loglevel", "error", "-xerror", "-abort_on", "empty_output"))
            addAll(listOf("-protocol_whitelist", "http,https,tcp,tls,crypto", "-rw_timeout", "15000000"))
            if (headers.isNotEmpty()) addAll(listOf("-headers", headers))
            addAll(listOf("-f", "hls", "-i", request.sourceUrl, "-map", "0:v:0", "-map", "0:a:0?"))
            addAll(listOf("-c", "copy", "-f", "matroska", partial.toString()))
        }
        process = try {
            ProcessBuilder(command)
                .redirectOutput(ProcessBuilder.Redirect.DISCARD)
                .redirectError(ProcessBuilder.Redirect.DISCARD)
                .start().also { it.outputStream.close() }
        } catch (_: IOException) {
            throw IOException("HLS downloads require FFmpeg on the desktop PATH.")
        }
        while (process.isAlive) {
            onProgress(Files.size(partial), null)
            delay(500)
        }
        currentCoroutineContext().ensureActive()
        val size = Files.size(partial)
        if (process.exitValue() != 0 || size == 0L) {
            throw IOException("The server’s HLS stream could not be saved. Try another source.")
        }
        Files.move(partial, destination.toPath(), StandardCopyOption.REPLACE_EXISTING)
        return size
    } finally {
        process?.takeIf { it.isAlive }?.let {
            it.destroyForcibly()
            it.waitFor(2, TimeUnit.SECONDS)
        }
        runCatching { Files.deleteIfExists(partial) }
    }
}
