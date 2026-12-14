package com.mdgemu.ui

import androidx.activity.ComponentActivity
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.ControlMode
import com.mdgemu.data.ControlProfile
import com.mdgemu.data.DEFAULT_GAMEPAD_PROFILE_ID
import com.mdgemu.data.ThemeMode
import com.mdgemu.data.defaultProfileFor
import com.mdgemu.ui.screens.ControlProfilesContent
import com.mdgemu.ui.theme.MdgTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

/**
 * Tela de perfis de controles (frente 2), sem ViewModel: o conteúdo
 * recebe estado e callbacks, então o teste cobre lista, selos, diálogos
 * e menus sem DataStore. Roda no CI (androidTest); não dá para rodar
 * aqui (sem JDK/SDK local).
 */
class ControlProfilesScreenTest {

    @get:Rule
    val composeRule = createAndroidComposeRule<ComponentActivity>()

    private val default = defaultProfileFor(ControlMode.GAMEPAD)
    private val antz = ControlProfile(
        id = "p-antz",
        name = "Antz",
        mode = ControlMode.GAMEPAD,
        elements = listOf(
            ControlElement(
                id = "e1",
                type = ControlElementType.BUTTON,
                shape = ControlElementShape.CIRCLE,
                x = 0.5f,
                y = 0.5f,
                label = "A",
            ),
            ControlElement(
                id = "e2",
                type = ControlElementType.BUTTON,
                shape = ControlElementShape.CIRCLE,
                x = 0.5f,
                y = 0.5f,
                label = "B",
            ),
        ),
    )
    private val keyboard = ControlProfile(
        id = "p-kbd",
        name = "Teclado Warcraft",
        mode = ControlMode.KEYBOARD,
        elements = emptyList(),
    )
    private val profiles = listOf(default, antz, keyboard)

    private var openedEditor: String? = null
    private var created: Triple<String, ControlMode, ControlProfile?>? = null
    private val duplicated = mutableListOf<String>()
    private val renamed = mutableListOf<Pair<String, String>>()
    private val deleted = mutableListOf<String>()
    private val usedForGame = mutableListOf<String>()
    private val usedGlobal = mutableListOf<String>()
    private var clearedGame = 0
    private val exported = mutableListOf<String>()

    private fun setContent(
        list: List<ControlProfile> = profiles,
        activeProfileId: String? = "p-antz",
        activeByMode: Map<ControlMode, String> =
            mapOf(ControlMode.GAMEPAD to "p-antz"),
        activeByGame: Map<String, String> = mapOf("jogo-a" to "p-antz"),
        gameKey: String? = "jogo-a",
        gameName: String? = "Antz Extreme Racing",
    ) {
        composeRule.setContent {
            MdgTheme(AppSettings(themeMode = ThemeMode.DARK, dynamicColor = false)) {
                ControlProfilesContent(
                    profiles = list,
                    activeProfileId = activeProfileId,
                    activeByMode = activeByMode,
                    activeByGame = activeByGame,
                    gameKey = gameKey,
                    gameName = gameName,
                    onOpenEditor = { openedEditor = it },
                    onCreate = { name, mode, source -> created = Triple(name, mode, source) },
                    onDuplicate = { duplicated += it },
                    onRename = { id, name -> renamed += id to name },
                    onDelete = { deleted += it },
                    onUseForGame = { usedForGame += it },
                    onUseGlobal = { usedGlobal += it },
                    onClearGame = { clearedGame++ },
                    onExportClick = { exported += it.id },
                )
            }
        }
    }

    private fun ctx() = composeRule.activity

    @Test
    fun list_rendersProfilesWithModeElementCountAndBadges() {
        setContent()
        composeRule.onNodeWithText("Antz").assertIsDisplayed()
        composeRule.onNodeWithText("Teclado Warcraft").assertIsDisplayed()
        composeRule.onNodeWithText("Gamepad · 2 elementos").assertIsDisplayed()
        composeRule.onNodeWithText("Teclado · 0 elementos").assertIsDisplayed()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_active_game))
            .assertIsDisplayed()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_default_badge))
            .assertIsDisplayed()
    }

    @Test
    fun list_showsGlobalBadgeWhenNoPerGameChoice() {
        setContent(
            activeByGame = emptyMap(),
            activeByMode = mapOf(ControlMode.GAMEPAD to "p-antz"),
        )
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_active_global))
            .assertIsDisplayed()
    }

    @Test
    fun tappingARow_opensTheEditor() {
        setContent()
        composeRule
            .onNodeWithContentDescription("Antz, Gamepad, 2 elementos", substring = true)
            .performClick()
        assertEquals("p-antz", openedEditor)
    }

    @Test
    fun row_hasDuplicateAndDeleteAsCustomActions() {
        setContent()
        val node = composeRule
            .onNodeWithContentDescription("Antz, Gamepad, 2 elementos", substring = true)
            .fetchSemanticsNode()
        val labels = node.config.getOrNull(SemanticsProperties.CustomActions)
            ?.map { it.label }.orEmpty()
        assertTrue(labels.contains(ctx().getString(R.string.profiles_duplicate)))
        assertTrue(labels.contains(ctx().getString(R.string.profiles_delete)))
    }

    @Test
    fun row_isAtLeast48dpTall() {
        setContent()
        composeRule
            .onNodeWithContentDescription("Antz, Gamepad, 2 elementos", substring = true)
            .assertHeightIsAtLeast(48.dp)
    }

    @Test
    fun createDialog_createsWithNameModeAndDefaultSource() {
        setContent()
        composeRule
            .onNodeWithContentDescription(ctx().getString(R.string.profiles_create))
            .performClick()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_create_title))
            .assertIsDisplayed()
        // Sem nome, o confirmar fica desligado.
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_create))
            .assertIsNotEnabled()
        composeRule.onNode(hasSetTextAction()).performTextInput("Corrida Antz")
        composeRule.onNodeWithText("Teclado").performClick()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_create))
            .assertIsEnabled()
            .performClick()
        assertEquals(
            Triple("Corrida Antz", ControlMode.KEYBOARD, defaultProfileFor(ControlMode.KEYBOARD)),
            created,
        )
    }

    @Test
    fun createDialog_canStartFromAnExistingProfile() {
        setContent()
        composeRule
            .onNodeWithContentDescription(ctx().getString(R.string.profiles_create))
            .performClick()
        composeRule.onNode(hasSetTextAction()).performTextInput("Antz 2")
        composeRule.onNodeWithText("Antz (Gamepad)").performClick()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_create))
            .performClick()
        assertEquals("Antz 2", created?.first)
        assertEquals(antz, created?.third)
    }

    @Test
    fun menu_duplicateCallsBack() {
        setContent()
        // O ⋮ da fileira do Antz é o segundo botão "Mais ações" (o
        // primeiro é o do Padrão).
        composeRule
            .onAllNodesWithContentDescription(ctx().getString(R.string.action_more))[1]
            .performClick()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_duplicate))
            .performClick()
        assertEquals(listOf("p-antz"), duplicated)
    }

    @Test
    fun menu_renameOpensDialogAndConfirms() {
        setContent()
        composeRule
            .onAllNodesWithContentDescription(ctx().getString(R.string.action_more))[1]
            .performClick()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_rename))
            .performClick()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_rename_title))
            .assertIsDisplayed()
        composeRule.onNode(hasSetTextAction()).performTextClearance()
        composeRule.onNode(hasSetTextAction()).performTextInput("Antz — corrida")
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_rename))
            .performClick()
        assertEquals(listOf("p-antz" to "Antz — corrida"), renamed)
    }

    @Test
    fun menu_deleteAsksForConfirmation() {
        setContent()
        composeRule
            .onAllNodesWithContentDescription(ctx().getString(R.string.action_more))[1]
            .performClick()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_delete))
            .performClick()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_delete_title))
            .assertIsDisplayed()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_delete))
            .performClick()
        assertEquals(listOf("p-antz"), deleted)
    }

    @Test
    fun menu_defaultProfileCannotBeRenamedDeletedOrExported() {
        setContent()
        composeRule
            .onAllNodesWithContentDescription(ctx().getString(R.string.action_more))[0]
            .performClick()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_rename))
            .assertIsNotEnabled()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_delete))
            .assertIsNotEnabled()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_export))
            .assertIsNotEnabled()
    }

    @Test
    fun menu_useForGameAndExportCallBack() {
        setContent(activeByGame = emptyMap())
        composeRule
            .onAllNodesWithContentDescription(ctx().getString(R.string.action_more))[1]
            .performClick()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_use_for_game))
            .performClick()
        assertEquals(listOf("p-antz"), usedForGame)
        composeRule
            .onAllNodesWithContentDescription(ctx().getString(R.string.action_more))[1]
            .performClick()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_export))
            .performClick()
        assertEquals(listOf("p-antz"), exported)
    }

    @Test
    fun emptyState_showsWhenOnlyTheDefaultExists() {
        setContent(
            list = listOf(default),
            activeProfileId = DEFAULT_GAMEPAD_PROFILE_ID,
            activeByMode = emptyMap(),
            activeByGame = emptyMap(),
        )
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_empty_title))
            .assertIsDisplayed()
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_empty_body))
            .assertIsDisplayed()
    }

    @Test
    fun withoutAGame_theScopeNoteSaysGlobal() {
        setContent(gameKey = null, gameName = null, activeByGame = emptyMap())
        composeRule.onNodeWithText(ctx().getString(R.string.profiles_global_scope))
            .assertIsDisplayed()
    }
}
