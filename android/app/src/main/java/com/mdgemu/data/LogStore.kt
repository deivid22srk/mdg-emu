package com.mdgemu.data

import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Log em memória da sessão, usado em "Sobre" e na exportação.
 *
 * Não substitui o logcat: é um diário legível das decisões do app (pasta
 * varrida, configuração aplicada ao JNI, início/fim de jogo, erros). É o que
 * dá evidência de que uma opção chegou ao núcleo.
 */
object LogStore {

    private const val MAX_LINES = 2000
    private val timeFormat = SimpleDateFormat("HH:mm:ss.SSS", Locale.US)
    private val _lines = MutableStateFlow<List<String>>(emptyList())
    val lines: StateFlow<List<String>> = _lines.asStateFlow()

    @Synchronized
    fun log(tag: String, message: String) {
        val line = "${timeFormat.format(Date())} [$tag] $message"
        _lines.value = (_lines.value + line).takeLast(MAX_LINES)
    }

    fun snapshot(): String = _lines.value.joinToString(separator = "\n")

    /**
     * Resumo p/ a tela Sobre: só o essencial — último present, onde
     * travou (BEGIN sem END), motivo de saída do guest e últimos
     * erros. O detalhe completo vai no arquivo exportado.
     */
    fun summary(): String {
        val all = _lines.value
        if (all.isEmpty()) return ""
        val out = mutableListOf<String>()
        all.lastOrNull { it.contains("present ok=") }?.let { out += it }
        // BEGIN de pipeline/present sem o END correspondente = travou
        // dentro da chamada do driver.
        val begins = all.filter {
            it.contains("pipeline_create BEGIN") || it.contains("queue_present BEGIN")
        }
        val ends = all.count {
            it.contains("pipeline_create END") || it.contains("queue_present END")
        }
        if (begins.size > ends) {
            out += "⚠ travado dentro de: ${begins.last()}"
        }
        all.lastOrNull { it.contains("guest_exit") }?.let { out += it }
        all.filter {
            it.contains("present_err") || it.contains("RECUSADO") ||
                it.contains("falhou") || it.contains("Err(")
        }.takeLast(3).forEach { if (it !in out) out += it }
        if (out.isEmpty()) out += all.takeLast(6)
        return out.joinToString("\n")
    }

    @Synchronized
    fun clear() {
        _lines.value = emptyList()
    }
}
