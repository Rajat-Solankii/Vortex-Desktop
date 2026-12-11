package com.nuvio.app.features.profiles

import platform.Foundation.NSUserDefaults

actual object ProfilePinCacheStorage {
    actual fun loadPayload(profileIndex: Int): String? =
        NSUserDefaults.standardUserDefaults.stringForKey(payloadKey(profileIndex))

    actual fun savePayload(profileIndex: Int, payload: String) {
        NSUserDefaults.standardUserDefaults.setObject(payload, forKey = payloadKey(profileIndex))
    }

    actual fun removePayload(profileIndex: Int) {
        NSUserDefaults.standardUserDefaults.removeObjectForKey(payloadKey(profileIndex))
    }

    actual fun loadSecurityPayload(profileIndex: Int): String? =
        NSUserDefaults.standardUserDefaults.stringForKey(securityKey(profileIndex))

    actual fun saveSecurityPayload(profileIndex: Int, payload: String) {
        NSUserDefaults.standardUserDefaults.setObject(payload, forKey = securityKey(profileIndex))
    }

    actual fun removeSecurityPayload(profileIndex: Int) {
        NSUserDefaults.standardUserDefaults.removeObjectForKey(securityKey(profileIndex))
    }

    private fun payloadKey(profileIndex: Int): String = "profile_pin_cache_$profileIndex"
    private fun securityKey(profileIndex: Int): String = "profile_pin_security_$profileIndex"
}
