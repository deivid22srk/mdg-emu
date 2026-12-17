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
import androidx.compose.material.icons.filled.ArrowBack
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Save
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ThemeMode
import com.mdgemu.ui.theme.MdgTheme
import com.mdgemu.R
import com.mdgemu.ui.components.EmptyState
import com.mdgemu.ui.theme.spacing

@Composable
fun SavesScreen(onBack: () -> Unit) {
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.saves_title), modifier = Modifier.semantics { heading() }) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.Filled.ArrowBack, contentDescription = stringResource(R.string.action_back))
                    }
                },
            )
        },
    ) { inner ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(inner)
                .verticalScroll(rememberScrollState())
                .padding(MaterialTheme.spacing.xl),
        ) {
            val context = LocalContext.current
            val saves = remember {
                File(context.filesDir, "saves")
                    .listFiles { f -> f.isFile && f.name.endsWith(".mgst") }
                    ?.sortedByDescending { it.lastModified() }
                    ?: emptyList()
            }
            if (saves.isEmpty()) {
                EmptyState(
                    icon = Icons.Filled.Save,
                    title = stringResource(R.string.saves_empty_title),
                    body = stringResource(R.string.saves_empty_body),
                )
            } else {
                val dateFormat = remember {
                    SimpleDateFormat("dd/MM/yyyy HH:mm", Locale.getDefault())
                }
                saves.forEach { file ->
                    Surface(
                        modifier = Modifier.fillMaxWidth(),
                        shape = MaterialTheme.shapes.extraLarge,
                        color = MaterialTheme.colorScheme.surfaceContainer,
                    ) {
                        Row(
                            Modifier.padding(MaterialTheme.spacing.xl),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(Icons.Filled.Save, contentDescription = null)
                            Spacer(Modifier.width(MaterialTheme.spacing.lg))
                            Column {
                                Text(
                                    text = file.name,
                                    style = MaterialTheme.typography.titleSmall,
                                )
                                Text(
                                    text = "${file.length() / 1024} KB • " +
                                        dateFormat.format(Date(file.lastModified())),
                                    style = MaterialTheme.typography.bodySmall,
                                )
                            }
                        }
                    }
                    Spacer(Modifier.height(MaterialTheme.spacing.md))
                }
            }
            Spacer(Modifier.height(MaterialTheme.spacing.lg))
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
                            text = stringResource(R.string.saves_why_body),
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                }
            }
            Spacer(Modifier.height(MaterialTheme.spacing.sectionLg))
        }
    }
}

@Preview(name = "Estados salvos", widthDp = 390, heightDp = 844)
@Preview(name = "Dark", uiMode = Configuration.UI_MODE_NIGHT_YES, widthDp = 390, heightDp = 844)
@Composable
private fun SavesPreview() {
    MdgTheme(AppSettings(themeMode = ThemeMode.DARK, dynamicColor = false)) {
        Surface { SavesScreen(onBack = {}) }
    }
}
