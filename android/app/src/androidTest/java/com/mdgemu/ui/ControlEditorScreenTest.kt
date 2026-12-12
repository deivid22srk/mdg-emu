package com.mdgemu.ui

import android.view.KeyEvent
import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyPress
import androidx.compose.ui.test.performSetProgress
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.rememberNavController
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.BindingTarget
import com.mdgemu.data.ControlBinding
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.ControlMode
import com.mdgemu.data.ControlProfile
import com.mdgemu.data.ThemeMode
import com.mdgemu.ui.screens.ControlElementScreen
import com.mdgemu.ui.screens.ControlProfileEditorScreen
import com.mdgemu.ui.screens.withDefaultElements
import com.mdgemu.ui.theme.MdgTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test

/**
 * Testes de UI do editor de perfis (frente 3): canvas, tela dedicada,
 * navegação entre elas e captura de ligação. Rodam no emulador
 * (androidTest); não há JDK/SDK nesta máquina, então o CI é a autoridade.
 *
 * O arraste no canvas não é testado aqui (gesto de ponteiro no emulador é
 * frágil e a lógica de mover/snap já está coberta em unidade); o que
 * estas telas garantem é a navegação, a persistência via callbacks e a
 * captura.
 */
class ControlEditorScreenTest {

    @get:Rule
    val composeTestRule = createAndroidComposeRule<ComponentActivity>()

    private var profile by mutableStateOf(testProfile())
    private var openedElementId: String? = null
    private var savedElement: ControlElement? = null
    private var deleted = false

    @Before
    fun setUp() {
        profile = testProfile()
        openedElementId = null
        savedElement = null
        deleted = false
    }

    private fun setContent(content: @Composable () -> Unit) {
        composeTestRule.setContent {
            MdgTheme(AppSettings(themeMode = ThemeMode.DARK, dynamicColor = false)) {
                content()
            }
        }
    }

    private fun setEditorContent() {
        setContent {
            ControlProfileEditorScreen(
                profile = profile,
                onProfileChange = { profile = it },
                onOpenElement = { openedElementId = it },
                onReset = { profile = profile.withDefaultElements() },
                onBack = {},
            )
        }
    }

    private fun setElementContent() {
        setContent {
            ControlElementScreen(
                element = profile.elements.single { it.id == "el-w" },
                onSave = { savedElement = it },
                onDelete = { deleted = true },
                onBack = {},
            )
        }
    }

    @Test
    fun canvas_showsElementWithSpokenDescription() {
        setEditorContent()
        val description = "W, " + composeTestRule.activity.getString(
            R.string.drawer_position,
            64,
            29,
        )
        composeTestRule
            .onNodeWithContentDescription(description, substring = true)
            .assertExists()
    }

    @Test
    fun canvas_tapOpensElementScreen() {
        setEditorContent()
        val description = "W, " + composeTestRule.activity.getString(
            R.string.drawer_position,
            64,
            29,
        )
        composeTestRule
            .onNodeWithContentDescription(description, substring = true)
            .performClick()
        assertEquals("el-w", openedElementId)
    }

    @Test
    fun gridToggle_flipsContentDescription() {
        setEditorContent()
        val ctx = composeTestRule.activity
        composeTestRule
            .onNodeWithContentDescription(ctx.getString(R.string.control_editor_grid_hide))
            .assertExists()
            .performClick()
        composeTestRule
            .onNodeWithContentDescription(ctx.getString(R.string.control_editor_grid_show))
            .assertExists()
    }

    @Test
    fun addButton_createsElementAtCenterAndOpensIt() {
        setEditorContent()
        val ctx = composeTestRule.activity
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.control_editor_add))
            .performClick()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.control_type_button))
            .performClick()
        assertTrue(
            openedElementId != null &&
                openedElementId != "el-w" &&
                openedElementId != "el-stick",
        )
        val description = ctx.getString(R.string.control_type_button) + ", " +
            ctx.getString(R.string.drawer_position, 50, 50)
        composeTestRule
            .onNodeWithContentDescription(description, substring = true)
            .assertExists()
    }

    @Test
    fun reset_restoresDefaultAfterConfirmation() {
        setEditorContent()
        val ctx = composeTestRule.activity
        composeTestRule
            .onNodeWithContentDescription(ctx.getString(R.string.action_reset))
            .performClick()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.control_editor_reset_title))
            .assertExists()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.action_cancel))
            .performClick()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.control_editor_reset_title))
            .assertDoesNotExist()
        assertEquals(2, profile.elements.size)
        composeTestRule
            .onNodeWithContentDescription(ctx.getString(R.string.action_reset))
            .performClick()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.action_reset))
            .performClick()
        assertEquals(20, profile.elements.size)
        val description = "1, " + ctx.getString(R.string.drawer_position, 30, 29)
        composeTestRule
            .onNodeWithContentDescription(description, substring = true)
            .assertExists()
    }

    @Test
    fun elementScreen_scaleAndOpacityPersistOnSave() {
        setElementContent()
        val ctx = composeTestRule.activity
        composeTestRule
            .onNodeWithContentDescription(
                ctx.getString(R.string.control_element_scale_value, 100),
            )
            .performSetProgress(2f)
        composeTestRule
            .onNodeWithContentDescription(
                ctx.getString(R.string.control_element_scale_value, 200),
            )
            .assertExists()
        composeTestRule
            .onNodeWithContentDescription(
                ctx.getString(R.string.control_element_opacity_value, 100),
            )
            .performSetProgress(0.5f)
        composeTestRule
            .onNodeWithContentDescription(
                ctx.getString(R.string.control_element_opacity_value, 50),
            )
            .assertExists()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.action_save))
            .performClick()
        assertEquals(2f, savedElement?.scale ?: -1f, 0.001f)
        assertEquals(0.5f, savedElement?.opacity ?: -1f, 0.001f)
    }

    @Test
    fun elementScreen_deleteRequiresConfirmation() {
        setElementContent()
        val ctx = composeTestRule.activity
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.control_element_delete))
            .performClick()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.control_element_delete_title))
            .assertExists()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.action_cancel))
            .performClick()
        assertFalse(deleted)
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.control_element_delete))
            .performClick()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.action_delete))
            .performClick()
        assertTrue(deleted)
    }

    @Test
    fun elementScreen_movePadMovesElement() {
        setElementContent()
        val ctx = composeTestRule.activity
        composeTestRule
            .onNodeWithContentDescription(ctx.getString(R.string.drawer_move_up))
            .performClick()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.drawer_position, 64, 27))
            .assertExists()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.action_save))
            .performClick()
        assertEquals(0.64f, savedElement?.x ?: -1f, 0.001f)
        assertEquals(0.27f, savedElement?.y ?: -1f, 0.001f)
    }

    @Test
    fun elementScreen_captureKeyboardKey() {
        setElementContent()
        val ctx = composeTestRule.activity
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.control_element_capture))
            .performClick()
        composeTestRule.waitForIdle()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.control_element_listening))
            .assertExists()
        composeTestRule
            .onRoot()
            .performKeyPress(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_A))
        composeTestRule.waitForIdle()
        composeTestRule.onNodeWithText("A").assertExists()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.control_element_binding_keyboard))
            .assertExists()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.action_save))
            .performClick()
        val bindings = savedElement?.bindings ?: emptyList()
        assertEquals(2, bindings.size)
        assertTrue(
            bindings.any { it.target == BindingTarget.KEYBOARD && it.code == 0x1E },
        )
    }

    @Test
    fun navigation_canvasToElementAndBack() {
        composeTestRule.setContent {
            MdgTheme(AppSettings(themeMode = ThemeMode.DARK, dynamicColor = false)) {
                val navController = rememberNavController()
                NavHost(
                    navController = navController,
                    startDestination = Routes.controlEditor(profile.id),
                ) {
                    composable(Routes.CONTROL_EDITOR) {
                        ControlProfileEditorScreen(
                            profile = profile,
                            onProfileChange = { profile = it },
                            onOpenElement = { elementId ->
                                navController.navigate(
                                    Routes.controlElement(profile.id, elementId),
                                )
                            },
                            onReset = { profile = profile.withDefaultElements() },
                            onBack = { navController.popBackStack() },
                        )
                    }
                    composable(Routes.CONTROL_ELEMENT) { backStackEntry ->
                        val elementId = backStackEntry.arguments?.getString("elementId")
                        val element = profile.elements.firstOrNull { it.id == elementId }
                        if (element != null) {
                            ControlElementScreen(
                                element = element,
                                onSave = { updated ->
                                    profile = profile.copy(
                                        elements = profile.elements.map {
                                            if (it.id == updated.id) updated else it
                                        },
                                    )
                                },
                                onDelete = {},
                                onBack = { navController.popBackStack() },
                            )
                        }
                    }
                }
            }
        }
        val ctx = composeTestRule.activity
        val description = "W, " + ctx.getString(R.string.drawer_position, 64, 29)
        composeTestRule
            .onNodeWithContentDescription(description, substring = true)
            .performClick()
        composeTestRule
            .onNodeWithContentDescription(
                ctx.getString(R.string.control_element_scale_value, 100),
            )
            .assertExists()
        composeTestRule
            .onNodeWithContentDescription(ctx.getString(R.string.action_back))
            .performClick()
        composeTestRule
            .onNodeWithContentDescription(description, substring = true)
            .assertExists()
    }

    private fun testProfile(): ControlProfile = ControlProfile(
        id = "p1",
        name = "Teste",
        mode = ControlMode.KEYBOARD,
        elements = listOf(
            ControlElement(
                id = "el-w",
                type = ControlElementType.BUTTON,
                shape = ControlElementShape.ROUND_RECT,
                x = 0.64f,
                y = 0.29f,
                scale = 1f,
                opacity = 1f,
                bindings = listOf(
                    ControlBinding(BindingTarget.KEYBOARD, 0x11, "W"),
                ),
                label = "W",
                toggle = false,
                visible = true,
            ),
            ControlElement(
                id = "el-stick",
                type = ControlElementType.STICK,
                shape = ControlElementShape.CIRCLE,
                x = 0.24f,
                y = 0.52f,
                scale = 1f,
                opacity = 1f,
                bindings = emptyList(),
                label = "Analógico",
                toggle = false,
                visible = true,
            ),
        ),
        cursorSpeed = 1f,
    )
}
