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
 * atualiza [AppViewModel.connectedGamepads],
 * [AppViewModel.connectedGamepadNames] e
 * [AppViewModel.physicalGamepadConnected], que escondem o overlay
 * virtual no [com.mdgemu.ui.screens.GameScreen]. O scanner real lê os
 * [android.view.InputDevice]s; aqui ele é trocado por um fake (não há
 * como plugar um controle de verdade no teste).
 *
 * A matriz de auto-hide (0/1/2 controles, volta ao desconectar) é
 * testada aqui, no fluxo exato que o [com.mdgemu.ui.screens.GameScreen]
 * lê; a decisão em si ([gamepadOverlayVisible]) é função pura coberta
 * em unidade ([PhysicalGamepadMappingTest]).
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
        vm.gamepadScanner = { listOf(PhysicalGamepad.Info(7, "Xbox Wireless Controller")) }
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
        vm.gamepadScanner = { listOf(PhysicalGamepad.Info(7, "8BitDo Pro 2")) }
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

    @Test
    fun twoGamepadsWithTheSameNameAreBothListed() {
        // Dois controles iguais têm o mesmo nome: dedupar por nome (como
        // o scan antigo fazia) escondia o segundo — a lista precisa do id.
        val vm = viewModel()
        vm.gamepadScanner = {
            listOf(
                PhysicalGamepad.Info(7, "Xbox Wireless Controller"),
                PhysicalGamepad.Info(8, "Xbox Wireless Controller"),
            )
        }
        vm.refreshGamepads()

        assertEquals(2, vm.connectedGamepads.value.size)
        assertEquals(listOf(7, 8), vm.connectedGamepads.value.map { it.id })
        assertEquals(
            listOf("Xbox Wireless Controller", "Xbox Wireless Controller"),
            vm.connectedGamepadNames.value,
        )
        runBlocking {
            withTimeout(5_000) { vm.physicalGamepadConnected.first { it } }
        }
    }

    @Test
    fun disconnectingOneOfTwoKeepsTheOverlayHidden() {
        val vm = viewModel()
        vm.gamepadScanner = {
            listOf(
                PhysicalGamepad.Info(7, "Xbox Wireless Controller"),
                PhysicalGamepad.Info(8, "8BitDo Pro 2"),
            )
        }
        vm.refreshGamepads()
        runBlocking {
            withTimeout(5_000) { vm.physicalGamepadConnected.first { it } }
        }

        vm.gamepadScanner = { listOf(PhysicalGamepad.Info(8, "8BitDo Pro 2")) }
        vm.refreshGamepads()

        assertEquals(listOf(8), vm.connectedGamepads.value.map { it.id })
        runBlocking {
            withTimeout(5_000) { vm.physicalGamepadConnected.first { it } }
        }
    }

    @Test
    fun disconnectingTheLastOfTwoShowsTheOverlayAgain() {
        val vm = viewModel()
        vm.gamepadScanner = {
            listOf(
                PhysicalGamepad.Info(7, "Xbox Wireless Controller"),
                PhysicalGamepad.Info(8, "8BitDo Pro 2"),
            )
        }
        vm.refreshGamepads()
        runBlocking {
            withTimeout(5_000) { vm.physicalGamepadConnected.first { it } }
        }

        vm.gamepadScanner = { emptyList() }
        vm.refreshGamepads()

        assertEquals(emptyList<PhysicalGamepad.Info>(), vm.connectedGamepads.value)
        runBlocking {
            withTimeout(5_000) {
                assertFalse(vm.physicalGamepadConnected.first { !it })
            }
        }
    }

    @Test
    fun reconnectingAfterDisconnectFlipsTheFlowAgain() {
        val vm = viewModel()
        vm.gamepadScanner = { listOf(PhysicalGamepad.Info(7, "Xbox Wireless Controller")) }
        vm.refreshGamepads()
        runBlocking {
            withTimeout(5_000) { vm.physicalGamepadConnected.first { it } }
        }

        vm.gamepadScanner = { emptyList() }
        vm.refreshGamepads()
        runBlocking {
            withTimeout(5_000) { vm.physicalGamepadConnected.first { !it } }
        }

        vm.gamepadScanner = { listOf(PhysicalGamepad.Info(9, "DualSense")) }
        vm.refreshGamepads()
        assertEquals(listOf(9), vm.connectedGamepads.value.map { it.id })
        runBlocking {
            withTimeout(5_000) { vm.physicalGamepadConnected.first { it } }
        }
    }
}
