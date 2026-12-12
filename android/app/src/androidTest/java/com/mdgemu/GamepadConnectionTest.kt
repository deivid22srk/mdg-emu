package com.mdgemu

import android.app.Application
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Detecção de gamepad físico no [AppViewModel]: conectar/desconectar
 * atualiza [AppViewModel.connectedGamepadNames] e
 * [AppViewModel.physicalGamepadConnected], que escondem o overlay
 * virtual no [com.mdgemu.ui.screens.GameScreen]. O scanner real lê os
 * [android.view.InputDevice]s; aqui ele é trocado por um fake (não há
 * como plugar um controle de verdade no teste).
 *
 * Roda no CI (androidTest); não dá para rodar aqui (sem JDK/SDK local).
 */
class GamepadConnectionTest {

    private fun viewModel(): AppViewModel {
        val app = InstrumentationRegistry.getInstrumentation()
            .targetContext.applicationContext as Application
        return AppViewModel(app)
    }

    @Test
    fun connectingAGamepadFlipsTheFlow() {
        val vm = viewModel()
        vm.gamepadScanner = { listOf("Xbox Wireless Controller") }
        vm.refreshGamepads()

        assertEquals(listOf("Xbox Wireless Controller"), vm.connectedGamepadNames.value)
        runBlocking {
            withTimeout(5_000) {
                assertTrue(vm.physicalGamepadConnected.first { it })
            }
        }
    }

    @Test
    fun disconnectingAGamepadFlipsTheFlowBack() {
        val vm = viewModel()
        vm.gamepadScanner = { listOf("8BitDo Pro 2") }
        vm.refreshGamepads()
        runBlocking {
            withTimeout(5_000) { vm.physicalGamepadConnected.first { it } }
        }

        vm.gamepadScanner = { emptyList() }
        vm.refreshGamepads()

        assertEquals(emptyList<String>(), vm.connectedGamepadNames.value)
        runBlocking {
            withTimeout(5_000) {
                assertFalse(vm.physicalGamepadConnected.first { !it })
            }
        }
    }
}
