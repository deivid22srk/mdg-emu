package com.mdgemu

import com.mdgemu.install.ConvertState
import com.mdgemu.install.InstallKind
import com.mdgemu.install.InstallableGame
import com.mdgemu.ui.screens.ConvertBackAction
import com.mdgemu.ui.screens.convertBackAction
import com.mdgemu.ui.screens.isConvertEditingDirty
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * Regressão do bug "voltar do sistema furava o cancelamento": sem
 * BackHandler, o gesto saía da tela de conversão e o trabalho continuava
 * rodando em segundo plano (ou a edição era descartada sem avisar).
 * A decisão do que o voltar faz vive em [convertBackAction] (pura) e é
 * testada aqui; o BackHandler em si só a executa (verificação no APK).
 * (Sem Robolectric, o teste não constrói `Uri`: o ramo da capa é coberto
 * via `hasCover` de [isConvertEditingDirty].)
 */
class ConvertBackActionTest {

    private fun editing(gameName: String = "Antz") = ConvertState.Editing(
        item = InstallableGame("Antz", "antz/antz.bin", InstallKind.BIN_CUE, 0),
        sourceFile = File("/tmp/antz.bin"),
        cueFile = File("/tmp/antz.cue"),
        detectedName = "Antz",
        gameName = gameName,
        coverUri = null,
        outputIso = File("/tmp/Antz.iso"),
        error = null,
    )

    @Test
    fun `running asks for confirmation before cancelling`() {
        val running = ConvertState.Running(
            InstallableGame("Antz", "antz/antz.bin", InstallKind.BIN_CUE, 0),
            progress = com.mdgemu.install.IsoConverter.ConvertProgress(
                phase = com.mdgemu.install.IsoConverter.ConvertPhase.READING,
                writtenBytes = 0,
                totalBytes = 100,
            ),
        )
        assertEquals(ConvertBackAction.CONFIRM_CANCEL, convertBackAction(running))
    }

    @Test
    fun `clean editing goes back without confirmation`() {
        assertEquals(ConvertBackAction.BACK, convertBackAction(editing()))
        assertFalse(isConvertEditingDirty("Antz", "Antz", false))
    }

    @Test
    fun `renamed game asks for confirmation before discarding`() {
        val renamed = editing(gameName = "Antz 2")
        assertTrue(isConvertEditingDirty("Antz 2", "Antz", false))
        assertEquals(ConvertBackAction.CONFIRM_DISCARD, convertBackAction(renamed))
    }

    @Test
    fun `chosen cover counts as dirty editing`() {
        assertTrue(isConvertEditingDirty("Antz", "Antz", true))
        assertFalse(isConvertEditingDirty("Antz", "Antz", false))
    }

    @Test
    fun `done failed and idle go back without confirmation`() {
        val item = InstallableGame("Antz", "antz/antz.bin", InstallKind.BIN_CUE, 0)
        assertEquals(ConvertBackAction.BACK, convertBackAction(ConvertState.Done(item, File("/tmp/Antz.iso"))))
        assertEquals(ConvertBackAction.BACK, convertBackAction(ConvertState.Failed(item, "falhou")))
        assertEquals(ConvertBackAction.BACK, convertBackAction(ConvertState.Idle))
    }
}
