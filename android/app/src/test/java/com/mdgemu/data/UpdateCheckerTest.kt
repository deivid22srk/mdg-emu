package com.mdgemu.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UpdateCheckerTest {

    @Test
    fun `parseVersion aceita com e sem v`() {
        assertEquals(listOf(0, 0, 1), UpdateChecker.parseVersion("0.0.1"))
        assertEquals(listOf(1, 20, 3), UpdateChecker.parseVersion("v1.20.3"))
        assertNull(UpdateChecker.parseVersion("apk-latest"))
        assertNull(UpdateChecker.parseVersion("0.1"))
        assertNull(UpdateChecker.parseVersion(""))
    }

    @Test
    fun `compareVersions ordena por componente`() {
        assertTrue(UpdateChecker.compareVersions(listOf(0, 0, 2), listOf(0, 0, 1)) > 0)
        assertTrue(UpdateChecker.compareVersions(listOf(0, 1, 0), listOf(0, 0, 9)) > 0)
        assertTrue(UpdateChecker.compareVersions(listOf(1, 0, 0), listOf(0, 9, 9)) > 0)
        assertEquals(0, UpdateChecker.compareVersions(listOf(0, 0, 1), listOf(0, 0, 1)))
        assertTrue(UpdateChecker.compareVersions(listOf(0, 0, 1), listOf(0, 0, 2)) < 0)
    }

    private fun release(tag: String, draft: Boolean = false, apk: Boolean = true): String {
        val assets = if (apk) {
            """[{"name":"app-release.apk","browser_download_url":"https://example.com/$tag.apk"}]"""
        } else {
            "[]"
        }
        return """{"tag_name":"$tag","draft":$draft,"body":"notas $tag",""" +
            """"html_url":"https://example.com/$tag","assets":$assets}"""
    }

    @Test
    fun `pickUpdate ignora apk-latest e rascunhos`() {
        val json = "[${release("apk-latest")},${release("v9.9.9", draft = true)},${release("v0.0.2")}]"
        val update = UpdateChecker.pickUpdate(json, "0.0.1")
        assertEquals("0.0.2", update?.version)
        assertEquals("https://example.com/v0.0.2.apk", update?.downloadUrl)
        assertEquals("notas v0.0.2", update?.notes)
    }

    @Test
    fun `pickUpdate devolve null quando ja esta na mais nova`() {
        val json = "[${release("v0.0.1")},${release("apk-latest")}]"
        assertNull(UpdateChecker.pickUpdate(json, "0.0.1"))
        assertNull(UpdateChecker.pickUpdate(json, "0.0.2"))
        assertNull(UpdateChecker.pickUpdate("[]", "0.0.1"))
        assertNull(UpdateChecker.pickUpdate("nao e json", "0.0.1"))
    }

    @Test
    fun `pickUpdate escolhe a maior versao e cai para a pagina sem apk`() {
        val json = "[${release("v0.0.2")},${release("v0.1.0", apk = false)},${release("v0.0.10")}]"
        val update = UpdateChecker.pickUpdate(json, "0.0.1")
        assertEquals("0.1.0", update?.version)
        assertEquals("https://example.com/v0.1.0", update?.downloadUrl)
    }
}
