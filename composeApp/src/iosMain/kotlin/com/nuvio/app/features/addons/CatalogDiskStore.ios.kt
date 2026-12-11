package com.nuvio.app.features.addons

import kotlinx.cinterop.ExperimentalForeignApi
import platform.Foundation.NSCachesDirectory
import platform.Foundation.NSFileManager
import platform.Foundation.NSSearchPathForDirectoriesInDomains
import platform.Foundation.NSString
import platform.Foundation.NSUTF8StringEncoding
import platform.Foundation.NSUserDomainMask
import platform.Foundation.create
import platform.Foundation.stringWithContentsOfFile
import platform.Foundation.writeToFile

@OptIn(ExperimentalForeignApi::class, kotlinx.cinterop.BetaInteropApi::class)
internal actual object CatalogDiskStore {
    private val folder: String by lazy {
        val base = NSSearchPathForDirectoriesInDomains(NSCachesDirectory, NSUserDomainMask, true).firstOrNull() as? String ?: ""
        val path = "$base/catalog_cache"
        NSFileManager.defaultManager.createDirectoryAtPath(path, withIntermediateDirectories = true, attributes = null, error = null)
        path
    }

    actual fun read(name: String): String? =
        NSString.stringWithContentsOfFile("$folder/$name", encoding = NSUTF8StringEncoding, error = null)

    actual fun write(name: String, value: String) {
        NSString.create(string = value).writeToFile("$folder/$name", atomically = true, encoding = NSUTF8StringEncoding, error = null)
    }
}
