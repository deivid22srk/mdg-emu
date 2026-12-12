package com.mdgemu.ui

import android.content.pm.ActivityInfo
import androidx.activity.ComponentActivity
import androidx.compose.material3.Slider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsToggleable
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.hasSetProgressAction
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ButtonKind
import com.mdgemu.data.ControlButton
import com.mdgemu.data.ControlElement
import com.mdgemu.data.CpuMode
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.KeyboardLayout
import com.mdgemu.data.Resolution
import com.mdgemu.data.ThemeMode
import com.mdgemu.data.defaultKeyboardProfile
import com.mdgemu.ui.components.GamepadOverlay
import com.mdgemu.ui.components.LabeledSlider
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.components.VirtualKeyboardOverlay
import com.mdgemu.ui.screens.ControlEditorScreen
import com.mdgemu.ui.screens.ControlElementScreen
import com.mdgemu.ui.theme.MdgTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

/**
 * Testes de semântica de acessibilidade (TalkBack): rótulos, valores
 * falados, ações do editor e piso de 48dp nos alvos. Rodam no emulador
 * (androidTest); não há JDK/SDK nesta máquina, então o CI é a autoridade.
 *
 * O overlay é testado em paisagem: em retrato estreito o encolhimento
 * por largura (maxWidth/9) vence o piso de 48dp por construção — 3 botões
 * de 48dp não cabem lado a lado abaixo de 432dp de largura.
 */
class AccessibilitySemanticsTest {

    @get:Rule
    val composeTestRule = createAndroidComposeRule<ComponentActivity>()

    private fun setContent(content: @androidx.compose.runtime.Composable () -> Unit) {
        composeTestRule.setContent {
            MdgTheme(AppSettings(themeMode = ThemeMode.DARK, dynamicColor = false)) {
                content()
            }
        }
    }

    @Test
    fun labeledSlider_announcesLabelAndValue_andKeepsAdjustAction() {
        setContent {
            LabeledSlider(label = "Opacidade", valueLabel = "60%") {
                Slider(value = 0.6f, onValueChange = {})
            }
        }
        composeTestRule
            .onNodeWithContentDescription("Opacidade: 60%")
            .assertExists()
            .assert(hasSetProgressAction())
    }

    @Test
    fun switchRow_rowIsToggleableWithLabel() {
        setContent {
            SwitchRow(
                title = "Controles na tela",
                summary = "Mostra D-pad e botões durante o jogo.",
                checked = true,
                onCheckedChange = {},
            )
        }
        composeTestRule
            .onNodeWithText("Controles na tela", substring = true)
            .assertIsToggleable()
            .assertIsOn()
    }

    @Test
    fun controlEditor_canvasButtonHasDescription_opensElementAndMovesWithoutDragging() {
        // O editor novo trabalha sobre um perfil (não mais sobre os layouts
        // crus): a tecla W vem do perfil padrão de teclado.
        val profile = defaultKeyboardProfile()
        var openedElement: String? = null
        var currentProfile = profile
        setContent {
            ControlEditorScreen(
                profile = currentProfile,
                onProfileChange = { currentProfile = it },
                onOpenElement = { openedElement = it },
                onReset = {},
                onBack = {},
            )
        }
        // Tecla W do perfil padrão: 508/800 = 64% horizontal,
        // 104/360 = 29% vertical. Strings via recursos (o emulador do CI
        // pode estar em outro locale).
        val ctx = composeTestRule.activity
        val keyDescription = "W, " + ctx.getString(R.string.drawer_position, 64, 29)
        val key = composeTestRule.onNodeWithContentDescription(
            keyDescription,
            substring = true,
        )
        key.assertExists()
        key.performClick()
        // Tocar abre a tela dedicada do controle (não há mais painel
        // embutido no editor).
        val wElement = profile.elements.single { it.label == "W" }
        assertEquals(wElement.id, openedElement)

        // Na tela dedicada, o MovePad move sem arrastar: um toque para
        // cima, 29% − 2% = 27% vertical, e o salvar entrega o elemento.
        var saved: ControlElement? = null
        setContent {
            ControlElementScreen(
                element = wElement,
                onSave = { saved = it },
                onDelete = {},
                onBack = {},
            )
        }
        val moveUp = composeTestRule.onNodeWithContentDescription(
            ctx.getString(R.string.drawer_move_up),
        )
        moveUp.assertExists()
        moveUp.performScrollTo()
        moveUp.performClick()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.drawer_position, 64, 27))
            .assertExists()
        composeTestRule
            .onNodeWithText(ctx.getString(R.string.action_save))
            .performClick()
        assertEquals(wElement.y - 0.02f, saved?.y ?: -1f, 0.001f)
    }

    @Test
    fun gamepadOverlay_buttonAtLeast48dpAtMinScale() {
        composeTestRule.activity.requestedOrientation =
            ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        composeTestRule.waitForIdle()
        setContent {
            GamepadOverlay(
                settings = EffectiveSettings(
                    cpuMode = CpuMode.JIT,
                    fpsLimit = 60,
                    resolution = Resolution.NATIVE,
                    touchScale = 0.75f,
                    touchOpacity = 0.6f,
                    leftHanded = false,
                    haptics = false,
                    showFps = true,
                ),
                onInput = { _, _ -> },
            )
        }
        // Escala mínima (0,75): sem o piso, o botão mediria 40,5dp.
        composeTestRule
            .onNodeWithContentDescription(composeTestRule.activity.getString(R.string.control_button_a))
            .assertExists()
            .assertWidthIsAtLeast(48.dp)
            .assertHeightIsAtLeast(48.dp)
    }

    @Test
    fun virtualKeyboard_keyButtonAtLeast48dpAtMinScale() {
        composeTestRule.activity.requestedOrientation =
            ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        composeTestRule.waitForIdle()
        setContent {
            VirtualKeyboardOverlay(
                layout = KeyboardLayout(
                    buttons = listOf(
                        ControlButton(
                            id = "t1",
                            kind = ButtonKind.KEY,
                            code = 0x11,
                            label = "W",
                            x = 0.5f,
                            y = 0.5f,
                            size = 0.5f,
                        ),
                    ),
                ),
                settings = EffectiveSettings(
                    cpuMode = CpuMode.JIT,
                    fpsLimit = 60,
                    resolution = Resolution.NATIVE,
                    touchScale = 0.75f,
                    touchOpacity = 0.6f,
                    leftHanded = false,
                    haptics = false,
                    showFps = true,
                ),
                onKey = { _, _ -> },
            )
        }
        // Tecla de 36dp × 0,5 de largura: o visual é pequeno, mas a área
        // de toque (e o foco do TalkBack) tem o piso de 48dp.
        composeTestRule
            .onNodeWithContentDescription(
                composeTestRule.activity.getString(R.string.control_key_button, "W"),
            )
            .assertExists()
            .assertWidthIsAtLeast(48.dp)
            .assertHeightIsAtLeast(48.dp)
    }
}
