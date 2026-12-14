package com.mdgemu

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Roteamento do gamepad físico (guest × UI), fixado em teste de unidade.
 * As decisões de "voltar" do drawer/conversor migraram para o Dart
 * (`game_drawer.dart` / tela de conversão) com os mesmos casos lá.
 */
class GamepadNavigationTest {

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
}
