package com.mdgemu

import com.mdgemu.install.ConvertState
import com.mdgemu.install.InstallKind
import com.mdgemu.install.InstallableGame
import com.mdgemu.install.IsoConverter
import com.mdgemu.ui.screens.GameDrawerPage
import com.mdgemu.ui.screens.drawerBackTarget
import com.mdgemu.ui.screens.ConvertBackAction
import com.mdgemu.ui.screens.convertBackAction
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Decisões de navegação por gamepad/voltar, fixadas em teste de unidade
 * (funções puras — o comportamento no APK é o mesmo, só falta a
 * confirmação com controle físico no CI).
 */
class GamepadNavigationTest {

    // --- Roteamento gamepad -> guest ou UI (GamepadInput.routeToGuest) ---

    @Test
    fun `gamepad goes to guest only while the game is running and UI is not capturing it`() {
        assertTrue(GamepadInput.routeToGuest(gamepadEnabled = true, gameRunning = true, uiCapture = false))
    }

    @Test
    fun `gamepad goes to UI when the game is not running`() {
        assertFalse(GamepadInput.routeToGuest(gamepadEnabled = true, gameRunning = false, uiCapture = false))
    }

    @Test
    fun `gamepad goes to UI when the drawer or a dialog captures it`() {
        assertFalse(GamepadInput.routeToGuest(gamepadEnabled = true, gameRunning = true, uiCapture = true))
    }

    @Test
    fun `gamepad goes to UI when physical gamepad input is disabled`() {
        assertFalse(GamepadInput.routeToGuest(gamepadEnabled = false, gameRunning = true, uiCapture = false))
    }

    // --- Voltar com o drawer aberto (GameScreen BackHandler) ---

    @Test
    fun `back on the drawer list closes the drawer`() {
        assertNull(drawerBackTarget(GameDrawerPage.List))
    }

    @Test
    fun `back on any drawer page returns to the list`() {
        assertEquals(GameDrawerPage.List, drawerBackTarget(GameDrawerPage.SaveStates))
        assertEquals(GameDrawerPage.List, drawerBackTarget(GameDrawerPage.Performance))
        assertEquals(GameDrawerPage.List, drawerBackTarget(GameDrawerPage.Controls))
        assertEquals(GameDrawerPage.List, drawerBackTarget(GameDrawerPage.Video))
        assertEquals(GameDrawerPage.List, drawerBackTarget(GameDrawerPage.Game))
        assertEquals(GameDrawerPage.List, drawerBackTarget(GameDrawerPage.System))
    }

    // O editor embutido morreu (frente 2): não há mais páginas
    // EditGamepad/EditKeyboard no drawer — os perfis vivem na rota
    // `controlProfiles` (ver Routes.CONTROL_PROFILES).

    // --- Voltar na conversão (ConvertScreen BackHandler) ---

    private val item = InstallableGame("Antz", "antz/antz.cue", InstallKind.BIN_CUE, 100L)

    @Test
    fun `back during a running conversion cancels it`() {
        val running = ConvertState.Running(
            item = item,
            progress = IsoConverter.ConvertProgress(
                phase = IsoConverter.ConvertPhase.WRITING,
                writtenBytes = 10L,
                totalBytes = 100L,
            ),
        )
        assertEquals(ConvertBackAction.CONFIRM_CANCEL, convertBackAction(running))
    }

    @Test
    fun `back outside a running conversion does not cancel`() {
        assertEquals(ConvertBackAction.BACK, convertBackAction(ConvertState.Idle))
        assertEquals(ConvertBackAction.BACK, convertBackAction(ConvertState.Done(item, File("antz.iso"))))
        assertEquals(ConvertBackAction.BACK, convertBackAction(ConvertState.Failed(item, "falhou")))
    }
}
