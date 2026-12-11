package com.nuvio.app.features.taste

import com.nuvio.app.core.storage.DesktopStorage

internal actual object TasteStorage {
    private val store = DesktopStorage.store("vortex_taste")

    actual fun load(key: String): String? = store.getString(key)

    actual fun save(key: String, value: String?) {
        if (value == null) store.remove(key) else store.putString(key, value)
    }
}
