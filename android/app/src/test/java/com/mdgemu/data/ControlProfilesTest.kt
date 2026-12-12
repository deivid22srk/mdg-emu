package com.mdgemu.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Operações puras dos perfis de controles (frente 2): duplicar, renomear,
 * apagar, importar e resolver o ativo. Não tocam em DataStore nem em
 * org.json — rodam na JVM, sem emulador. O ir-e-voltar do JSON
 * (encode/decode) é coberto pelo teste de instrumento, porque org.json é
 * stub na JVM.
 */
class ControlProfilesTest {

    private fun gamepadProfile(id: String, name: String) = ControlProfile(
        id = id,
        name = name,
        mode = ControlMode.GAMEPAD,
        elements = listOf(
            ControlElement(
                id = "e1",
                type = ControlElementType.BUTTON,
                label = "A",
                bindings = listOf(
                    ControlBinding(BindingTarget.GAMEPAD_BUTTON, 0, "A"),
                ),
            ),
        ),
    )

    private val default = defaultControlProfile(ControlMode.GAMEPAD)
    private val base = listOf(default, gamepadProfile("p1", "Antz"))

    @Test
    fun `default profile is always present with the built-in id`() {
        assertEquals(DEFAULT_PROFILE_ID, default.id)
        assertEquals("Padrão", default.name)
        assertEquals(ControlMode.GAMEPAD, default.mode)
        assertTrue(default.elements.isEmpty())
    }

    @Test
    fun `duplicate keeps the elements and gets a new id and copy name`() {
        val updated = duplicateProfileIn(base, "p1")
        assertNotNull(updated)
        assertEquals(3, updated!!.size)
        val copy = updated.last()
        assertNotEquals("p1", copy.id)
        assertEquals("Antz (cópia)", copy.name)
        assertEquals(ControlMode.GAMEPAD, copy.mode)
        assertEquals(base[1].elements, copy.elements)
        // O original não muda.
        assertEquals("Antz", updated[1].name)
    }

    @Test
    fun `duplicate of an unknown id returns null`() {
        assertNull(duplicateProfileIn(base, "não-existe"))
    }

    @Test
    fun `duplicating twice never repeats a name`() {
        val once = duplicateProfileIn(base, "p1")!!
        val twice = duplicateProfileIn(once, "p1")!!
        val names = twice.map { it.name }
        assertEquals(names.size, names.toSet().size)
        assertTrue(names.contains("Antz (cópia)"))
        assertTrue(names.any { it.startsWith("Antz (cópia) (cópia") })
    }

    @Test
    fun `rename changes only the name`() {
        val updated = renameProfileIn(base, "p1", "  Antz — corrida  ")
        assertEquals("Antz — corrida", updated[1].name)
        assertEquals(base[1].elements, updated[1].elements)
    }

    @Test
    fun `blank rename is a no-op`() {
        assertEquals(base, renameProfileIn(base, "p1", "   "))
    }

    @Test
    fun `delete removes the profile`() {
        val updated = deleteProfileIn(base, "p1")
        assertEquals(listOf(default), updated)
    }

    @Test
    fun `delete never removes the default profile`() {
        assertEquals(base, deleteProfileIn(base, DEFAULT_PROFILE_ID))
    }

    @Test
    fun `delete of an unknown id is a no-op`() {
        assertEquals(base, deleteProfileIn(base, "não-existe"))
    }

    @Test
    fun `import with a colliding id gets a new id and a deduped name`() {
        val clash = gamepadProfile("p1", "Antz")
        val updated = importProfileInto(base, clash)
        assertEquals(3, updated.size)
        val imported = updated.last()
        assertNotEquals("p1", imported.id)
        assertEquals("Antz (cópia)", imported.name)
        assertEquals(base[1].elements, imported.elements)
    }

    @Test
    fun `import keeps a free id and name untouched`() {
        val fresh = gamepadProfile("p2", "Batman")
        val updated = importProfileInto(base, fresh)
        assertEquals(fresh, updated.last())
    }

    @Test
    fun `import of the default id becomes a normal profile`() {
        val imported = importProfileInto(base, defaultControlProfile(ControlMode.KEYBOARD))
        val last = imported.last()
        assertNotEquals(DEFAULT_PROFILE_ID, last.id)
        assertEquals(ControlMode.KEYBOARD, last.mode)
    }

    @Test
    fun `dropping active references clears both maps for that id`() {
        val (byMode, byGame) = dropActiveProfileReferences(
            mapOf("gamepad" to "p1", "keyboard" to "p2"),
            mapOf("jogo-a" to "p1", "jogo-b" to "p2"),
            "p1",
        )
        assertEquals(mapOf("keyboard" to "p2"), byMode)
        assertEquals(mapOf("jogo-b" to "p2"), byGame)
    }

    @Test
    fun `resolve prefers the per-game profile`() {
        val active = resolveActiveProfile(
            profiles = base,
            activeByMode = mapOf("gamepad" to DEFAULT_PROFILE_ID),
            activeByGame = mapOf("jogo-a" to "p1"),
            gameKey = "jogo-a",
            mode = ControlMode.GAMEPAD,
        )
        assertEquals("p1", active?.id)
    }

    @Test
    fun `resolve falls back to the global profile of the mode`() {
        val active = resolveActiveProfile(
            profiles = base,
            activeByMode = mapOf("gamepad" to "p1"),
            activeByGame = emptyMap(),
            gameKey = "jogo-a",
            mode = ControlMode.GAMEPAD,
        )
        assertEquals("p1", active?.id)
    }

    @Test
    fun `resolve falls back to the default when nothing is chosen`() {
        val active = resolveActiveProfile(
            profiles = base,
            activeByMode = emptyMap(),
            activeByGame = emptyMap(),
            gameKey = "jogo-a",
            mode = ControlMode.GAMEPAD,
        )
        assertEquals(DEFAULT_PROFILE_ID, active?.id)
    }

    @Test
    fun `resolve ignores active ids that no longer exist`() {
        val active = resolveActiveProfile(
            profiles = base,
            activeByMode = mapOf("gamepad" to "apagado"),
            activeByGame = mapOf("jogo-a" to "apagado"),
            gameKey = "jogo-a",
            mode = ControlMode.GAMEPAD,
        )
        assertEquals(DEFAULT_PROFILE_ID, active?.id)
    }

    @Test
    fun `resolve without a game uses the global profile`() {
        val active = resolveActiveProfile(
            profiles = base,
            activeByMode = mapOf("gamepad" to "p1"),
            activeByGame = mapOf("jogo-a" to DEFAULT_PROFILE_ID),
            gameKey = null,
            mode = ControlMode.GAMEPAD,
        )
        assertEquals("p1", active?.id)
    }

    @Test
    fun `resolve returns null only for an empty list`() {
        assertNull(
            resolveActiveProfile(
                profiles = emptyList(),
                activeByMode = emptyMap(),
                activeByGame = emptyMap(),
                gameKey = null,
                mode = ControlMode.GAMEPAD,
            ),
        )
    }

    @Test
    fun `unique name keeps a free name and dedupes the rest`() {
        assertEquals("Novo", uniqueProfileName(base, "Novo"))
        assertEquals("Antz (cópia)", uniqueProfileName(base, "Antz"))
        assertEquals(
            "Antz (cópia 2)",
            uniqueProfileName(base + gamepadProfile("p2", "Antz (cópia)"), "Antz"),
        )
    }
}
