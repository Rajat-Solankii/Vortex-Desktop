package com.nuvio.app.features.taste

import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import com.nuvio.app.core.ui.NuvioLoadingIndicator
import com.nuvio.app.core.ui.NuvioTheme
import com.nuvio.app.features.player.ErrorModal
import com.nuvio.app.features.profiles.PinSecurityQuestionDialog
import com.nuvio.app.features.profiles.ProfileRepository
import com.nuvio.app.features.profiles.ProfileSelectionScreen
import org.junit.After
import org.junit.Before
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class SetupFlowAndPlayerUiComposeTest {
    @get:Rule
    val compose = createComposeRule()

    @Before
    fun resetState() {
        TasteRepository.clearLocalState()
        ProfileRepository.clearInMemory()
    }

    @After
    fun cleanUpState() {
        TasteRepository.clearLocalState()
        ProfileRepository.clearInMemory()
    }

    @Test
    fun `setup wizard requires terms acceptance and walks through language, subtitles, and completion`() {
        compose.setContent {
            NuvioTheme {
                SetupFlowOverlay(needsSetup = true, needsTaste = false)
            }
        }

        compose.onNodeWithText("Before you continue").assertExists()
        compose.onNodeWithText("Accept and continue").assertIsNotEnabled()

        compose.onNodeWithText("I have read and agree to the Terms of Service").performClick()
        compose.onNodeWithText("Accept and continue").assertIsEnabled().performClick()

        compose.waitUntil(timeoutMillis = 3_000) {
            compose.onAllNodesWithText("Select language").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("Continue").performClick()

        compose.waitUntil(timeoutMillis = 3_000) {
            compose.onAllNodesWithText("Subtitle language").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("Continue").performClick()

        compose.waitUntil(timeoutMillis = 3_000) {
            compose.onAllNodesWithText("You're all set!").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("Get started").performClick()

        compose.runOnIdle {
            assertTrue(TasteRepository.setup.value.setupCompleted)
        }
    }

    @Test
    fun `empty profile selection shows phone onboarding create profile flow`() {
        var addedCount = 0
        compose.setContent {
            NuvioTheme {
                ProfileSelectionScreen(
                    onProfileSelected = {},
                    onEditProfile = {},
                    onAddProfile = { addedCount += 1 },
                )
            }
        }

        compose.onNodeWithText("Set up a profile on this device to get started.").assertExists()
        val clickableCreateNodes = compose.onAllNodes(hasText("Create Profile") and hasClickAction())
        clickableCreateNodes.onFirst().performClick()

        compose.runOnIdle {
            assertEquals(1, addedCount)
        }
    }

    @Test
    fun `security question dialog validates empty answer and saves PIN recovery`() {
        var saved = false
        compose.setContent {
            NuvioTheme {
                PinSecurityQuestionDialog(
                    profileIndex = 1,
                    pin = "2468",
                    allowSkip = false,
                    onSaved = { saved = true },
                    onDismiss = {},
                )
            }
        }

        compose.onNodeWithText("Save question").performClick()
        compose.onNodeWithText("Enter an answer you'll remember.").assertExists()

        compose.onNodeWithText("Your answer").performTextInput("Milo")
        compose.onNodeWithText("Save question").performClick()

        compose.runOnIdle {
            assertTrue(saved)
            assertEquals("2468", ProfileRepository.recoverPinWithSecurityAnswer(1, "  milo "))
        }
    }

    @Test
    fun `player error modal renders next server, retry, and go back actions`() {
        var nextServerClicks = 0
        var retryClicks = 0
        var backClicks = 0

        compose.setContent {
            NuvioTheme {
                ErrorModal(
                    message = "Stream failed",
                    onTryNextServer = { nextServerClicks += 1 },
                    onRetry = { retryClicks += 1 },
                    onDismiss = { backClicks += 1 },
                )
            }
        }

        compose.onNodeWithText("Next Server").performClick()
        compose.onNodeWithText("Retry").performClick()
        compose.onNodeWithText("Go back").performClick()

        compose.runOnIdle {
            assertEquals(1, nextServerClicks)
            assertEquals(1, retryClicks)
            assertEquals(1, backClicks)
        }
    }

    @Test
    fun `loading indicator composes cleanly`() {
        compose.mainClock.autoAdvance = false
        compose.setContent {
            NuvioTheme {
                NuvioLoadingIndicator()
            }
        }
        compose.mainClock.advanceTimeBy(450)
        compose.waitForIdle()
    }
}
