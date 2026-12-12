package com.mdgemu

import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.assertDoesNotExist
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performKeyPress
import com.mdgemu.data.ControlMode
import com.mdgemu.ui.screens.gamepadOverlayVisible
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

/**
 * Mecânica de navegação por D-pad/teclado que a reforma do gamepad usa:
 * o D-pad move o foco entre os componentes focáveis do M3 e DPAD_CENTER /
 * ENTER clica o item focado. O botão A do controle físico é traduzido
 * para DPAD_CENTER no [MainActivity] — por isso o teste cobre o
 * DPAD_CENTER, não o BUTTON_A (o Compose não trata BUTTON_A como
 * confirmação por conta própria).
 *
 * Roda no CI (androidTest); não dá para rodar aqui (sem JDK/SDK local).
 */
class GamepadFocusTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun dpadMovesFocusBetweenButtons() {
        val firstRequester = remember { FocusRequester() }
        composeRule.setContent {
            Column {
                Button(
                    onClick = {},
                    modifier = Modifier.focusRequester(firstRequester),
                ) { Text("Primeiro") }
                Button(onClick = {}) { Text("Segundo") }
                Button(onClick = {}) { Text("Terceiro") }
            }
            LaunchedEffect(firstRequester) { firstRequester.requestFocus() }
        }
        val first = composeRule.onNodeWithText("Primeiro")
        val second = composeRule.onNodeWithText("Segundo")
        val third = composeRule.onNodeWithText("Terceiro")
        first.assertIsFocused()

        first.performKeyPress(Key.DirectionDown)
        second.assertIsFocused()
        first.assertIsNotFocused()

        second.performKeyPress(Key.DirectionDown)
        third.assertIsFocused()

        third.performKeyPress(Key.DirectionUp)
        second.assertIsFocused()

        second.performKeyPress(Key.DirectionUp)
        first.assertIsFocused()
    }

    @Test
    fun dpadCenterAndEnterClickTheFocusedButton() {
        var clicks by mutableIntStateOf(0)
        val firstRequester = remember { FocusRequester() }
        composeRule.setContent {
            Column {
                Button(
                    onClick = { clicks++ },
                    modifier = Modifier.focusRequester(firstRequester),
                ) { Text("Jogar") }
                Button(onClick = {}) { Text("Outro") }
            }
            LaunchedEffect(firstRequester) { firstRequester.requestFocus() }
        }
        val play = composeRule.onNodeWithText("Jogar")
        play.assertIsFocused()

        play.performKeyPress(Key.DirectionCenter)
        composeRule.runOnIdle { assertEquals(1, clicks) }

        play.performKeyPress(Key.Enter)
        composeRule.runOnIdle { assertEquals(2, clicks) }
    }

    /**
     * Auto-hide do overlay virtual, no nível da composição: a decisão é a
     * mesma função pura que o [com.mdgemu.ui.screens.GameScreen] usa
     * ([gamepadOverlayVisible]), alimentada pelo fluxo
     * `physicalGamepadConnected` — cuja matriz (0/1/2 controles, volta ao
     * desconectar) está no [GamepadConnectionTest]. Aqui o que se prova é
     * que a decisão vira presença/ausência do overlay na tela: 0 controles
     * mostra, 1 ou 2 escondem, desconectar mostra de novo.
     */
    @Test
    fun overlayHidesWithAnyGamepadAndReturnsOnDisconnect() {
        var connectedCount by mutableIntStateOf(0)
        composeRule.setContent {
            Column {
                if (gamepadOverlayVisible(
                        touchControlsEnabled = true,
                        controlMode = ControlMode.GAMEPAD,
                        physicalGamepadConnected = connectedCount > 0,
                        gamepadEnabled = true,
                    )
                ) {
                    Text("Overlay virtual")
                }
            }
        }

        composeRule.onNodeWithText("Overlay virtual").assertIsDisplayed()

        composeRule.runOnIdle { connectedCount = 1 }
        composeRule.onNodeWithText("Overlay virtual").assertDoesNotExist()

        composeRule.runOnIdle { connectedCount = 2 }
        composeRule.onNodeWithText("Overlay virtual").assertDoesNotExist()

        composeRule.runOnIdle { connectedCount = 0 }
        composeRule.onNodeWithText("Overlay virtual").assertIsDisplayed()
    }
}
