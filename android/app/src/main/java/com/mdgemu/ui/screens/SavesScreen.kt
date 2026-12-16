package com.mdgemu.ui.screens

import android.content.res.Configuration
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Save
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberTopAppBarState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ThemeMode
import com.mdgemu.ui.layout.MdgContentColumn
import com.mdgemu.ui.layout.MdgScreenScaffold
import com.mdgemu.ui.theme.MdgTheme
import com.mdgemu.R
import com.mdgemu.ui.components.EmptyState
import com.mdgemu.ui.theme.spacing

@Composable
fun SavesScreen(onBack: () -> Unit) {
    // Rodada 7 (C3-06): esqueleto da receita — barra pinned, conteúdo na
    // MdgContentColumn (largura máx. 840dp + ritmo de tokens).
    val scrollBehavior = TopAppBarDefaults.pinnedScrollBehavior(rememberTopAppBarState())

    MdgScreenScaffold(
        title = stringResource(R.string.saves_title),
        onBack = onBack,
        scrollBehavior = scrollBehavior,
    ) { inner ->
        MdgContentColumn(inner = inner, scrollBehavior = scrollBehavior) {
            EmptyState(
                icon = Icons.Filled.Save,
                title = stringResource(R.string.saves_unavailable_title),
                body = stringResource(R.string.saves_unavailable_body),
            )
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = MaterialTheme.shapes.extraLarge,
                color = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
            ) {
                Row(Modifier.padding(MaterialTheme.spacing.xl), verticalAlignment = Alignment.Top) {
                    Icon(Icons.Filled.Info, contentDescription = null)
                    Spacer(Modifier.width(MaterialTheme.spacing.lg))
                    Column {
                        Text(
                            text = stringResource(R.string.saves_why_title),
                            style = MaterialTheme.typography.titleSmall,
                        )
                        Text(
                            // C3-05 (rodada 7): texto longo de apoio em bodyMedium.
                            text = stringResource(R.string.saves_why_body),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }
        }
    }
}

@Preview(name = "Estados salvos — indisponível", widthDp = 390, heightDp = 844)
@Preview(name = "Dark", uiMode = Configuration.UI_MODE_NIGHT_YES, widthDp = 390, heightDp = 844)
@Composable
private fun SavesPreview() {
    MdgTheme(AppSettings(themeMode = ThemeMode.DARK, dynamicColor = false)) {
        Surface { SavesScreen(onBack = {}) }
    }
}
