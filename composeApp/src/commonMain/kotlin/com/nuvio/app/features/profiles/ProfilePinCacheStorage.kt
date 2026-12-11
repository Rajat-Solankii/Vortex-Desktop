package com.nuvio.app.features.profiles

internal expect object ProfilePinCacheStorage {
    fun loadPayload(profileIndex: Int): String?
    fun savePayload(profileIndex: Int, payload: String)
    fun removePayload(profileIndex: Int)
    fun loadSecurityPayload(profileIndex: Int): String?
    fun saveSecurityPayload(profileIndex: Int, payload: String)
    fun removeSecurityPayload(profileIndex: Int)
}
