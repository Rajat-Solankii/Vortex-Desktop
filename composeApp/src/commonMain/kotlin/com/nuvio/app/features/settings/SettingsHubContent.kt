package com.nuvio.app.features.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Groups
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.SwapHoriz
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.nuvio.app.core.auth.AuthRepository
import com.nuvio.app.core.auth.AuthState
import com.nuvio.app.core.auth.isAnonymous
import com.nuvio.app.core.ui.NuvioAsyncImage as AsyncImage
import com.nuvio.app.core.ui.NuvioDesktopAnimation
import com.nuvio.app.core.ui.nuvio
import com.nuvio.app.core.ui.nuvioFocusBorder
import com.nuvio.app.features.profiles.AvatarRepository
import com.nuvio.app.features.profiles.NuvioProfile
import com.nuvio.app.features.profiles.ProfileRepository
import com.nuvio.app.features.profiles.parseHexColor
import com.nuvio.app.features.profiles.profileAvatarImageUrl
import com.nuvio.app.features.taste.TasteRepository
import com.nuvio.app.isDesktop
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

private data class HubTile(val page: SettingsPage, val title: StringResource)

private val HubMaxWidth = 880.dp

private fun hubTiles(showNotificationsEntry: Boolean): List<HubTile> = buildList {
    add(HubTile(SettingsPage.Appearance, SettingsPage.Appearance.titleRes))
    add(HubTile(SettingsPage.Playback, Res.string.settings_root_playback_tile))
    add(HubTile(SettingsPage.PlaybackSubtitles, Res.string.settings_root_subtitles_tile))
    add(HubTile(SettingsPage.Sources, Res.string.settings_sources_title))
    add(HubTile(SettingsPage.ContentDiscovery, SettingsPage.ContentDiscovery.titleRes))
    add(HubTile(SettingsPage.Addons, SettingsPage.Addons.titleRes))
    add(HubTile(SettingsPage.Layout, SettingsPage.Layout.titleRes))
    add(HubTile(SettingsPage.Homescreen, SettingsPage.Homescreen.titleRes))
    add(HubTile(SettingsPage.Advanced, SettingsPage.Advanced.titleRes))
    add(HubTile(SettingsPage.About, SettingsPage.About.titleRes))
    if (showNotificationsEntry) {
        add(HubTile(SettingsPage.Notifications, SettingsPage.Notifications.titleRes))
    }
}

/**
 * Settings home hub: a profile hero card, quick rows for taste, genre rows, account, integrations
 * and tracking, then every settings area as a two-column grid of tiles.
 */
internal fun LazyListScope.settingsHubContent(
    onPageClick: (SettingsPage) -> Unit,
    onSwitchProfileClick: (() -> Unit)?,
    onWatchPartyClick: (() -> Unit)? = null,
    showNotificationsEntry: Boolean = false,
    activeProfileOverride: NuvioProfile? = null,
) {
    val tiles = hubTiles(showNotificationsEntry = showNotificationsEntry)
    item(key = "hub_profile") {
        HubCenteredContainer {
            HubProfileCard(
                activeProfileOverride = activeProfileOverride,
                onClick = { onPageClick(SettingsPage.Account) },
                onSwitchProfileClick = onSwitchProfileClick,
            )
        }
    }
    item(key = "hub_rows") {
        val taste by remember {
            TasteRepository.ensureLoaded()
            TasteRepository.taste
        }.collectAsStateWithLifecycle()
        HubCenteredContainer {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(vertical = 6.dp),
                verticalArrangement = Arrangement.spacedBy(if (isDesktop) 12.dp else 10.dp),
            ) {
                HubRow(
                    icon = SettingsPage.Taste.icon,
                    title = stringResource(Res.string.taste_settings_title),
                    subtitle = stringResource(
                        Res.string.taste_settings_summary,
                        taste.picksOf("movie").size,
                        taste.picksOf("series").size,
                    ),
                    onClick = { onPageClick(SettingsPage.Taste) },
                )
                HubRow(
                    icon = SettingsPage.GenreRows.icon,
                    title = stringResource(Res.string.genre_rows_title),
                    subtitle = stringResource(Res.string.genre_rows_description),
                    onClick = { onPageClick(SettingsPage.GenreRows) },
                )
                HubRow(
                    icon = SettingsPage.Account.icon,
                    title = stringResource(SettingsPage.Account.titleRes),
                    subtitle = stringResource(Res.string.compose_settings_root_account_description),
                    onClick = { onPageClick(SettingsPage.Account) },
                )
                HubRow(
                    icon = SettingsPage.Integrations.icon,
                    title = stringResource(SettingsPage.Integrations.titleRes),
                    subtitle = stringResource(Res.string.compose_settings_root_integrations_description),
                    onClick = { onPageClick(SettingsPage.Integrations) },
                )
                HubRow(
                    icon = SettingsPage.TraktAuthentication.icon,
                    title = stringResource(SettingsPage.TraktAuthentication.titleRes),
                    subtitle = stringResource(Res.string.compose_settings_root_tracking_description),
                    onClick = { onPageClick(SettingsPage.TraktAuthentication) },
                )
                if (onWatchPartyClick != null) {
                    HubRow(
                        icon = Icons.Rounded.Groups,
                        title = stringResource(Res.string.party_title),
                        subtitle = stringResource(Res.string.party_settings_description),
                        onClick = onWatchPartyClick,
                    )
                }
            }
        }
    }
    item(key = "hub_label") {
        HubCenteredContainer {
            Text(
                text = stringResource(Res.string.settings_root_settings_label).uppercase(),
                style = MaterialTheme.typography.labelLarge,
                letterSpacing = 1.5.sp,
                color = MaterialTheme.nuvio.colors.textMuted,
                modifier = Modifier.padding(start = 6.dp, top = 18.dp, bottom = 10.dp),
            )
        }
    }
    tiles.chunked(2).forEachIndexed { index, pair ->
        item(key = "hub_tiles_$index") {
            val gap = if (isDesktop) 12.dp else 10.dp
            HubCenteredContainer {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(bottom = gap),
                    horizontalArrangement = Arrangement.spacedBy(gap),
                ) {
                    pair.forEach { tile ->
                        HubTileCard(
                            icon = tile.page.icon,
                            title = stringResource(tile.title),
                            onClick = { onPageClick(tile.page) },
                            modifier = Modifier.weight(1f),
                        )
                    }
                    if (pair.size == 1) Spacer(Modifier.weight(1f))
                }
            }
        }
    }
    settingsFooterContent(isTablet = false)
}

@Composable
private fun HubCenteredContainer(
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    Box(
        modifier = modifier.fillMaxWidth(),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .widthIn(max = HubMaxWidth)
                .fillMaxWidth()
                .padding(horizontal = if (isDesktop) 8.dp else 4.dp),
        ) {
            content()
        }
    }
}

@Composable
private fun HubProfileCard(
    activeProfileOverride: NuvioProfile? = null,
    onClick: () -> Unit,
    onSwitchProfileClick: (() -> Unit)?,
) {
    val colors = MaterialTheme.nuvio.colors
    val profileState by ProfileRepository.state.collectAsStateWithLifecycle()
    val avatars by AvatarRepository.avatars.collectAsStateWithLifecycle()
    val authState by AuthRepository.state.collectAsStateWithLifecycle()
    val profile = activeProfileOverride ?: profileState.activeProfile
    val name = profile?.name?.ifBlank { null } ?: "Vortex"
    val avatarColor = profile?.avatarColorHex
        ?.takeIf { it.isNotBlank() }
        ?.let(::parseHexColor)
        ?: colors.accent
    val avatarItem = remember(profile?.avatarId, avatars) {
        profile?.avatarId?.let { id -> avatars.find { it.id == id } }
    }
    val avatarImageUrl = remember(profile, avatarItem) {
        profile?.let { profileAvatarImageUrl(it, avatarItem) }
    }
    val accountEmail = (authState as? AuthState.Authenticated)
        ?.takeUnless { it.isAnonymous }
        ?.email
        ?.takeIf { it.isNotBlank() }
    val cardShape = RoundedCornerShape(28.dp)

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 8.dp)
            .clip(cardShape)
            .background(
                Brush.linearGradient(
                    0f to colors.accent.copy(alpha = 0.32f),
                    1f to colors.surfaceCard,
                ),
            )
            .border(1.dp, colors.borderSubtle, cardShape)
            .nuvioFocusBorder(cardShape)
            .clickable(onClick = onClick)
            .padding(20.dp),
    ) {
        Column {
            MemberBrandWordmark(height = 22.dp)
            Spacer(Modifier.height(22.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(
                    modifier = Modifier
                        .size(64.dp)
                        .clip(CircleShape)
                        .background(avatarColor.copy(alpha = 0.35f))
                        .border(2.dp, avatarColor, CircleShape),
                    contentAlignment = Alignment.Center,
                ) {
                    if (avatarImageUrl != null) {
                        AsyncImage(
                            model = avatarImageUrl,
                            contentDescription = avatarItem?.displayName ?: name,
                            contentScale = ContentScale.Crop,
                            desktopAnimation = NuvioDesktopAnimation.Always,
                            modifier = Modifier
                                .fillMaxSize()
                                .clip(CircleShape),
                        )
                    } else {
                        Text(
                            text = name.take(1).uppercase(),
                            style = MaterialTheme.typography.headlineMedium,
                            fontWeight = FontWeight.Bold,
                            color = colors.textPrimary,
                        )
                    }
                }
                Spacer(Modifier.width(16.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = name,
                            style = MaterialTheme.typography.headlineSmall,
                            fontWeight = FontWeight.ExtraBold,
                            color = colors.textPrimary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        if (profile != null) {
                            Row(
                                modifier = Modifier
                                    .clip(CircleShape)
                                    .background(colors.accent.copy(alpha = 0.16f))
                                    .border(1.dp, colors.accent.copy(alpha = 0.32f), CircleShape)
                                    .padding(horizontal = 8.dp, vertical = 3.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                if (profile.pinEnabled) {
                                    Icon(
                                        imageVector = Icons.Rounded.Lock,
                                        contentDescription = null,
                                        tint = colors.accent,
                                        modifier = Modifier.size(12.dp),
                                    )
                                }
                                Text(
                                    text = stringResource(Res.string.profile_label_number, profile.profileIndex),
                                    style = MaterialTheme.typography.labelSmall,
                                    fontWeight = FontWeight.SemiBold,
                                    color = colors.accent,
                                    maxLines = 1,
                                )
                            }
                        }
                    }
                    if (accountEmail != null) {
                        Spacer(Modifier.height(2.dp))
                        Text(
                            text = accountEmail,
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.textSecondary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (onSwitchProfileClick != null) {
                        Spacer(Modifier.height(8.dp))
                        Row(
                            modifier = Modifier
                                .clip(CircleShape)
                                .background(Color.Black.copy(alpha = 0.3f))
                                .nuvioFocusBorder(CircleShape)
                                .clickable(onClick = onSwitchProfileClick)
                                .padding(horizontal = 12.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.SwapHoriz,
                                contentDescription = null,
                                tint = colors.accent,
                                modifier = Modifier.size(16.dp),
                            )
                            Spacer(Modifier.width(6.dp))
                            Text(
                                text = stringResource(Res.string.settings_root_profile_switch),
                                style = MaterialTheme.typography.labelLarge,
                                fontWeight = FontWeight.Bold,
                                color = colors.textPrimary,
                            )
                        }
                    }
                }
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
                    contentDescription = null,
                    tint = colors.textSecondary,
                )
            }
        }
    }
}

@Composable
private fun HubRow(
    icon: ImageVector,
    title: String,
    subtitle: String,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.nuvio.colors
    val rowShape = RoundedCornerShape(20.dp)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(rowShape)
            .background(colors.surfaceCard)
            .border(1.dp, colors.borderSubtle, rowShape)
            .nuvioFocusBorder(rowShape)
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(44.dp)
                .clip(RoundedCornerShape(14.dp))
                .background(colors.accent.copy(alpha = 0.14f)),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = null, tint = colors.accent, modifier = Modifier.size(24.dp))
        }
        Spacer(Modifier.width(14.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.Bold,
                color = colors.textPrimary,
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = colors.textSecondary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, contentDescription = null, tint = colors.textMuted)
    }
}

@Composable
private fun HubTileCard(
    icon: ImageVector,
    title: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.nuvio.colors
    val tileShape = RoundedCornerShape(22.dp)
    Box(
        modifier = modifier
            .height(if (isDesktop) 112.dp else 104.dp)
            .clip(tileShape)
            .background(colors.surfaceCard)
            .border(1.dp, colors.borderSubtle, tileShape)
            .nuvioFocusBorder(tileShape)
            .clickable(onClick = onClick),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = colors.accent.copy(alpha = 0.18f),
            modifier = Modifier
                .align(Alignment.BottomEnd)
                .offset(x = 12.dp, y = 14.dp)
                .size(72.dp),
        )
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = colors.accent,
            modifier = Modifier
                .padding(start = 16.dp, top = 16.dp)
                .size(24.dp),
        )
        Text(
            text = title,
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.Bold,
            color = colors.textPrimary,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier
                .align(Alignment.BottomStart)
                .padding(start = 16.dp, bottom = 14.dp, end = 28.dp),
        )
    }
}
