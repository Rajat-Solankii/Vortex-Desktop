package com.nuvio.app.features.settings

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.UriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import com.nuvio.app.core.ui.NuvioTheme
import com.nuvio.app.features.addons.AddonRepository
import com.nuvio.app.features.addons.PenguPlaySource
import com.nuvio.app.features.player.DesktopPlaybackSidebar
import com.nuvio.app.features.profiles.NuvioProfile
import com.nuvio.app.features.profiles.ProfileRepository
import com.nuvio.app.features.taste.TastePick
import com.nuvio.app.features.taste.TasteProfile
import com.nuvio.app.features.taste.TasteRepository
import com.nuvio.app.features.taste.TmdbGenres
import org.junit.After
import org.junit.Before
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

class VortexSettingsParityTest {
    @get:Rule
    val compose = createComposeRule()

    @Before
    fun resetState() {
        AddonRepository.clearLocalState()
        PenguPlaySource.removeLink()
        TasteRepository.clearLocalState()
        ProfileRepository.clearInMemory()
    }

    @After
    fun cleanUpState() {
        AddonRepository.clearLocalState()
        PenguPlaySource.removeLink()
        TasteRepository.clearLocalState()
        ProfileRepository.clearInMemory()
    }

    @Test
    fun `SettingsPage Sources and GenreRows have expected parent, category, and icons`() {
        assertEquals(SettingsCategory.Watch, SettingsPage.Sources.category)
        assertEquals(SettingsPage.Root, SettingsPage.Sources.previousPage())
        assertNotNull(SettingsPage.Sources.icon)

        assertEquals(SettingsCategory.Look, SettingsPage.GenreRows.category)
        assertEquals(SettingsPage.Root, SettingsPage.GenreRows.previousPage())
        assertNotNull(SettingsPage.GenreRows.icon)

        // Desktop keeps ContentDiscovery, Integrations, and TraktAuthentication in navigation.
        assertEquals(SettingsCategory.Watch, SettingsPage.ContentDiscovery.category)
        assertEquals(SettingsCategory.Services, SettingsPage.Integrations.category)
        assertEquals(SettingsCategory.Services, SettingsPage.TraktAuthentication.category)
    }

    @Test
    fun `settingsHubContent renders profile hero card, quick rows, and desktop-accessible tiles`() {
        var openedPage: SettingsPage? = null
        var switchProfileClicks = 0
        val profile = NuvioProfile(
            profileIndex = 2,
            name = "Alex",
            avatarColorHex = "#E53935",
            pinEnabled = true,
        )

        compose.setContent {
            NuvioTheme {
                LazyColumn(Modifier.fillMaxSize().testTag("hub_list")) {
                    settingsHubContent(
                        onPageClick = { openedPage = it },
                        onSwitchProfileClick = { switchProfileClicks += 1 },
                        activeProfileOverride = profile,
                    )
                }
            }
        }

        compose.onNodeWithText("Alex").assertIsDisplayed()
        compose.onNodeWithText("Profile 2").assertIsDisplayed()
        compose.onNodeWithText("Switch profile").performClick()
        assertEquals(1, switchProfileClicks)

        // Quick rows: Taste, GenreRows, Account, Integrations, Tracking
        compose.onNodeWithText("Your taste").performScrollTo().performClick()
        assertEquals(SettingsPage.Taste, openedPage)

        compose.onNodeWithText("Customize genre rows").performScrollTo().performClick()
        assertEquals(SettingsPage.GenreRows, openedPage)

        compose.onNodeWithText("Account").performScrollTo().performClick()
        assertEquals(SettingsPage.Account, openedPage)

        compose.onNodeWithText("Integrations").performScrollTo().performClick()
        assertEquals(SettingsPage.Integrations, openedPage)

        compose.onNodeWithText("Tracking").performScrollTo().performClick()
        assertEquals(SettingsPage.TraktAuthentication, openedPage)

        // Hub 2-column tiles across the list
        val expectedTiles = listOf(
            "Appearance" to SettingsPage.Appearance,
            "Playback" to SettingsPage.Playback,
            "Subtitles" to SettingsPage.PlaybackSubtitles,
            "Sources" to SettingsPage.Sources,
            "Content & Discovery" to SettingsPage.ContentDiscovery,
            "Addons" to SettingsPage.Addons,
            "Layout" to SettingsPage.Layout,
            "Home Layout" to SettingsPage.Homescreen,
            "Advanced" to SettingsPage.Advanced,
            "About" to SettingsPage.About,
        )
        expectedTiles.forEachIndexed { tileIndex, (label, target) ->
            // hub_profile (0), hub_rows (1), hub_label (2), tile rows start at 3
            val rowItemIndex = 3 + (tileIndex / 2)
            compose.onNodeWithTag("hub_list").performScrollToIndex(rowItemIndex)
            compose.onNode(hasText(label) and hasClickAction()).performScrollTo().performClick()
            assertEquals(target, openedPage)
        }
    }

    @Test
    fun `settingsRootContent routes hub on mobile-desktop and exposes Sources and GenreRows on tablet`() {
        var openedPage: SettingsPage? = null
        compose.setContent {
            NuvioTheme {
                LazyColumn(Modifier.fillMaxSize().testTag("root_list")) {
                    settingsRootContent(
                        isTablet = false,
                        onPageClick = { openedPage = it },
                        showNotificationsEntry = false,
                    )
                }
            }
        }

        compose.onNodeWithTag("root_list").performScrollToIndex(4)
        compose.onNode(hasText("Sources") and hasClickAction()).performScrollTo().performClick()
        assertEquals(SettingsPage.Sources, openedPage)

        compose.onNodeWithTag("root_list").performScrollToIndex(1)
        compose.onNode(hasText("Customize genre rows") and hasClickAction()).performScrollTo().performClick()
        assertEquals(SettingsPage.GenreRows, openedPage)
    }

    @Test
    fun `tablet settingsRootContent includes Sources in Watch and GenreRows in Look`() {
        var watchOpened: SettingsPage? = null
        compose.setContent {
            NuvioTheme {
                LazyColumn(Modifier.fillMaxSize()) {
                    settingsRootContent(
                        isTablet = true,
                        category = SettingsCategory.Watch,
                        onPageClick = { watchOpened = it },
                    )
                }
            }
        }
        compose.onNodeWithText("Content & Discovery").assertIsDisplayed()
        compose.onNodeWithText("Sources").performClick()
        assertEquals(SettingsPage.Sources, watchOpened)
    }

    @Test
    fun `tablet settingsRootContent Look category includes GenreRows`() {
        var lookOpened: SettingsPage? = null
        compose.setContent {
            NuvioTheme {
                LazyColumn(Modifier.fillMaxSize()) {
                    settingsRootContent(
                        isTablet = true,
                        category = SettingsCategory.Look,
                        onPageClick = { lookOpened = it },
                    )
                }
            }
        }
        compose.onNodeWithText("Customize genre rows").performClick()
        assertEquals(SettingsPage.GenreRows, lookOpened)
    }

    @Test
    fun `player source settings open inline and return to sources`() {
        compose.setContent {
            NuvioTheme {
                DesktopPlaybackSidebar(
                    title = "Test title",
                    poster = null,
                    meta = null,
                    episodeLabel = null,
                    serverLabel = null,
                    playbackStatus = "Paused",
                    sources = emptyList(),
                    qualityOptions = emptyList(),
                    isLoading = false,
                    onSelectSource = {},
                    onRefresh = {},
                    onOpenEpisodes = null,
                    onDownload = {},
                    onFullscreen = {},
                    onOpenMeta = null,
                    modifier = Modifier.fillMaxSize(),
                )
            }
        }

        compose.onNodeWithContentDescription("Server settings").performClick()
        compose.onNodeWithText("Server settings").assertIsDisplayed()
        compose.onNodeWithText("Vortex servers").assertIsDisplayed()
        compose.onNodeWithText("Done").performClick()
        compose.onNodeWithContentDescription("Server settings").assertIsDisplayed()
    }

    @Test
    fun `sourcesSettingsContent manages Vortex servers status and PenguPlay link lifecycle`() {
        val openedUris = mutableListOf<String>()
        val fakeUriHandler = object : UriHandler {
            override fun openUri(uri: String) {
                openedUris += uri
            }
        }

        compose.setContent {
            CompositionLocalProvider(LocalUriHandler provides fakeUriHandler) {
                NuvioTheme {
                    LazyColumn(Modifier.fillMaxSize().testTag("sources_list")) {
                        sourcesSettingsContent(isTablet = false)
                    }
                }
            }
        }

        compose.onNodeWithText("Vortex servers").assertIsDisplayed()
        compose.onNodeWithText("Built in · always on").assertIsDisplayed()
        compose.onNodeWithText("Vortex servers").assertIsNotEnabled()

        compose.onNode(hasText("PenguPlay") and hasClickAction()).assertIsDisplayed()
        compose.onNodeWithText("Disabled · add your PenguPlay link to enable").assertIsDisplayed()

        compose.onNodeWithText("Open pengu.uk").performScrollTo().performClick()
        assertEquals(listOf(PenguPlaySource.WEBSITE_URL), openedUris)

        // Reject invalid non-pengu link
        compose.onNode(hasSetTextAction()).performScrollTo().performTextInput("https://evil.example/manifest.json")
        compose.onNodeWithText("Save link").performScrollTo().performClick()
        compose.onNodeWithText("That isn't a pengu.uk link").performScrollTo().assertIsDisplayed()
        assertFalse(PenguPlaySource.state.value.isConfigured)

        // Save valid stremio://pengu.uk link
        compose.onNode(hasSetTextAction()).performScrollTo().performTextReplacement("stremio://pengu.uk/u/testuser")
        compose.onNodeWithText("Save link").performScrollTo().performClick()
        compose.runOnIdle {
            assertTrue(PenguPlaySource.state.value.isConfigured)
            assertTrue(PenguPlaySource.state.value.enabled)
            assertEquals("https://pengu.uk/u/testuser/manifest.json", PenguPlaySource.state.value.manifestUrl)
        }
        compose.onNodeWithText("Enabled · streams show as a separate group").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Saved. Your link is hidden for privacy.").performScrollTo().assertIsDisplayed()

        // Toggle PenguPlay off while keeping link saved
        compose.onNode(hasText("PenguPlay") and hasClickAction()).performScrollTo().performClick()
        compose.runOnIdle {
            assertTrue(PenguPlaySource.state.value.isConfigured)
            assertFalse(PenguPlaySource.state.value.enabled)
        }
        compose.onNodeWithText("Off · your link is saved").performScrollTo().assertIsDisplayed()

        // Remove saved link
        compose.onNodeWithText("Remove link").performScrollTo().performClick()
        compose.runOnIdle {
            assertFalse(PenguPlaySource.state.value.isConfigured)
            assertFalse(PenguPlaySource.state.value.enabled)
        }
        compose.onNodeWithText("Disabled · add your PenguPlay link to enable").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun `genreRowsSettingsContent reorders, removes, adds, and switches movie and series genres`() {
        compose.setContent {
            NuvioTheme {
                LazyColumn(Modifier.fillMaxSize().testTag("genre_list")) {
                    genreRowsSettingsContent(isTablet = false)
                }
            }
        }

        // Default movie rows start with Action, Comedy, Horror, Sci-Fi, Animation
        assertEquals(TasteProfile.DEFAULT_MOVIE_GENRE_ROWS, TasteRepository.snapshot().movieGenreRows)
        compose.onNodeWithText("Action").assertIsDisplayed()
        compose.onNodeWithText("Comedy").assertIsDisplayed()

        // Move Comedy up -> Comedy, Action, ...
        compose.onNodeWithContentDescription("Move Comedy up").performScrollTo().performClick()
        compose.runOnIdle {
            assertEquals(listOf("Comedy", "Action"), TasteRepository.snapshot().movieGenreRows.take(2))
        }

        // Remove Horror
        compose.onNodeWithContentDescription("Remove Horror").performScrollTo().performClick()
        compose.runOnIdle {
            assertFalse("Horror" in TasteRepository.snapshot().movieGenreRows)
        }

        // Add Thriller from TmdbGenres.forType("movie")
        assertTrue("Thriller" in TmdbGenres.forType("movie").values)
        compose.onNodeWithText("Thriller").performScrollTo().performClick()
        compose.runOnIdle {
            assertTrue("Thriller" in TasteRepository.snapshot().movieGenreRows)
        }

        // Switch to Series tab and add Action & Adventure from TmdbGenres.forType("series")
        compose.onNodeWithText("Series").performScrollTo().performClick()
        assertTrue("Action & Adventure" in TmdbGenres.forType("series").values)
        compose.onNodeWithText("Action & Adventure").performScrollTo().performClick()
        compose.runOnIdle {
            assertTrue("Action & Adventure" in TasteRepository.snapshot().seriesGenreRows)
        }
    }

    @Test
    fun `tasteSettingsContent displays pick summary and picked titles`() {
        TasteRepository.togglePick(
            TastePick(tmdbId = 550, type = "movie", name = "Fight Club"),
        )

        compose.setContent {
            NuvioTheme {
                LazyColumn(Modifier.fillMaxSize()) {
                    tasteSettingsContent(isTablet = false)
                }
            }
        }

        compose.onNodeWithText("Your taste").assertIsDisplayed()
        compose.onNodeWithText("The titles behind your For You row. 1 movies, 0 series picked").assertIsDisplayed()
        compose.onNodeWithText("Fight Club").assertIsDisplayed()
        compose.onNodeWithText("Pick your taste").assertIsDisplayed()
    }

    @Test
    fun `settingsSearchEntries indexes Sources, PenguPlay, GenreRows, Taste, and desktop services`() {
        var entries = emptyList<SettingsSearchEntry>()
        var clickedTarget: SettingsSearchTarget? = null

        compose.setContent {
            NuvioTheme {
                entries = settingsSearchEntries(
                    isTablet = false,
                    pluginsEnabled = true,
                    notificationsEnabled = false,
                    externalPlayerSupported = false,
                    supportersContributorsPageEnabled = true,
                    accountDeletionEnabled = false,
                    personalMediaAddonCopyEnabled = false,
                    liquidGlassNativeTabBarSupported = false,
                    switchProfileAvailable = true,
                    checkForUpdatesAvailable = true,
                )
                LazyColumn(Modifier.fillMaxSize()) {
                    settingsSearchRootContent(
                        query = "pengu",
                        entries = { entries },
                        isTablet = false,
                        showSearchField = true,
                        animateSearchField = false,
                        onQueryChange = {},
                        onTargetClick = { clickedTarget = it },
                    )
                }
            }
        }

        compose.runOnIdle {
            assertEquals(entries.size, entries.map { it.key }.distinct().size)

            assertTrue(settingsSearchResults("sources", entries).any { it.target == SettingsSearchTarget.Page(SettingsPage.Sources) })
            assertTrue(settingsSearchResults("pengu", entries).any { it.target == SettingsSearchTarget.Page(SettingsPage.Sources) })
            assertTrue(settingsSearchResults("genre rows", entries).any { it.target == SettingsSearchTarget.Page(SettingsPage.GenreRows) })
            assertTrue(settingsSearchResults("taste", entries).any { it.target == SettingsSearchTarget.Page(SettingsPage.Taste) })
            assertTrue(settingsSearchResults("integrations", entries).any { it.target == SettingsSearchTarget.Page(SettingsPage.Integrations) })
            assertTrue(settingsSearchResults("content discovery", entries).any { it.target == SettingsSearchTarget.Page(SettingsPage.ContentDiscovery) })
            assertTrue(settingsSearchResults("tracking", entries).any { it.target == SettingsSearchTarget.Page(SettingsPage.TraktAuthentication) })
            assertTrue(settingsSearchResults("addons", entries).any { it.target == SettingsSearchTarget.Page(SettingsPage.Addons) })
        }

        compose.onAllNodesWithText("PenguPlay").onFirst().performScrollTo().performClick()
        assertEquals(SettingsSearchTarget.Page(SettingsPage.Sources), clickedTarget)
    }
}
