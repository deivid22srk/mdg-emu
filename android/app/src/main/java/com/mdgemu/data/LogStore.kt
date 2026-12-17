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

    private const val MAX_LINES = 400
    private val timeFormat = SimpleDateFormat("HH:mm:ss.SSS", Locale.US)
    private val _lines = MutableStateFlow<List<String>>(emptyList())
    val lines: StateFlow<List<String>> = _lines.asStateFlow()

    @Synchronized
    fun log(tag: String, message: String) {
        val line = "${timeFormat.format(Date())} [$tag] $message"
        _lines.value = (_lines.value + line).takeLast(MAX_LINES)
    }

    fun snapshot(): String = _lines.value.joinToString(separator = "\n")

    @Synchronized
    fun clear() {
        _lines.value = emptyList()
    }
}
