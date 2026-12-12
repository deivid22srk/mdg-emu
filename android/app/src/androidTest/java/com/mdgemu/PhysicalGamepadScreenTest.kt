package com.mdgemu

import android.app.Application
import androidx.compose.ui.test.assertDoesNotExist
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.platform.app.InstrumentationRegistry
import com.mdgemu.ui.screens.PhysicalGamepadScreen
import org.junit.Rule
import org.junit.Test

/**
 * Tela de controle físico: lista de controles (nome + id), seleção do
 * ativo com mais de um, e a captura de botão entrando no estado de
 * escuta. O vínculo de verdade (apertar o botão) e o teste de entrada ao
 * vivo só existem com controle físico — dependem do APK no aparelho.
 *
 * Roda no CI (androidTest); não dá para rodar aqui (sem JDK/SDK local).
 */
class PhysicalGamepadScreenTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun viewModel(): AppViewModel {
        val app = InstrumentationRegistry.getInstrumentation()
            .targetContext.applicationContext as Application
        return AppViewModel(app)
    }

    private fun string(resId: Int): String = composeRule.activity.getString(resId)

    private fun string(resId: Int, vararg args: Any): String =
        composeRule.activity.getString(resId, *args)

    @Test
    fun noGamepadsShowsEmptyStateAndMappingRows() {
        val vm = viewModel()
        vm.gamepadScanner = { emptyList() }
        vm.refreshGamepads()

        composeRule.setContent { PhysicalGamepadScreen(viewModel = vm, onBack = {}) }

        composeRule.onNodeWithText(string(R.string.controls_gamepad_none)).assertIsDisplayed()
        composeRule.onNodeWithText(string(R.string.physical_button_a)).assertIsDisplayed()
        composeRule.onNodeWithText(string(R.string.physical_gamepad_reset)).assertIsDisplayed()
        composeRule.onNodeWithText(string(R.string.physical_gamepad_test_hint)).assertIsDisplayed()
    }

    @Test
    fun twoGamepadsShowBothNamesIdsAndAutoChoice() {
        val vm = viewModel()
        vm.gamepadScanner = {
            listOf(
                PhysicalGamepad.Info(7, "Xbox Wireless Controller"),
                PhysicalGamepad.Info(8, "Xbox Wireless Controller"),
            )
        }
        vm.refreshGamepads()

        composeRule.setContent { PhysicalGamepadScreen(viewModel = vm, onBack = {}) }

        composeRule.onNodeWithText(string(R.string.physical_gamepad_auto)).assertIsDisplayed()
        composeRule.onNodeWithText(string(R.string.controls_gamepad_id, 7)).assertIsDisplayed()
        composeRule.onNodeWithText(string(R.string.controls_gamepad_id, 8)).assertIsDisplayed()
    }

    @Test
    fun tappingAButtonRowEntersListeningState() {
        val vm = viewModel()
        vm.gamepadScanner = { emptyList() }
        vm.refreshGamepads()

        composeRule.setContent { PhysicalGamepadScreen(viewModel = vm, onBack = {}) }

        composeRule.onNodeWithText(string(R.string.physical_button_a)).performClick()
        composeRule.onNodeWithText(string(R.string.physical_gamepad_listening)).assertIsDisplayed()

        // Tocar de novo cancela a escuta.
        composeRule.onNodeWithText(string(R.string.physical_button_a)).performClick()
        composeRule.onNodeWithText(string(R.string.physical_gamepad_listening))
            .assertDoesNotExist()
    }
}
