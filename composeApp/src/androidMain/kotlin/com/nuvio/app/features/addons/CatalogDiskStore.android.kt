package com.nuvio.app.features.addons

import android.content.Context
import com.nuvio.app.features.player.PlayerSettingsStorage
import java.io.File

internal actual object CatalogDiskStore {
    private var dir: File? = null

    fun initialize(context: Context) {
        dir = File(context.filesDir, "catalog_cache").apply { mkdirs() }
    }

    private fun resolveDir(): File? =
        dir ?: PlayerSettingsStorage.applicationContext()?.let { ctx ->
            File(ctx.filesDir, "catalog_cache").apply { mkdirs() }.also { dir = it }
        }

    actual fun read(name: String): String? =
        resolveDir()?.let { File(it, name) }?.takeIf { it.exists() }?.readText()

    actual fun write(name: String, value: String) {
        val folder = resolveDir() ?: return
        val tmp = File(folder, "$name.tmp")
        tmp.writeText(value)
        tmp.renameTo(File(folder, name))
    }
}
