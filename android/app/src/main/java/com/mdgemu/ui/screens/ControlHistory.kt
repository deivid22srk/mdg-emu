package com.mdgemu.ui.screens

import com.mdgemu.data.ControlProfile

/**
 * Pilha de desfazer/refazer do editor (E-03). Grava o estado ANTES de cada
 * mutação; undo/redo devolvem o perfil. Limite padrão 50 passos (critério
 * ≥20). Estrutura de dados pura — testável em JVM.
 */
class ControlHistory(private val limit: Int = 50) {
    private val undoStack = ArrayDeque<ControlProfile>()
    private val redoStack = ArrayDeque<ControlProfile>()

    val canUndo: Boolean get() = undoStack.isNotEmpty()
    val canRedo: Boolean get() = redoStack.isNotEmpty()

    /** Chamar ANTES de aplicar uma mutação; guarda o estado atual. */
    fun record(current: ControlProfile) {
        undoStack.addLast(current)
        while (undoStack.size > limit) undoStack.removeFirst()
        redoStack.clear()
    }

    /** Devolve o estado anterior (ou null se não há). */
    fun undo(current: ControlProfile): ControlProfile? {
        val prev = undoStack.removeLastOrNull() ?: return null
        redoStack.addLast(current)
        return prev
    }

    /** Devolve o estado desfeito (ou null). */
    fun redo(current: ControlProfile): ControlProfile? {
        val next = redoStack.removeLastOrNull() ?: return null
        undoStack.addLast(current)
        return next
    }
}
