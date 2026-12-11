package com.nuvio.app.features.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.nuvio.app.core.ui.nuvio
import com.nuvio.app.features.addons.PenguPlaySource
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.stringResource

/** Settings → Sources: Vortex's built-in servers, plus PenguPlay, off until a link is added. */
internal fun LazyListScope.sourcesSettingsContent(isTablet: Boolean) {
    item(key = "sources_vortex") {
        SettingsSection(title = stringResource(Res.string.settings_sources_title), isTablet = isTablet) {
            SettingsGroup(isTablet = isTablet) {
                SettingsSwitchRow(
                    title = stringResource(Res.string.sources_vortex_title),
                    description = stringResource(Res.string.sources_vortex_description),
                    checked = true,
                    enabled = false,
                    isTablet = isTablet,
                    onCheckedChange = {},
                )
            }
        }
    }
    item(key = "sources_pengu") {
        val colors = MaterialTheme.nuvio.colors
        val state by remember {
            PenguPlaySource.ensureLoaded()
            PenguPlaySource.state
        }.collectAsStateWithLifecycle()
        var link by rememberSaveable { mutableStateOf("") }
        var invalid by remember { mutableStateOf(false) }

        fun submitLink() {
            if (link.isBlank()) return
            if (PenguPlaySource.saveLink(link)) {
                link = ""
                invalid = false
            } else {
                invalid = true
            }
        }

        SettingsSection(title = PenguPlaySource.NAME, isTablet = isTablet) {
            SettingsGroup(isTablet = isTablet) {
                SettingsSwitchRow(
                    title = PenguPlaySource.NAME,
                    description = stringResource(
                        when {
                            !state.isConfigured -> Res.string.sources_pengu_disabled
                            state.enabled -> Res.string.sources_pengu_enabled
                            else -> Res.string.sources_pengu_off
                        },
                    ),
                    checked = state.enabled,
                    enabled = state.isConfigured,
                    isTablet = isTablet,
                    onCheckedChange = PenguPlaySource::setEnabled,
                )
                SettingsGroupDivider(isTablet = isTablet)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = if (isTablet) 20.dp else 16.dp, vertical = 14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Text(
                        text = stringResource(if (state.isConfigured) Res.string.sources_pengu_saved else Res.string.sources_pengu_help),
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.textSecondary,
                    )
                    if (!state.isConfigured) {
                        SettingsSecretTextField(
                            value = link,
                            onValueChange = {
                                link = it
                                invalid = false
                            },
                            label = stringResource(Res.string.sources_pengu_link_label),
                            isError = invalid,
                            imeAction = ImeAction.Done,
                            keyboardActions = KeyboardActions(onDone = { submitLink() }),
                            modifier = Modifier.fillMaxWidth(),
                        )
                        if (invalid) {
                            Text(
                                text = stringResource(Res.string.sources_pengu_invalid),
                                color = colors.danger,
                                style = MaterialTheme.typography.bodySmall,
                            )
                        }
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        val uriHandler = LocalUriHandler.current
                        TextButton(onClick = { runCatching { uriHandler.openUri(PenguPlaySource.WEBSITE_URL) } }) {
                            Text(stringResource(Res.string.sources_pengu_open_site), color = colors.accent)
                        }
                        if (state.isConfigured) {
                            TextButton(onClick = PenguPlaySource::removeLink) {
                                Text(stringResource(Res.string.sources_pengu_remove), color = colors.danger)
                            }
                        } else {
                            TextButton(
                                enabled = link.isNotBlank(),
                                onClick = ::submitLink,
                            ) {
                                Text(
                                    text = stringResource(Res.string.sources_pengu_save),
                                    color = if (link.isNotBlank()) colors.accent else colors.textMuted,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}
