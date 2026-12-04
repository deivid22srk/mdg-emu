package com.mdgemu.ui

import android.content.Intent
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.platform.LocalContext
import com.mdgemu.data.LogStore

/**
 * Seletor de pasta SAF. Persiste a permissão de leitura/escrita para que a
 * biblioteca continue funcionando depois de reiniciar o app.
 *
 * Retorna uma função `(initialUri) -> Unit`; chame com a URI atual para abrir
 * o seletor já na pasta existente.
 */
@Composable
fun rememberFolderPicker(onPicked: (Uri) -> Unit): (Uri?) -> Unit {
    val context = LocalContext.current
    val currentCallback by rememberUpdatedState(onPicked)

    val launcher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocumentTree(),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or
            Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        try {
            context.contentResolver.takePersistableUriPermission(uri, flags)
        } catch (_: SecurityException) {
            try {
                context.contentResolver.takePersistableUriPermission(
                    uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION,
                )
            } catch (error: SecurityException) {
                LogStore.log("saf", "permissão persistente negada: ${error.message}")
            }
        }
        LogStore.log("saf", "pasta selecionada: ${uri.lastPathSegment}")
        currentCallback(uri)
    }

    return remember(launcher) {
        { initial: Uri? -> launcher.launch(initial) }
    }
}
