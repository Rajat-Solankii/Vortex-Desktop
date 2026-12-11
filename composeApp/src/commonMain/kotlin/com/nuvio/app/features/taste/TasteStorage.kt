package com.nuvio.app.features.taste

internal expect object TasteStorage {
    fun load(key: String): String?
    fun save(key: String, value: String?)
}
