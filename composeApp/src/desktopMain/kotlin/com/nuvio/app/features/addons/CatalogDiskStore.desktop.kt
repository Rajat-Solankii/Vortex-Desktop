package com.nuvio.app.features.addons

import com.nuvio.app.core.storage.DesktopCache
import com.nuvio.app.core.storage.DesktopStorage
import java.nio.file.Files
import java.nio.file.Path

internal actual object CatalogDiskStore {
    private val dir: Path by lazy {
        DesktopStorage.cacheDir.resolve("catalog_cache").also { Files.createDirectories(it) }
    }

    actual fun read(name: String): String? {
        val file = dir.resolve(name)
        if (!Files.isRegularFile(file)) return null
        return Files.readString(file)
    }

    actual fun write(name: String, value: String) {
        val target = dir.resolve(name)
        DesktopCache.writeAtomically(target) { pending ->
            Files.writeString(pending, value)
        }
    }
}
