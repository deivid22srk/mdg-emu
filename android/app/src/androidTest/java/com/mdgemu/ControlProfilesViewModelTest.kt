package com.mdgemu

import android.app.Application
import androidx.test.platform.app.InstrumentationRegistry
import com.mdgemu.data.ControlBinding
import com.mdgemu.data.ControlElement
import com.mdgemu.data.ControlElementType
import com.mdgemu.data.ControlMode
import com.mdgemu.data.ControlProfile
import com.mdgemu.data.DEFAULT_GAMEPAD_PROFILE_ID
import com.mdgemu.data.ControlElementShape
import com.mdgemu.data.BindingTarget
import com.mdgemu.data.decodeControlProfile
import com.mdgemu.data.encodeControlProfile
import java.util.UUID
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Perfis de controles no [AppViewModel] (frente 2): criar, duplicar,
 * renomear, apagar, importar/exportar e o ativo por jogo/global, com o
 * DataStore real do app de teste. Os nomes são únicos por teste porque
 * o DataStore persiste entre os testes da mesma execução — cada teste
 * apaga o que criou.
 *
 * Roda no CI (androidTest); não dá para rodar aqui (sem JDK/SDK local).
 */
class ControlProfilesViewModelTest {

    private fun viewModel(): AppViewModel {
        val app = InstrumentationRegistry.getInstrumentation()
            .targetContext.applicationContext as Application
        return AppViewModel(app)
    }

    private fun uniqueName(base: String) = "$base ${UUID.randomUUID().toString().take(8)}"

    private fun awaitProfiles(
        vm: AppViewModel,
        predicate: (List<ControlProfile>) -> Boolean,
    ): List<ControlProfile> = runBlocking {
        withTimeout(10_000) { vm.controlProfiles.first(predicate) }
    }

    private fun awaitActive(
        vm: AppViewModel,
        gameKey: String?,
        profileId: String,
    ): ControlProfile? = runBlocking {
        withTimeout(10_000) {
            vm.activeProfileFor(gameKey).first { it?.id == profileId }
        }
    }

    @Test
    fun defaultProfileIsAlwaysPresent() {
        val vm = viewModel()
        val profiles = awaitProfiles(vm) { it.isNotEmpty() }
        assertTrue(profiles.any { it.id == DEFAULT_GAMEPAD_PROFILE_ID })
    }

    @Test
    fun createDuplicateRenameDeleteUpdateTheList() {
        val vm = viewModel()
        val name = uniqueName("Corrida")
        vm.createProfile(name, ControlMode.GAMEPAD, null)
        val created = awaitProfiles(vm) { list -> list.any { it.name == name } }
            .first { it.name == name }
        assertEquals(ControlMode.GAMEPAD, created.mode)
        assertTrue(created.elements.isEmpty())

        vm.duplicateProfile(created.id)
        val copy = awaitProfiles(vm) { list ->
            list.any { it.name == "$name (cópia)" }
        }.first { it.name == "$name (cópia)" }

        val renamed = uniqueName("Corrida 2")
        vm.renameProfile(copy.id, renamed)
        awaitProfiles(vm) { list -> list.any { it.id == copy.id && it.name == renamed } }

        vm.deleteProfile(copy.id)
        awaitProfiles(vm) { list -> list.none { it.id == copy.id } }
        vm.deleteProfile(created.id)
        awaitProfiles(vm) { list -> list.none { it.id == created.id } }
    }

    @Test
    fun createFromASourceCopiesItsElements() {
        val vm = viewModel()
        val sourceName = uniqueName("Base")
        vm.createProfile(sourceName, ControlMode.KEYBOARD, null)
        val source = awaitProfiles(vm) { list -> list.any { it.name == sourceName } }
            .first { it.name == sourceName }
        // O teste não tem editor: importa um perfil com elementos e o
        // usa como fonte da criação (a cópia é o mesmo caminho).
        val withElements = ControlProfile(
            id = UUID.randomUUID().toString(),
            name = uniqueName("Com botões"),
            mode = ControlMode.GAMEPAD,
            elements = listOf(
                ControlElement(
                    id = "e1",
                    type = ControlElementType.BUTTON,
                    shape = ControlElementShape.CIRCLE,
                    x = 0.5f,
                    y = 0.5f,
                    label = "A",
                    bindings = listOf(
                        ControlBinding(BindingTarget.GAMEPAD, 0, "A"),
                    ),
                ),
            ),
        )
        runBlocking { assertTrue(vm.importProfile(encodeControlProfile(withElements))) }
        val imported = awaitProfiles(vm) { list ->
            list.any { it.name == withElements.name }
        }.first { it.name == withElements.name }

        val childName = uniqueName("Filho")
        vm.createProfile(childName, ControlMode.GAMEPAD, imported)
        val child = awaitProfiles(vm) { list -> list.any { it.name == childName } }
            .first { it.name == childName }
        assertEquals(imported.elements, child.elements)

        vm.deleteProfile(child.id)
        vm.deleteProfile(imported.id)
        vm.deleteProfile(source.id)
        awaitProfiles(vm) { list ->
            list.none { it.id == child.id || it.id == imported.id || it.id == source.id }
        }
    }

    @Test
    fun deleteOfTheDefaultIsRefused() {
        val vm = viewModel()
        val before = awaitProfiles(vm) { it.isNotEmpty() }
        vm.deleteProfile(DEFAULT_GAMEPAD_PROFILE_ID)
        // Sem mudança observável: o padrão continua lá.
        val after = awaitProfiles(vm) { it.any { p -> p.id == DEFAULT_GAMEPAD_PROFILE_ID } }
        assertEquals(before.size, after.size)
    }

    @Test
    fun importAndExportRoundTrip() {
        val vm = viewModel()
        val original = ControlProfile(
            id = UUID.randomUUID().toString(),
            name = uniqueName("Exportado"),
            mode = ControlMode.KEYBOARD,
            elements = listOf(
                ControlElement(
                    id = "e1",
                    type = ControlElementType.BUTTON,
                    shape = ControlElementShape.CIRCLE,
                    x = 0.5f,
                    y = 0.5f,
                    label = "W",
                    bindings = listOf(
                        ControlBinding(BindingTarget.KEYBOARD, 0x11, "W"),
                    ),
                ),
            ),
            cursorSpeed = 1.5f,
        )
        runBlocking { assertTrue(vm.importProfile(encodeControlProfile(original))) }
        val imported = awaitProfiles(vm) { list ->
            list.any { it.name == original.name }
        }.first { it.name == original.name }
        assertEquals(original.mode, imported.mode)
        assertEquals(original.elements, imported.elements)
        assertEquals(1.5f, imported.cursorSpeed, 0.001f)

        val json = vm.exportProfile(imported.id)
        assertNotNull(json)
        val decoded = decodeControlProfile(json)
        assertEquals(original.name, decoded?.name)
        assertEquals(original.elements, decoded?.elements)

        vm.deleteProfile(imported.id)
        awaitProfiles(vm) { list -> list.none { it.id == imported.id } }
    }

    @Test
    fun importOfInvalidJsonChangesNothing() {
        val vm = viewModel()
        val before = awaitProfiles(vm) { it.isNotEmpty() }
        runBlocking { assertTrue(!vm.importProfile("{ não é json")) }
        runBlocking { assertTrue(!vm.importProfile("")) }
        runBlocking { assertTrue(!vm.importProfile("""{"name": "sem id"}""")) }
        val after = awaitProfiles(vm) { it.size == before.size }
        assertEquals(before.map { it.id }, after.map { it.id })
    }

    @Test
    fun activePerGameWinsAndDeletingItFallsBackToDefault() {
        val vm = viewModel()
        val gameKey = "jogo-teste-${UUID.randomUUID()}"
        val name = uniqueName("Só deste jogo")
        vm.createProfile(name, ControlMode.GAMEPAD, null)
        val profile = awaitProfiles(vm) { list -> list.any { it.name == name } }
            .first { it.name == name }

        vm.setActiveProfile(profile.id, gameKey)
        assertEquals(profile.id, awaitActive(vm, gameKey, profile.id)?.id)
        // Sem jogo, o global continua sendo o padrão.
        assertEquals(
            DEFAULT_GAMEPAD_PROFILE_ID,
            awaitActive(vm, null, DEFAULT_GAMEPAD_PROFILE_ID)?.id,
        )

        vm.deleteProfile(profile.id)
        assertEquals(
            DEFAULT_GAMEPAD_PROFILE_ID,
            awaitActive(vm, gameKey, DEFAULT_GAMEPAD_PROFILE_ID)?.id,
        )
    }

    @Test
    fun activeGlobalAppliesWithoutAGame() {
        val vm = viewModel()
        val name = uniqueName("Global")
        vm.createProfile(name, ControlMode.GAMEPAD, null)
        val profile = awaitProfiles(vm) { list -> list.any { it.name == name } }
            .first { it.name == name }
        try {
            vm.setActiveProfile(profile.id, null)
            assertEquals(profile.id, awaitActive(vm, null, profile.id)?.id)
        } finally {
            vm.setActiveProfile(DEFAULT_GAMEPAD_PROFILE_ID, null)
            vm.deleteProfile(profile.id)
            awaitProfiles(vm) { list -> list.none { it.id == profile.id } }
        }
    }
}
