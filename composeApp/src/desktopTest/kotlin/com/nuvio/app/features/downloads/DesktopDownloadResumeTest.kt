package com.nuvio.app.features.downloads

import com.nuvio.app.core.storage.DesktopStorage
import com.sun.net.httpserver.HttpServer
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assume.assumeTrue
import java.io.File
import java.net.InetSocketAddress
import java.net.URI
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlin.random.Random
import kotlin.io.path.createTempDirectory
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class DesktopDownloadResumeTest {
    @Test
    fun hlsDownloadSavesVideoAndAudioWithTheSourceHeaders() = runBlocking {
        fun ffmpeg(vararg args: String): Boolean {
            val process = runCatching {
                ProcessBuilder(listOf("ffmpeg", "-nostdin", "-v", "error") + args)
                    .redirectOutput(ProcessBuilder.Redirect.DISCARD)
                    .redirectError(ProcessBuilder.Redirect.DISCARD)
                    .start()
            }.getOrNull() ?: return false
            if (!process.waitFor(15, TimeUnit.SECONDS)) {
                process.destroyForcibly()
                return false
            }
            return process.exitValue() == 0
        }
        assumeTrue(ffmpeg("-version"))
        val directory = createTempDirectory("vortex-hls-test").toFile()
        val playlist = directory.resolve("sample.m3u8")
        val output = directory.resolve("offline.mkv")
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        try {
            assertTrue(ffmpeg(
                "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=20",
                "-f", "lavfi", "-i", "sine=frequency=440",
                "-t", "2", "-c:v", "mpeg2video", "-c:a", "mp2",
                "-f", "hls", "-hls_time", "1", playlist.path,
            ))
            server.createContext("/") { exchange ->
                val name = exchange.requestURI.path.substringAfterLast('/')
                val media = directory.resolve(name)
                when {
                    exchange.requestHeaders.getFirst("X-Test-Source") != "vortex" -> {
                        exchange.sendResponseHeaders(403, -1)
                        exchange.close()
                    }
                    !media.isFile -> {
                        exchange.sendResponseHeaders(404, -1)
                        exchange.close()
                    }
                    else -> {
                        exchange.sendResponseHeaders(200, media.length())
                        exchange.responseBody.use { body -> media.inputStream().use { it.copyTo(body) } }
                    }
                }
            }
            server.start()
            val item = testItem("http://127.0.0.1:${server.address.port}/sample.m3u8", output.name).copy(
                isHls = true,
                sourceHeaders = mapOf("X-Test-Source" to "vortex"),
            )
            val size = withTimeout(20_000) { saveDesktopHlsDownload(DownloadPlatformRequest(item), output) { _, _ -> } }
            assertTrue(size > 0)
            assertTrue(ffmpeg("-i", output.path, "-map", "0:v:0", "-map", "0:a:0", "-f", "null", "-"))
        } finally {
            server.stop(0)
            directory.deleteRecursively()
        }
    }

    @Test
    fun dropped_connections_resume_from_the_partial_file_instead_of_failing() {
        val payload = Random(42).nextBytes(3 * 1024 * 1024)
        val dropAfterBytes = 512 * 1024
        val droppedResponses = 2
        val requestCount = AtomicInteger(0)
        val rangeHeaders = mutableListOf<String?>()

        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/video.mkv") { exchange ->
            val requestIndex = requestCount.getAndIncrement()
            val range = exchange.requestHeaders.getFirst("Range")
            synchronized(rangeHeaders) { rangeHeaders += range }
            val start = range?.removePrefix("bytes=")?.substringBefore('-')?.toIntOrNull() ?: 0
            val body = payload.copyOfRange(start, payload.size)
            if (start > 0) {
                exchange.responseHeaders.add("Content-Range", "bytes $start-${payload.size - 1}/${payload.size}")
            }
            exchange.sendResponseHeaders(if (start > 0) 206 else 200, body.size.toLong())
            exchange.responseBody.use { output ->
                if (requestIndex < droppedResponses) {
                    output.write(body, 0, dropAfterBytes)
                    output.flush()
                    // Close the socket mid-body, like a CDN or flaky network dropping the connection.
                    exchange.close()
                } else {
                    output.write(body)
                }
            }
        }
        server.start()

        val fileName = "nuvio-resume-test-${System.nanoTime()}.mkv"
        val downloadsDir = DesktopStorage.rootDir.resolve("downloads").toFile()
        val completed = CountDownLatch(1)
        var successUri: String? = null
        var failureMessage: String? = null

        try {
            DownloadsPlatformDownloader.start(
                request = DownloadPlatformRequest(
                    testItem(
                        sourceUrl = "http://127.0.0.1:${server.address.port}/video.mkv",
                        fileName = fileName,
                    ),
                ),
                onProgress = { _, _ -> },
                onSuccess = { uri, _ ->
                    successUri = uri
                    completed.countDown()
                },
                onFailure = { message ->
                    failureMessage = message
                    completed.countDown()
                },
                onPaused = { completed.countDown() },
            )

            assertTrue(completed.await(60, TimeUnit.SECONDS), "download did not finish")
            assertNull(failureMessage, "download failed instead of resuming")
            val downloaded = File(URI(successUri!!))
            assertContentEquals(payload, downloaded.readBytes())
            assertEquals(droppedResponses + 1, requestCount.get())
            synchronized(rangeHeaders) {
                assertNull(rangeHeaders.first())
                assertTrue(rangeHeaders.drop(1).all { it != null && it.startsWith("bytes=") && it != "bytes=0-" })
            }
        } finally {
            server.stop(0)
            File(downloadsDir, fileName).delete()
            File(downloadsDir, "$fileName.part").delete()
        }
    }

    @Test
    fun resumesOnlyWhenTheResponseStartsAtTheRequestedByte() {
        val payload = "complete video".encodeToByteArray()
        val rangeHeaders = mutableListOf<String?>()
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/video.mkv") { exchange ->
            val range = exchange.requestHeaders.getFirst("Range")
            synchronized(rangeHeaders) { rangeHeaders += range }
            if (range != null) {
                exchange.responseHeaders.add("Content-Range", "bytes 0-${payload.size - 1}/${payload.size}")
            }
            exchange.sendResponseHeaders(if (range != null) 206 else 200, payload.size.toLong())
            exchange.responseBody.use { it.write(payload) }
        }
        server.start()

        val fileName = "nuvio-range-test-${System.nanoTime()}.mkv"
        val downloadsDir = DesktopStorage.rootDir.resolve("downloads").toFile().apply { mkdirs() }
        val partial = File(downloadsDir, "$fileName.part")
        val destination = File(downloadsDir, fileName)
        val completed = CountDownLatch(1)
        var failureMessage: String? = null

        try {
            partial.writeBytes(payload.copyOfRange(0, 4))
            DownloadsPlatformDownloader.start(
                request = DownloadPlatformRequest(
                    testItem("http://127.0.0.1:${server.address.port}/video.mkv", fileName),
                ),
                onProgress = { _, _ -> },
                onSuccess = { _, _ -> completed.countDown() },
                onFailure = { message ->
                    failureMessage = message
                    completed.countDown()
                },
                onPaused = { completed.countDown() },
            )

            assertTrue(completed.await(10, TimeUnit.SECONDS), "download did not finish")
            assertNull(failureMessage)
            assertContentEquals(payload, destination.readBytes())
            synchronized(rangeHeaders) { assertEquals(listOf("bytes=4-", null), rangeHeaders) }
        } finally {
            server.stop(0)
            destination.delete()
            partial.delete()
        }
    }

    @Test
    fun completeZeroBasedPartialResponseCanSatisfyAFullRequest() =
        downloadFromZeroBasedPartialResponse(firstResponseLimit = Int.MAX_VALUE)

    @Test
    fun shortZeroBasedPartialResponseResumesAtTheNextByte() =
        downloadFromZeroBasedPartialResponse(firstResponseLimit = 4)

    private fun downloadFromZeroBasedPartialResponse(firstResponseLimit: Int) {
        val payload = "complete video".encodeToByteArray()
        val firstResponseEnd = minOf(firstResponseLimit, payload.size)
        val requestedRanges = mutableListOf<String?>()
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/video.mkv") { exchange ->
            val range = exchange.requestHeaders.getFirst("Range")
            synchronized(requestedRanges) { requestedRanges += range }
            val start = range?.removePrefix("bytes=")?.substringBefore('-')?.toIntOrNull() ?: 0
            val end = if (range == null) firstResponseEnd else payload.size
            val body = payload.copyOfRange(start, end)
            exchange.responseHeaders.add("Content-Range", "bytes $start-${end - 1}/${payload.size}")
            exchange.sendResponseHeaders(206, body.size.toLong())
            exchange.responseBody.use { it.write(body) }
        }
        server.start()

        val fileName = "nuvio-full-range-test-${System.nanoTime()}.mkv"
        val downloadsDir = DesktopStorage.rootDir.resolve("downloads").toFile()
        val destination = File(downloadsDir, fileName)
        val completed = CountDownLatch(1)
        var failureMessage: String? = null
        try {
            DownloadsPlatformDownloader.start(
                request = DownloadPlatformRequest(
                    testItem("http://127.0.0.1:${server.address.port}/video.mkv", fileName),
                ),
                onProgress = { _, _ -> },
                onSuccess = { _, _ -> completed.countDown() },
                onFailure = { message ->
                    failureMessage = message
                    completed.countDown()
                },
                onPaused = { completed.countDown() },
            )

            assertTrue(completed.await(10, TimeUnit.SECONDS), "download did not finish")
            assertNull(failureMessage)
            assertContentEquals(payload, destination.readBytes())
            val expectedRanges: List<String?> = if (firstResponseEnd == payload.size) {
                listOf(null)
            } else {
                listOf(null, "bytes=$firstResponseEnd-")
            }
            synchronized(requestedRanges) { assertEquals(expectedRanges, requestedRanges) }
        } finally {
            server.stop(0)
            destination.delete()
            File(downloadsDir, "$fileName.part").delete()
        }
    }

    private fun testItem(sourceUrl: String, fileName: String) = DownloadItem(
        id = "resume-test",
        contentType = "movie",
        parentMetaId = "tt0000000",
        parentMetaType = "movie",
        videoId = "tt0000000",
        title = "Resume test",
        streamTitle = "Resume test",
        providerName = "test",
        sourceUrl = sourceUrl,
        fileName = fileName,
        status = DownloadStatus.Downloading,
        createdAtEpochMs = 0L,
        updatedAtEpochMs = 0L,
    )
}
