package com.mdgemu.data

import com.mdgemu.EmuInput
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ControlProfilesTest {

    private fun fullProfile(): ControlProfile = ControlProfile(
        id = "p1",
        name = "Completo",
        mode = ControlMode.GAMEPAD,
        cursorSpeed = 1.5f,
        elements = listOf(
            ControlElement(
                id = "btn-a",
                type = ControlElementType.BUTTON,
                shape = ControlElementShape.CIRCLE,
                x = 0.87f,
                y = 0.78f,
                scale = 1.25f,
                opacity = 0.8f,
                bindings = listOf(
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.BUTTON_A, "A"),
                ),
                label = "A",
            ),
            ControlElement(
                id = "dpad",
                type = ControlElementType.D_PAD,
                shape = ControlElementShape.CIRCLE,
                x = 0.13f,
                y = 0.78f,
                scale = 3f,
                bindings = listOf(
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.DPAD_UP, "↑"),
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.DPAD_DOWN, "↓"),
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.DPAD_LEFT, "←"),
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.DPAD_RIGHT, "→"),
                ),
                label = "D-pad",
            ),
            ControlElement(
                id = "stick",
                type = ControlElementType.STICK,
                shape = ControlElementShape.CIRCLE,
                x = 0.24f,
                y = 0.52f,
                scale = 2.16f,
                bindings = listOf(
                    ControlBinding(BindingTarget.GAMEPAD, EmuInput.STICK_LEFT, "L"),
                ),
                label = "Analógico esquerdo",
            ),
            ControlElement(
                id = "key-w",
                type = ControlElementType.BUTTON,
                shape = ControlElementShape.ROUND_RECT,
                x = 0.5f,
                y = 0.25f,
                bindings = listOf(
                    ControlBinding(BindingTarget.KEYBOARD, Dik.W, "W"),
                ),
                label = "W",
                toggle = true,
                visible = false,
            ),
        ),
    )

    @Test
    fun `round-trip preserva todos os tipos de elemento`() {
        val original = fullProfile()
        val decoded = decodeControlProfile(encodeControlProfile(original))
        assertEquals(original, decoded)
    }

    @Test
    fun `round-trip de lista de perfis`() {
        val original = listOf(fullProfile(), defaultKeyboardProfile())
        assertEquals(original, decodeControlProfiles(encodeControlProfiles(original)))
    }

    @Test
    fun `migracao do teclado preserva cada botao do padrao`() {
        val buttons = defaultKeyboardLayout()
        assertEquals(20, buttons.size)
        val profile = migrateKeyboardLayout(KeyboardLayout())
        assertEquals(ControlMode.KEYBOARD, profile.mode)
        assertEquals(buttons.size, profile.elements.size)
        buttons.zip(profile.elements).forEach { (button, element) ->
            assertEquals(button.id, element.id)
            assertEquals(ControlElementType.BUTTON, element.type)
            assertEquals(button.x, element.x, 0.0001f)
            assertEquals(button.y, element.y, 0.0001f)
            assertEquals(button.size, element.scale, 0.0001f)
            assertEquals(button.label, element.label)
            assertEquals(1, element.bindings.size)
            assertEquals(BindingTarget.KEYBOARD, element.bindings[0].target)
            assertEquals(button.code, element.bindings[0].code)
            assertEquals(button.label, element.bindings[0].label)
            assertTrue(element.visible)
        }
        // O padrão como perfil tem o mesmo conteúdo do default.
        assertEquals(profile.elements, defaultKeyboardProfile().elements)
    }

    @Test
    fun `migracao do gamepad padrao tem os 6 clusters`() {
        val profile = migrateGamepadLayout(GamepadLayout())
        assertEquals(ControlMode.GAMEPAD, profile.mode)
        // 1 D-pad + 4 face + 2 sticks + 2 ombros + 2 sistema.
        assertEquals(11, profile.elements.size)
        val byId = profile.elements.associateBy { it.id }
        val dpad = byId.getValue("cluster-dpad")
        assertEquals(ControlElementType.D_PAD, dpad.type)
        assertEquals(0.13f, dpad.x, 0.0001f)
        assertEquals(0.78f, dpad.y, 0.0001f)
        assertEquals(3f, dpad.scale, 0.0001f)
        assertEquals(
            listOf(EmuInput.DPAD_UP, EmuInput.DPAD_DOWN, EmuInput.DPAD_LEFT, EmuInput.DPAD_RIGHT),
            dpad.bindings.map { it.code },
        )
        assertEquals(ControlElementType.STICK, byId.getValue("stick-left").type)
        assertEquals(ControlElementType.STICK, byId.getValue("stick-right").type)
        assertEquals(EmuInput.STICK_LEFT, byId.getValue("stick-left").bindings[0].code)
        assertEquals(EmuInput.STICK_RIGHT, byId.getValue("stick-right").bindings[0].code)
        assertEquals(EmuInput.BUTTON_A, byId.getValue("pad-a").bindings[0].code)
        assertEquals(EmuInput.SHOULDER_L, byId.getValue("pad-l").bindings[0].code)
        assertEquals(EmuInput.START, byId.getValue("pad-start").bindings[0].code)
        assertEquals(EmuInput.SELECT, byId.getValue("pad-select").bindings[0].code)
        assertTrue(profile.elements.all { it.visible })
        assertEquals(profile.elements, defaultGamepadProfile().elements)
    }

    @Test
    fun `migracao do gamepad preserva hidden e offsets`() {
        val layout = GamepadLayout(
            hiddenClusters = setOf(GamepadCluster.FACE, GamepadCluster.STICK_LEFT),
            offsets = mapOf(
                GamepadCluster.DPAD to ClusterOffset(0.05f, -0.03f),
                GamepadCluster.SYSTEM to ClusterOffset(-0.02f, 0.01f),
            ),
        )
        val byId = migrateGamepadLayout(layout).elements.associateBy { it.id }
        assertEquals(0.18f, byId.getValue("cluster-dpad").x, 0.0001f)
        assertEquals(0.75f, byId.getValue("cluster-dpad").y, 0.0001f)
        assertEquals(0.43f, byId.getValue("pad-select").x, 0.0001f)
        assertEquals(0.93f, byId.getValue("pad-select").y, 0.0001f)
        assertFalse(byId.getValue("pad-a").visible)
        assertFalse(byId.getValue("pad-b").visible)
        assertFalse(byId.getValue("stick-left").visible)
        assertTrue(byId.getValue("stick-right").visible)
        assertTrue(byId.getValue("cluster-dpad").visible)
    }

    @Test
    fun `migracao do gamepad preserva extras posicionaveis`() {
        val extra = ControlButton(
            id = "extra-1",
            kind = ButtonKind.GAMEPAD,
            code = EmuInput.BUTTON_A,
            label = "A",
            x = 0.5f,
            y = 0.5f,
            size = 1.5f,
        )
        val layout = GamepadLayout(extras = listOf(extra))
        val element = migrateGamepadLayout(layout).elements.single { it.id == "extra-1" }
        assertEquals(0.5f, element.x, 0.0001f)
        assertEquals(0.5f, element.y, 0.0001f)
        assertEquals(1.5f, element.scale, 0.0001f)
        assertEquals(BindingTarget.GAMEPAD, element.bindings[0].target)
        assertEquals(EmuInput.BUTTON_A, element.bindings[0].code)
    }

    @Test
    fun `decode tolerante nao crasha`() {
        assertNull(decodeControlProfile(null))
        assertNull(decodeControlProfile(""))
        assertNull(decodeControlProfile("   "))
        assertNull(decodeControlProfile("{not json"))
        assertNull(decodeControlProfile("[]"))
        assertNull(decodeControlProfile("""{"name":"sem id"}"""))
        assertNull(decodeControlProfile("""{"id":""}"""))

        // JSON incompleto: volta com padrões, sem crash.
        val partial = decodeControlProfile("""{"id":"p","elements":[{"id":"e1"}]}""")
        assertNotNull(partial)
        assertEquals("p", partial!!.id)
        assertEquals(ControlMode.GAMEPAD, partial.mode)
        assertEquals(1, partial.elements.size)
        assertEquals(ControlElementType.BUTTON, partial.elements[0].type)
        assertEquals(0.5f, partial.elements[0].x, 0.0001f)
        assertEquals(0.5f, partial.elements[0].y, 0.0001f)
        assertTrue(partial.elements[0].bindings.isEmpty())

        // Valores desconhecidos caem nos padrões.
        val unknown = decodeControlProfile(
            """{"id":"p","mode":"novo_modo","elements":[
                {"id":"e1","t":"novo_tipo","s":"novo_shape",
                 "b":[{"t":"novo_alvo","c":7,"l":"X"}]}]}""",
        )
        assertNotNull(unknown)
        assertEquals(ControlMode.GAMEPAD, unknown!!.mode)
        assertEquals(ControlElementType.BUTTON, unknown.elements[0].type)
        assertEquals(ControlElementShape.CIRCLE, unknown.elements[0].shape)
        assertEquals(BindingTarget.KEYBOARD, unknown.elements[0].bindings[0].target)
        assertEquals(7, unknown.elements[0].bindings[0].code)

        assertEquals(emptyList<ControlProfile>(), decodeControlProfiles(null))
        assertEquals(emptyList<ControlProfile>(), decodeControlProfiles("{lixo"))
        assertEquals(emptyList<ControlProfile>(), decodeControlProfiles("[]"))
    }

    @Test
    fun `resolveActiveProfile por jogo vence global e global vence padrao`() {
        val keyboard = defaultKeyboardProfile()
        val customKeyboard = keyboard.copy(id = "custom-kbd", name = "Meu teclado")
        val gameKeyboard = keyboard.copy(id = "game-kbd", name = "Teclado do jogo")
        val profiles = listOf(keyboard, customKeyboard, gameKeyboard)
        val activeByMode = mapOf(ControlMode.KEYBOARD to "custom-kbd")
        val perGame = mapOf("Jogo X" to "game-kbd")

        assertEquals(
            "game-kbd",
            resolveActiveProfile(
                profiles, activeByMode, perGame, ControlMode.KEYBOARD, "Jogo X",
            ).id,
        )
        // Jogo sem perfil usa o global.
        assertEquals(
            "custom-kbd",
            resolveActiveProfile(
                profiles, activeByMode, perGame, ControlMode.KEYBOARD, "Outro Jogo",
            ).id,
        )
        assertEquals(
            "custom-kbd",
            resolveActiveProfile(
                profiles, activeByMode, perGame, ControlMode.KEYBOARD, null,
            ).id,
        )
        // Id desconhecido (global ou por jogo) cai no padrão do modo.
        assertEquals(
            DEFAULT_KEYBOARD_PROFILE_ID,
            resolveActiveProfile(
                profiles, mapOf(ControlMode.KEYBOARD to "inexistente"),
                emptyMap(), ControlMode.KEYBOARD, null,
            ).id,
        )
        assertEquals(
            DEFAULT_KEYBOARD_PROFILE_ID,
            resolveActiveProfile(
                profiles, activeByMode, mapOf("Jogo X" to "inexistente"),
                ControlMode.KEYBOARD, "Jogo X",
            ).id,
        )
        // Perfil de outro modo não serve para este modo.
        assertEquals(
            DEFAULT_GAMEPAD_PROFILE_ID,
            resolveActiveProfile(
                profiles, mapOf(ControlMode.GAMEPAD to "custom-kbd"),
                emptyMap(), ControlMode.GAMEPAD, null,
            ).id,
        )
    }

    @Test
    fun `migrateLayoutsToProfiles sem layout editado so cria os padroes`() {
        val migrated = migrateLayoutsToProfiles(null, null, emptyMap())
        assertEquals(2, migrated.profiles.size)
        assertEquals(DEFAULT_KEYBOARD_PROFILE_ID, migrated.profiles[0].id)
        assertEquals(DEFAULT_GAMEPAD_PROFILE_ID, migrated.profiles[1].id)
        assertEquals(
            DEFAULT_KEYBOARD_PROFILE_ID,
            migrated.activeByMode[ControlMode.KEYBOARD],
        )
        assertEquals(
            DEFAULT_GAMEPAD_PROFILE_ID,
            migrated.activeByMode[ControlMode.GAMEPAD],
        )
        assertTrue(migrated.perGame.isEmpty())
    }

    @Test
    fun `migrateLayoutsToProfiles preserva layouts editados global e por jogo`() {
        val customKeyboard = KeyboardLayout(
            buttons = listOf(
                ControlButton("k1", ButtonKind.KEY, Dik.W, "W", 0.2f, 0.3f),
            ),
        )
        val gamePad = GamepadLayout(
            hiddenClusters = setOf(GamepadCluster.FACE),
        )
        val migrated = migrateLayoutsToProfiles(
            globalKeyboard = customKeyboard,
            globalGamepad = null,
            gameOverrides = mapOf(
                "Jogo X" to GameOverrides(gamepadLayout = gamePad),
            ),
        )
        val byId = migrated.profiles.associateBy { it.id }
        assertEquals("migrated-keyboard", migrated.activeByMode[ControlMode.KEYBOARD])
        val globalKbd = byId.getValue("migrated-keyboard")
        assertEquals(1, globalKbd.elements.size)
        assertEquals("k1", globalKbd.elements[0].id)
        assertEquals(Dik.W, globalKbd.elements[0].bindings[0].code)

        val gameProfileId = migrated.perGame.getValue("Jogo X")
        assertTrue(gameProfileId.startsWith("migrated-pad-"))
        val gameProfile = byId.getValue(gameProfileId)
        assertFalse(gameProfile.elements.single { it.id == "pad-a" }.visible)
        assertTrue(gameProfile.elements.single { it.id == "cluster-dpad" }.visible)
    }

    @Test
    fun `migrateLayoutsToProfiles com layouts dos dois modos escolhe o do modo efetivo`() {
        val gameKbd = KeyboardLayout(
            buttons = listOf(
                ControlButton("k1", ButtonKind.KEY, Dik.W, "W", 0.2f, 0.3f),
            ),
        )
        val gamePad = GamepadLayout(hiddenClusters = setOf(GamepadCluster.FACE))
        val migrated = migrateLayoutsToProfiles(
            globalKeyboard = null,
            globalGamepad = null,
            gameOverrides = mapOf(
                "Jogo X" to GameOverrides(
                    keyboardLayout = gameKbd,
                    gamepadLayout = gamePad,
                    controlMode = ControlMode.KEYBOARD,
                ),
            ),
        )
        // Os dois perfis existem; o ativo por jogo é o do modo efetivo.
        val perGameId = migrated.perGame.getValue("Jogo X")
        assertTrue(perGameId.startsWith("migrated-kbd-"))
        assertEquals(4, migrated.profiles.size)
    }

    @Test
    fun `AppSettings activeControlProfile resolve por jogo e global`() {
        val keyboard = defaultKeyboardProfile()
        val custom = keyboard.copy(id = "custom-kbd", name = "Meu teclado")
        val settings = AppSettings(
            controlProfiles = listOf(keyboard, custom),
            activeControlProfileByMode = mapOf(ControlMode.KEYBOARD to "custom-kbd"),
            controlProfileByGame = mapOf("Jogo X" to "custom-kbd"),
        )
        assertEquals(
            "custom-kbd",
            settings.activeControlProfile(ControlMode.KEYBOARD, "Jogo X").id,
        )
        assertEquals(
            "custom-kbd",
            settings.activeControlProfile(ControlMode.KEYBOARD, "Outro Jogo").id,
        )
        // Sem perfis salvos, o efetivo é o padrão do modo.
        val empty = AppSettings()
        assertEquals(
            DEFAULT_GAMEPAD_PROFILE_ID,
            empty.effectiveFor("Jogo X").controlProfile.id,
        )
        assertEquals(
            DEFAULT_KEYBOARD_PROFILE_ID,
            empty.copy(controlMode = ControlMode.KEYBOARD)
                .effectiveFor(null).controlProfile.id,
        )
    }
}
