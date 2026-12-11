package com.nuvio.app.features.taste

import platform.Foundation.NSUserDefaults

internal actual object TasteStorage {
    private const val prefix = "vortex_taste."

    actual fun load(key: String): String? =
        NSUserDefaults.standardUserDefaults.stringForKey(prefix + key)

    actual fun save(key: String, value: String?) {
        val defaults = NSUserDefaults.standardUserDefaults
        if (value == null) defaults.removeObjectForKey(prefix + key) else defaults.setObject(value, forKey = prefix + key)
    }
}
