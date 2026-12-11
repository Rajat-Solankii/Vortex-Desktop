package com.nuvio.app.features.profiles

import kotlin.random.Random
import kotlinx.serialization.Serializable

@Serializable
internal data class CachedProfilePinPayload(
    val salt: String,
    val digest: String,
    val profileUpdatedAt: String = "",
)

internal fun generateProfilePinSalt(): String {
    val first = Random.nextLong().toULong().toString(16)
    val second = Random.nextLong().toULong().toString(16)
    return "$first$second"
}

internal fun hashProfilePin(profileIndex: Int, salt: String, pin: String): String =
    ProfilePinCrypto.sha256Hex("profile:$profileIndex:$salt:$pin")

/**
 * Device-local security question for a profile PIN. The answer is never stored: only a salted
 * digest (to check it) and the PIN masked with a key derived from the answer (so a correct
 * answer can recover the current PIN and change it).
 */
@Serializable
internal data class ProfilePinSecurityPayload(
    val userId: String,
    val question: String,
    val salt: String,
    val answerDigest: String,
    val maskedPin: String,
)

internal val PROFILE_PIN_SECURITY_QUESTIONS = listOf(
    "What was the name of your first pet?",
    "What city were you born in?",
    "What is your favourite movie?",
    "What was the name of your first school?",
    "What is your mother's maiden name?",
    "What was your childhood nickname?",
)

internal fun normalizeSecurityAnswer(answer: String): String =
    answer.trim().lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")

internal fun hashSecurityAnswer(profileIndex: Int, salt: String, answer: String): String =
    ProfilePinCrypto.sha256Hex("profile-security:$profileIndex:$salt:${normalizeSecurityAnswer(answer)}")

private fun securityPinMask(profileIndex: Int, salt: String, answer: String): String =
    ProfilePinCrypto.sha256Hex("profile-security-pin:$profileIndex:$salt:${normalizeSecurityAnswer(answer)}")

/** Shifts each PIN digit by a digit derived from the answer; [unmaskPinWithAnswer] reverses it. */
internal fun maskPinWithAnswer(profileIndex: Int, salt: String, answer: String, pin: String): String {
    val mask = securityPinMask(profileIndex, salt, answer)
    return pin.mapIndexed { index, c ->
        val digit = c.digitToIntOrNull() ?: return@mapIndexed c
        val m = mask[index % mask.length].digitToInt(16) % 10
        ((digit + m) % 10).digitToChar()
    }.joinToString("")
}

internal fun unmaskPinWithAnswer(profileIndex: Int, salt: String, answer: String, masked: String): String {
    val mask = securityPinMask(profileIndex, salt, answer)
    return masked.mapIndexed { index, c ->
        val digit = c.digitToIntOrNull() ?: return@mapIndexed c
        val m = mask[index % mask.length].digitToInt(16) % 10
        ((digit - m + 10) % 10).digitToChar()
    }.joinToString("")
}
