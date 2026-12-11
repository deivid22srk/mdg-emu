package com.mdgemu.rnbridge

import android.app.Activity
import com.mdgemu.AppViewModel
import com.mdgemu.data.LogStore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/**
 * Observa os fluxos/estados do [AppViewModel] e empurra snapshots JSON para
 * o JS (evento `mdgState`). Também reenvia em `emitNow()` após comandos.
 *
 * Observação de estados Compose (`mutableStateOf`) usa `snapshotFlow`,
 * que funciona fora da composição: o `GameSession.state`, `selectedGame`,
 * `installState`, `convertState` e `driverInstallError` continuam sendo os
 * mesmos objetos do app atual — nada foi duplicado ou movido.
 */
class MdgStateHub(
    private val scope: CoroutineScope,
    private val viewModel: AppViewModel,
) {

    /** Emitido a cada snapshot pronto; o módulo RN envia para o JS. */
    var onSnapshot: ((org.json.JSONObject) -> Unit)? = null

    private var activityProvider: (() -> Activity?) = { null }
    private val jobs = mutableListOf<Job>()

    fun attach(activityProvider: () -> Activity?) {
        this.activityProvider = activityProvider
        jobs.clear()

        // Fluxos reativos do ViewModel/Settings/Library (StateFlow).
        jobs += scope.launch {
            viewModel.settings.collect { emitNow() }
        }
        jobs += scope.launch {
            viewModel.library.collect { emitNow() }
        }
        jobs += scope.launch {
            LogStore.lines.collect { emitNow() }
        }

        // Estados Compose (mutableStateOf) observados fora da composição.
        jobs += scope.launch {
            androidx.compose.runtime.snapshotFlow { viewModel.gameSession.state }.collect { emitNow() }
        }
        jobs += scope.launch {
            androidx.compose.runtime.snapshotFlow { viewModel.selectedGame }.collect { emitNow() }
        }
        jobs += scope.launch {
            androidx.compose.runtime.snapshotFlow { viewModel.installState }.collect { emitNow() }
        }
        jobs += scope.launch {
            androidx.compose.runtime.snapshotFlow { viewModel.convertState }.collect { emitNow() }
        }
        jobs += scope.launch {
            androidx.compose.runtime.snapshotFlow { viewModel.driverInstallError }.collect { emitNow() }
        }
        jobs += scope.launch {
            androidx.compose.runtime.snapshotFlow { viewModel.convertCoverResizing }.collect { emitNow() }
        }
    }

    fun detach() {
        for (job in jobs) {
            job.cancel()
        }
        jobs.clear()
    }

    /** Constrói e emite um snapshot agora (main thread). */
    fun emitNow() {
        val emitter = onSnapshot ?: return
        val activity = activityProvider() ?: return
        // Flags que a RN precisa ler junto com o estado.
        MdgStateHolder.convertCoverResizing = viewModel.convertCoverResizing
        MdgStateHolder.gameHostVisible = gameHostVisible
        val json = MdgStateSerializer.buildSnapshot(activity, viewModel, gameHostVisible)
        emitter(json)
    }

    var gameHostVisible: Boolean
        get() = MdgStateHolder.gameHostVisible
        set(value) {
            MdgStateHolder.gameHostVisible = value
        }
}
