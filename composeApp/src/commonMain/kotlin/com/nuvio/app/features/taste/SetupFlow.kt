package com.nuvio.app.features.taste

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Gavel
import androidx.compose.material.icons.rounded.Subtitles
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.nuvio.app.core.ui.NuvioBackButton
import com.nuvio.app.core.ui.NuvioPrimaryButton
import com.nuvio.app.core.ui.NuvioTokens
import com.nuvio.app.core.ui.nuvio
import com.nuvio.app.core.ui.nuvioFocusBorder
import com.nuvio.app.core.ui.platformExitApp
import com.nuvio.app.features.player.AvailableLanguageOptions
import com.nuvio.app.features.player.PlayerSettingsRepository
import com.nuvio.app.features.player.SubtitleLanguageOption
import com.nuvio.app.features.settings.AppBrandWordmark
import com.nuvio.app.features.settings.AppLanguage
import com.nuvio.app.features.settings.ThemeSettingsRepository
import kotlinx.coroutines.delay
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

/**
 * Full-screen onboarding overlay: app-wide setup (terms, language, subtitles) before any profile
 * exists, then per-profile taste picking once a profile is active.
 */
@Composable
internal fun SetupFlowOverlay(
    needsSetup: Boolean,
    needsTaste: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.nuvio.colors
    Box(
        modifier = modifier
            .fillMaxSize()
            .background(
                Brush.verticalGradient(
                    colors = listOf(colors.background, Color(0xFF0A0A0E)),
                ),
            ),
    ) {
        AnimatedContent(
            targetState = when {
                needsSetup -> 0
                needsTaste -> 1
                else -> 2
            },
            transitionSpec = { fadeIn() togetherWith fadeOut() },
            label = "setupFlowStage",
        ) { stage ->
            when (stage) {
                0 -> SetupWizard(onFinished = TasteRepository::completeSetup)
                1 -> TastePickerScreen(
                    mode = TastePickerMode.Onboarding,
                    onFinished = {
                        TasteRepository.completeTaste()
                        refreshHomeForTaste()
                    },
                )
            }
        }
    }
}

private data class SetupStepMeta(
    val titleRes: StringResource,
    val subtitleRes: StringResource,
    val icon: ImageVector,
)

@Composable
private fun SetupWizard(onFinished: () -> Unit) {
    var step by rememberSaveable {
        mutableIntStateOf(if (TasteRepository.needsTermsAcceptance) 0 else 1)
    }
    var termsAccepted by rememberSaveable { mutableStateOf(false) }

    val stepMetas = listOf(
        SetupStepMeta(Res.string.setup_terms_title, Res.string.setup_terms_subtitle, Icons.Rounded.Gavel),
        SetupStepMeta(Res.string.setup_language_title, Res.string.setup_language_subtitle, Icons.Rounded.Translate),
        SetupStepMeta(Res.string.setup_subtitles_title, Res.string.setup_subtitles_subtitle, Icons.Rounded.Subtitles),
        SetupStepMeta(Res.string.setup_done_title, Res.string.setup_done_subtitle, Icons.Rounded.AutoAwesome),
    )

    Box(
        modifier = Modifier
            .fillMaxSize()
            .statusBarsPadding()
            .navigationBarsPadding(),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .widthIn(max = 580.dp)
                .padding(horizontal = 24.dp, vertical = 20.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                if (step > 0 && step < 3) {
                    NuvioBackButton(onClick = { step -= 1 })
                } else {
                    Spacer(Modifier.size(40.dp))
                }
                AppBrandWordmark(
                    modifier = Modifier.height(28.dp),
                    contentDescription = stringResource(Res.string.app_brand_name),
                )
                Spacer(Modifier.size(40.dp))
            }

            Spacer(Modifier.height(14.dp))

            StepProgressDots(total = 4, current = step)

            Spacer(Modifier.height(20.dp))

            val meta = stepMetas[step]
            StepHeader(
                icon = meta.icon,
                title = stringResource(meta.titleRes),
                subtitle = stringResource(meta.subtitleRes),
            )

            Spacer(Modifier.height(18.dp))

            Box(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth(),
            ) {
                AnimatedContent(
                    targetState = step,
                    transitionSpec = { fadeIn() togetherWith fadeOut() },
                    label = "setupStepContent",
                ) { currentStep ->
                    when (currentStep) {
                        0 -> TermsStepBody(
                            accepted = termsAccepted,
                            onToggleAccepted = { termsAccepted = !termsAccepted },
                        )
                        1 -> AppLanguageStepBody()
                        2 -> SubtitleLanguageStepBody()
                        else -> AllSetContent()
                    }
                }
            }

            Spacer(Modifier.height(16.dp))

            when (step) {
                0 -> Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    NuvioPrimaryButton(
                        text = stringResource(Res.string.setup_terms_accept),
                        enabled = termsAccepted,
                        onClick = {
                            TasteRepository.acceptTerms()
                            step = 1
                        },
                    )
                    TextButton(onClick = ::platformExitApp) {
                        Text(
                            text = stringResource(Res.string.setup_terms_decline),
                            color = MaterialTheme.nuvio.colors.textSecondary,
                        )
                    }
                }

                1, 2 -> NuvioPrimaryButton(
                    text = stringResource(Res.string.action_continue),
                    onClick = { step += 1 },
                )

                else -> NuvioPrimaryButton(
                    text = stringResource(Res.string.setup_get_started),
                    onClick = onFinished,
                )
            }
        }
    }
}

@Composable
private fun StepProgressDots(total: Int, current: Int) {
    val colors = MaterialTheme.nuvio.colors
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        repeat(total) { index ->
            val active = index == current
            val completed = index < current
            Box(
                modifier = Modifier
                    .height(6.dp)
                    .width(if (active) 24.dp else 8.dp)
                    .clip(CircleShape)
                    .background(
                        when {
                            active || completed -> colors.accent
                            else -> colors.borderDefault
                        },
                    ),
            )
        }
    }
}

@Composable
private fun StepHeader(
    icon: ImageVector,
    title: String,
    subtitle: String,
) {
    val colors = MaterialTheme.nuvio.colors
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            modifier = Modifier
                .size(48.dp)
                .clip(CircleShape)
                .background(colors.accent.copy(alpha = 0.16f))
                .border(1.dp, colors.accent.copy(alpha = 0.35f), CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = colors.accent,
                modifier = Modifier.size(24.dp),
            )
        }
        Spacer(Modifier.height(4.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.headlineMedium,
            fontWeight = FontWeight.Bold,
            color = colors.textPrimary,
            textAlign = TextAlign.Center,
        )
        Text(
            text = subtitle,
            style = MaterialTheme.typography.bodyMedium,
            color = colors.textSecondary,
            textAlign = TextAlign.Center,
        )
    }
}

@Composable
private fun TermsStepBody(
    accepted: Boolean,
    onToggleAccepted: () -> Unit,
) {
    val colors = MaterialTheme.nuvio.colors
    Column(modifier = Modifier.fillMaxSize()) {
        Surface(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth(),
            shape = RoundedCornerShape(18.dp),
            color = colors.surfaceCard,
            border = BorderStroke(1.dp, colors.borderDefault),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                val sections = listOf(
                    Res.string.setup_terms_body_heading_1 to Res.string.setup_terms_body_1,
                    Res.string.setup_terms_body_heading_2 to Res.string.setup_terms_body_2,
                    Res.string.setup_terms_body_heading_3 to Res.string.setup_terms_body_3,
                    Res.string.setup_terms_body_heading_4 to Res.string.setup_terms_body_4,
                    Res.string.setup_terms_body_heading_5 to Res.string.setup_terms_body_5,
                )
                sections.forEach { (headingRes, bodyRes) ->
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(
                            text = stringResource(headingRes),
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = stringResource(bodyRes),
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.textSecondary,
                        )
                    }
                }
            }
        }

        Spacer(Modifier.height(12.dp))

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(14.dp))
                .background(colors.surfaceCard)
                .border(
                    width = 1.dp,
                    color = if (accepted) colors.accent.copy(alpha = 0.7f) else colors.borderDefault,
                    shape = RoundedCornerShape(14.dp),
                )
                .nuvioFocusBorder(RoundedCornerShape(14.dp))
                .clickable(onClick = onToggleAccepted)
                .padding(horizontal = 10.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Checkbox(
                checked = accepted,
                onCheckedChange = { onToggleAccepted() },
                colors = CheckboxDefaults.colors(
                    checkedColor = colors.accent,
                    checkmarkColor = colors.onAccent,
                ),
            )
            Spacer(Modifier.width(6.dp))
            Text(
                text = stringResource(Res.string.setup_terms_checkbox),
                style = MaterialTheme.typography.bodyMedium,
                color = colors.textPrimary,
                fontWeight = FontWeight.Medium,
            )
        }
    }
}

@Composable
private fun AppLanguageStepBody() {
    val selectedLanguage by remember {
        ThemeSettingsRepository.selectedAppLanguage
    }.collectAsStateWithLifecycle()

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(vertical = 4.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        items(AppLanguage.entries, key = { it.code }) { language ->
            SelectableOptionCard(
                label = stringResource(language.labelRes),
                selected = language == selectedLanguage,
                onClick = { ThemeSettingsRepository.setAppLanguage(language) },
            )
        }
    }
}

@Composable
private fun SubtitleLanguageStepBody() {
    val playerSettings by PlayerSettingsRepository.uiState.collectAsStateWithLifecycle()
    val selectedCode = playerSettings.preferredSubtitleLanguage

    val options = remember {
        buildList {
            add(SubtitleLanguageOption.NONE to Res.string.settings_playback_option_none)
            add(SubtitleLanguageOption.DEVICE to Res.string.settings_playback_option_device_language)
            add(SubtitleLanguageOption.FORCED to Res.string.settings_playback_option_forced)
            AvailableLanguageOptions.forEach { add(it.code to it.labelRes) }
        }
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(vertical = 4.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        items(options, key = { it.first }) { (code, labelRes) ->
            SelectableOptionCard(
                label = stringResource(labelRes),
                selected = code.equals(selectedCode, ignoreCase = true),
                onClick = { PlayerSettingsRepository.setPreferredSubtitleLanguage(code) },
            )
        }
    }
}

@Composable
private fun SelectableOptionCard(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.nuvio.colors
    val shape = RoundedCornerShape(14.dp)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(if (selected) colors.accent.copy(alpha = 0.14f) else colors.surfaceCard)
            .border(
                width = if (selected) 1.5.dp else 1.dp,
                color = if (selected) colors.accent else colors.borderDefault,
                shape = shape,
            )
            .nuvioFocusBorder(shape)
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.titleMedium,
            color = colors.textPrimary,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
        )
        if (selected) {
            Box(
                modifier = Modifier
                    .size(24.dp)
                    .clip(CircleShape)
                    .background(colors.accent),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Check,
                    contentDescription = null,
                    tint = colors.onAccent,
                    modifier = Modifier.size(15.dp),
                )
            }
        }
    }
}

@Composable
private fun AllSetContent() {
    val colors = MaterialTheme.nuvio.colors
    var visible by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(60)
        visible = true
    }
    Box(
        modifier = Modifier.fillMaxSize(),
        contentAlignment = Alignment.Center,
    ) {
        AnimatedVisibility(
            visible = visible,
            enter = fadeIn() + scaleIn(initialScale = 0.88f),
        ) {
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(14.dp),
                modifier = Modifier.padding(16.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(84.dp)
                        .clip(CircleShape)
                        .background(colors.accent.copy(alpha = 0.18f))
                        .border(2.dp, colors.accent, CircleShape),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Check,
                        contentDescription = null,
                        tint = colors.accent,
                        modifier = Modifier.size(42.dp),
                    )
                }
            }
        }
    }
}
