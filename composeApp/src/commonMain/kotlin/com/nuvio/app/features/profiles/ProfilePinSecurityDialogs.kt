package com.nuvio.app.features.profiles

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.nuvio.app.core.ui.DialogSurface
import com.nuvio.app.core.ui.NuvioInputField
import com.nuvio.app.core.ui.NuvioPrimaryButton
import com.nuvio.app.core.ui.NuvioToastController
import com.nuvio.app.core.ui.nuvioFocusBorder
import kotlinx.coroutines.launch
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.stringResource

/**
 * Guided PIN setup: verifies the current PIN if one is set, collects and confirms the new 4-digit
 * PIN, then saves a security question so the viewer can recover the PIN if they forget it.
 */
@Composable
fun PinSetupDialog(
    profileIndex: Int,
    hasExistingPin: Boolean,
    onDone: () -> Unit,
    onDismiss: () -> Unit,
) {
    var step by remember { mutableStateOf(if (hasExistingPin) "current" else "new") }
    var currentPin by remember { mutableStateOf("") }
    var pendingNewPin by remember { mutableStateOf("") }
    var mismatchError by remember { mutableStateOf<String?>(null) }

    when (step) {
        "current" -> PinEntryDialog(
            title = "Current PIN",
            profileName = stringResource(Res.string.profile_enter_current_pin),
            onVerify = { pin -> ProfileRepository.verifyPin(profileIndex, pin) },
            onVerified = { pin ->
                currentPin = pin
                step = "new"
            },
            onDismiss = onDismiss,
        )

        "new" -> PinEntryDialog(
            title = "Choose a PIN",
            profileName = stringResource(Res.string.profile_enter_new_pin),
            initialError = mismatchError,
            onVerify = { pin ->
                mismatchError = null
                pendingNewPin = pin
                PinVerifyResult(unlocked = true)
            },
            onVerified = { step = "confirm" },
            onDismiss = onDismiss,
        )

        "confirm" -> PinEntryDialog(
            title = "Confirm PIN",
            profileName = "Re-enter your 4-digit PIN",
            onVerify = { pin ->
                if (pin != pendingNewPin) {
                    mismatchError = "PINs didn't match. Enter your new PIN again."
                    pendingNewPin = ""
                    step = "new"
                    PinVerifyResult(unlocked = false, message = "PINs didn't match")
                } else {
                    ProfileRepository.setPin(
                        profileIndex = profileIndex,
                        pin = pin,
                        currentPin = currentPin.ifEmpty { null },
                    )
                }
            },
            onVerified = { pin ->
                pendingNewPin = pin
                step = "security"
            },
            onDismiss = onDismiss,
        )

        "security" -> PinSecurityQuestionDialog(
            profileIndex = profileIndex,
            pin = pendingNewPin,
            allowSkip = true,
            onSaved = onDone,
            onDismiss = onDone,
        )
    }
}

/** Pick a security question and save an answer so a forgotten PIN can be reset without wiping data. */
@Composable
fun PinSecurityQuestionDialog(
    profileIndex: Int,
    pin: String,
    allowSkip: Boolean = false,
    onSaved: () -> Unit,
    onDismiss: () -> Unit,
) {
    var selectedQuestion by remember {
        mutableStateOf(
            ProfileRepository.pinSecurityQuestion(profileIndex)
                ?: PROFILE_PIN_SECURITY_QUESTIONS.first(),
        )
    }
    var answer by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }

    DialogSurface(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 520.dp)
                .verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "Set security question",
                style = MaterialTheme.typography.headlineMedium,
                fontWeight = FontWeight.Bold,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Text(
                text = "If you ever forget your PIN, answering this question lets you set a new one.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                PROFILE_PIN_SECURITY_QUESTIONS.forEach { question ->
                    val chosen = question == selectedQuestion
                    val shape = RoundedCornerShape(10.dp)
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(shape)
                            .background(
                                if (chosen) MaterialTheme.colorScheme.primary.copy(alpha = 0.14f)
                                else MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.4f),
                            )
                            .border(
                                width = 1.dp,
                                color = if (chosen) MaterialTheme.colorScheme.primary
                                else MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.35f),
                                shape = shape,
                            )
                            .nuvioFocusBorder(shape)
                            .clickable { selectedQuestion = question }
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Text(
                            text = question,
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurface,
                            fontWeight = if (chosen) FontWeight.SemiBold else FontWeight.Normal,
                            modifier = Modifier.weight(1f),
                        )
                        if (chosen) {
                            Box(
                                modifier = Modifier
                                    .size(20.dp)
                                    .clip(CircleShape)
                                    .background(MaterialTheme.colorScheme.primary),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Check,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.onPrimary,
                                    modifier = Modifier.size(13.dp),
                                )
                            }
                        }
                    }
                }
            }

            NuvioInputField(
                value = answer,
                onValueChange = {
                    answer = it
                    error = null
                },
                placeholder = "Your answer",
            )

            error?.let { msg ->
                Text(
                    text = msg,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                )
            }

            NuvioPrimaryButton(
                text = "Save question",
                onClick = {
                    if (normalizeSecurityAnswer(answer).isEmpty()) {
                        error = "Enter an answer you'll remember."
                        return@NuvioPrimaryButton
                    }
                    ProfileRepository.savePinSecurityQuestion(profileIndex, selectedQuestion, answer, pin)
                    onSaved()
                },
            )

            TextButton(
                onClick = onDismiss,
                modifier = Modifier.align(Alignment.CenterHorizontally),
            ) {
                Text(
                    text = if (allowSkip) "Skip for now" else stringResource(Res.string.action_cancel),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

/** Recovery dialog shown when a user taps "Forgot PIN?" during unlock or PIN removal. */
@Composable
fun ForgotPinDialog(
    profile: NuvioProfile,
    onDismiss: () -> Unit,
    onReset: () -> Unit,
) {
    val question = remember(profile.profileIndex) {
        ProfileRepository.pinSecurityQuestion(profile.profileIndex)
    }
    var verifiedAnswer by remember { mutableStateOf<String?>(null) }

    val activeVerified = verifiedAnswer
    if (activeVerified != null) {
        PinEntryDialog(
            title = "Set a new PIN",
            profileName = profile.name,
            onVerify = { newPin ->
                ProfileRepository.resetPinWithSecurityAnswer(
                    profileIndex = profile.profileIndex,
                    answer = activeVerified,
                    newPin = newPin,
                )
            },
            onVerified = {
                NuvioToastController.show("PIN updated for ${profile.name}")
                onReset()
            },
            onDismiss = onDismiss,
        )
        return
    }

    var answer by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var isWorking by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val canUsePassword = ProfileRepository.canResetPinWithAccountPassword

    DialogSurface(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(
                text = stringResource(Res.string.pin_forgot),
                style = MaterialTheme.typography.headlineMedium,
                fontWeight = FontWeight.Bold,
                color = MaterialTheme.colorScheme.onSurface,
            )

            when {
                question != null -> {
                    Text(
                        text = question,
                        style = MaterialTheme.typography.titleMedium,
                        color = MaterialTheme.colorScheme.onSurface,
                        fontWeight = FontWeight.Medium,
                    )
                    NuvioInputField(
                        value = answer,
                        onValueChange = {
                            answer = it
                            error = null
                        },
                        placeholder = "Your answer",
                    )
                    error?.let { msg ->
                        Text(
                            text = msg,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.error,
                        )
                    }
                    NuvioPrimaryButton(
                        text = "Verify answer",
                        enabled = !isWorking && answer.isNotBlank(),
                        onClick = {
                            if (ProfileRepository.recoverPinWithSecurityAnswer(profile.profileIndex, answer) != null) {
                                verifiedAnswer = answer
                            } else {
                                error = "That answer doesn't match."
                            }
                        },
                    )
                }

                canUsePassword -> {
                    Text(
                        text = "Enter your account password to remove the PIN on ${profile.name}.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = password,
                        onValueChange = {
                            password = it
                            error = null
                        },
                        modifier = Modifier.fillMaxWidth(),
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        placeholder = { Text("Account password") },
                        shape = RoundedCornerShape(12.dp),
                        colors = OutlinedTextFieldDefaults.colors(
                            focusedBorderColor = MaterialTheme.colorScheme.primary,
                            unfocusedBorderColor = MaterialTheme.colorScheme.outlineVariant,
                            cursorColor = MaterialTheme.colorScheme.primary,
                        ),
                    )
                    error?.let { msg ->
                        Text(
                            text = msg,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.error,
                        )
                    }
                    NuvioPrimaryButton(
                        text = if (isWorking) stringResource(Res.string.profile_saving) else "Remove PIN",
                        enabled = !isWorking && password.isNotBlank(),
                        onClick = {
                            isWorking = true
                            scope.launch {
                                val res = ProfileRepository.clearPinWithPassword(profile.profileIndex, password)
                                isWorking = false
                                if (res.unlocked) {
                                    NuvioToastController.show("PIN removed from ${profile.name}")
                                    onReset()
                                } else {
                                    error = res.message ?: "Couldn't verify password."
                                }
                            }
                        },
                    )
                }

                else -> {
                    Text(
                        text = "No security question was set for ${profile.name}, and this profile is stored only on this device. You can delete and recreate the profile from Manage Profiles if you're locked out.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Start,
                    )
                }
            }

            TextButton(
                onClick = onDismiss,
                modifier = Modifier.align(Alignment.CenterHorizontally),
            ) {
                Text(
                    text = stringResource(Res.string.action_cancel),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}
