package com.mdgemu

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.platform.app.InstrumentationRegistry
import com.mdgemu.data.AppSettings
import com.mdgemu.ui.screens.ConfirmCancelConvertDialog
import com.mdgemu.ui.screens.ConfirmDiscardConvertDialog
import com.mdgemu.ui.theme.MdgTheme
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

/**
 * Teste de semântica/UI dos diálogos de voltar da conversão (ConvertScreen):
 * o gesto de voltar em execução pede confirmação antes de cancelar, e com
 * edição suja pede confirmação antes de descartar. Roda no CI
 * (connectedAndroidTest) — não há emulador nesta máquina.
 */
class ConvertBackDialogTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun string(res: Int): String =
        InstrumentationRegistry.getInstrumentation().targetContext.getString(res)

    @Test
    fun cancelDialogShowsCopyAndConfirmCallsOnConfirm() {
        var confirmed = false
        var dismissed = false
        composeRule.setContent {
            MdgTheme(AppSettings()) {
                ConfirmCancelConvertDialog(
                    onConfirm = { confirmed = true },
                    onDismiss = { dismissed = true },
                )
            }
        }
        composeRule.onNodeWithText(string(R.string.convert_cancel_confirm_title)).assertIsDisplayed()
        composeRule.onNodeWithText(string(R.string.convert_cancel_confirm_body)).assertIsDisplayed()
        composeRule.onNodeWithText(string(R.string.convert_cancel_action)).assertIsDisplayed()
        composeRule.onNodeWithText(string(R.string.action_continue)).assertIsDisplayed()

        composeRule.onNodeWithText(string(R.string.convert_cancel_action)).performClick()
        assertTrue(confirmed)
        assertFalse(dismissed)
    }

    @Test
    fun cancelDialogDismissCallsOnDismiss() {
        var confirmed = false
        var dismissed = false
        composeRule.setContent {
            MdgTheme(AppSettings()) {
                ConfirmCancelConvertDialog(
                    onConfirm = { confirmed = true },
                    onDismiss = { dismissed = true },
                )
            }
        }
        composeRule.onNodeWithText(string(R.string.action_continue)).performClick()
        assertTrue(dismissed)
        assertFalse(confirmed)
    }

    @Test
    fun discardDialogShowsCopyAndConfirmCallsOnConfirm() {
        var confirmed = false
        composeRule.setContent {
            MdgTheme(AppSettings()) {
                ConfirmDiscardConvertDialog(
                    onConfirm = { confirmed = true },
                    onDismiss = {},
                )
            }
        }
        composeRule.onNodeWithText(string(R.string.convert_discard_confirm_title)).assertIsDisplayed()
        composeRule.onNodeWithText(string(R.string.convert_discard_confirm_body)).assertIsDisplayed()
        composeRule.onNodeWithText(string(R.string.action_discard)).assertIsDisplayed()

        composeRule.onNodeWithText(string(R.string.action_discard)).performClick()
        assertTrue(confirmed)
    }
}
