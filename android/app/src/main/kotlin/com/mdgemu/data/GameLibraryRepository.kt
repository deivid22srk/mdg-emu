package com.mdgemu.data

import android.content.Context
import android.net.Uri
import com.mdgemu.GameEntry
import com.mdgemu.GameFolder
import com.mdgemu.GameScanner
import com.mdgemu.install.InstallableGame
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import java.io.IOException

/** Estado da biblioteca observável pela UI. */
sealed interface LibraryState {
    data object Idle : LibraryState
    data object Loading : LibraryState
    data class Ready(
        val games: List<GameEntry>,
        val installables: List<InstallableGame> = emptyList(),
    ) : LibraryState
    data class Empty(val folderLabel: String?) : LibraryState
    data class Error(val reason: LibraryError, val detail: String? = null) : LibraryState
}

enum class LibraryError {
    NO_FOLDER,
    PERMISSION_LOST,
    READ_FAILED,
    NATIVE_MISSING,
}

/**
 * Varre a pasta SAF fora da main thread. Não guarda os jogos no DataStore:
 * a pasta é a fonte da verdade; favoritos/recentes são chaves estáveis
 * (a pasta do jogo, [GameEntry.groupKey]).
 */
class GameLibraryRepository(private val context: Context) {

    private val _state = MutableStateFlow<LibraryState>(LibraryState.Idle)
    val state: StateFlow<LibraryState> = _state.asStateFlow()

    private var lastFolder: Uri? = null

    /**
     * Re-varre a biblioteca. [exeOverrides] (pasta do jogo → `.exe`
     * escolhido) é aplicado sobre o resultado do scanner: se o `.exe`
     * escolhido ainda existe no jogo, ele vira o selecionado.
     */
    suspend fun refresh(folder: Uri?, exeOverrides: Map<String, String> = emptyMap()) {
        val target = folder ?: lastFolder
        if (target == null) {
            _state.value = LibraryState.Error(LibraryError.NO_FOLDER)
            return
        }
        lastFolder = target
        _state.value = LibraryState.Loading
        _state.value = withContext(Dispatchers.IO) {
            try {
                val tree = GameFolder.fromTree(context, target)
                if (tree == null || !tree.canRead()) {
                    LibraryState.Error(LibraryError.PERMISSION_LOST)
                } else {
                    val result = GameScanner.scan(context, target)
                    val games = result.games.map { game ->
                        val selected = exeOverrides[game.groupKey]
                        if (selected != null && selected in game.allExecutables) {
                            game.withExecutable(selected)
                        } else {
                            game
                        }
                    }
                    if (games.isEmpty() && result.installables.isEmpty()) {
                        LibraryState.Empty(GameFolder.displayName(target))
                    } else {
                        // Só instaláveis (nenhum .exe ainda): também é Ready,
                        // para a seção "Para instalar" aparecer.
                        LibraryState.Ready(games, result.installables)
                    }
                }
            } catch (error: SecurityException) {
                LibraryState.Error(LibraryError.PERMISSION_LOST, error.message)
            } catch (error: IOException) {
                LibraryState.Error(LibraryError.READ_FAILED, error.message)
            } catch (error: Throwable) {
                LibraryState.Error(LibraryError.READ_FAILED, error.message)
            }
        }
    }

    fun reset() {
        _state.value = LibraryState.Idle
    }
}
