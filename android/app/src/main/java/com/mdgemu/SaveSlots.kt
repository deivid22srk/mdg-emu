package com.mdgemu

import android.content.Context
import java.io.File

/** Quantidade de slots de save state por jogo (como os 1..5 do PPSSPP). */
const val SAVE_SLOT_COUNT = 5

/** Informação de um slot de save state para a UI (drawer e tela de estados salvos). */
data class SaveSlotInfo(
    val slot: Int,
    val stateFile: File,
    val previewFile: File,
    val exists: Boolean,
    val savedAt: Long,
    val sizeBytes: Long,
)

/** Resultado estruturado de save/load vindo do núcleo (`nativeSaveStateResult`). */
data class NativeSaveResult(
    val seq: Long,
    val state: String,
    val op: String,
    val path: String,
    val detail: String,
) {
    val isOk: Boolean get() = state == "ok"
    val isTerminal: Boolean get() = state == "ok" || state == "error" || state == "cancelado"
}

/** Separa os campos enviados pelo JNI com US (`\u001f`). */
internal fun parseNativeSaveResult(raw: String): NativeSaveResult? {
    if (raw.isEmpty()) return null
    val parts = raw.split('\u001f')
    if (parts.size < 4) return null
    val seq = parts[0].toLongOrNull() ?: return null
    return NativeSaveResult(
        seq = seq,
        state = parts[1],
        op = parts[2],
        path = parts[3],
        detail = parts.getOrElse(4) { "" },
    )
}

/** Diretório onde os arquivos de save state ficam (`filesDir/saves`). */
fun savesDir(context: Context): File =
    File(context.filesDir, "saves").apply { mkdirs() }

/** Nome seguro do jogo para os arquivos (mesma regra do slot 1 antigo). */
private fun safeGameKey(game: GameEntry): String =
    game.key.replace(Regex("[^A-Za-z0-9._-]"), "_")

/** Arquivo `.mgst` de um slot (`<jogo>-slot<N>.mgst`). */
fun saveSlotStateFile(context: Context, game: GameEntry, slot: Int): File =
    File(savesDir(context), "${safeGameKey(game)}-slot$slot.mgst")

/** Miniatura PNG ao lado do `.mgst` (`<jogo>-slot<N>.png`). */
fun saveSlotPreviewFile(stateFile: File): File =
    File(stateFile.parentFile, "${stateFile.nameWithoutExtension}.png")

/** Lista os 5 slots do jogo, com existência, data e tamanho. */
fun readSaveSlots(context: Context, game: GameEntry): List<SaveSlotInfo> =
    (1..SAVE_SLOT_COUNT).map { slot ->
        val stateFile = saveSlotStateFile(context, game, slot)
        val previewFile = saveSlotPreviewFile(stateFile)
        val exists = stateFile.isFile
        SaveSlotInfo(
            slot = slot,
            stateFile = stateFile,
            previewFile = previewFile,
            exists = exists,
            savedAt = if (exists) stateFile.lastModified() else 0L,
            sizeBytes = if (exists) stateFile.length() else 0L,
        )
    }

/** Apaga o estado e a miniatura de um slot. */
fun deleteSaveSlot(context: Context, game: GameEntry, slot: Int) {
    val stateFile = saveSlotStateFile(context, game, slot)
    stateFile.delete()
    saveSlotPreviewFile(stateFile).delete()
}
