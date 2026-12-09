package com.mdgemu.ui.screens

import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.compose.material3.ButtonGroup
import androidx.compose.material3.ButtonGroupDefaults
import com.mdgemu.AppViewModel
import com.mdgemu.GameFolder
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ThemeMode
import com.mdgemu.ui.components.AppLogo
import com.mdgemu.ui.theme.spacing
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.theme.MdgTheme
import com.mdgemu.ui.rememberFolderPicker
import kotlinx.coroutines.launch

private const val PAGE_WELCOME = 0
private const val PAGE_FOLDER = 1
private const val PAGE_THEME = 2

@Composable
fun OnboardingScreen(
    settings: AppSettings,
    viewModel: AppViewModel,
    onFinished: () -> Unit,
) {
    val pagerState = rememberPagerState(pageCount = { 3 })
    val scope = rememberCoroutineScope()
    val pickFolder = rememberFolderPicker { uri ->
        viewModel.onFolderChosen(uri)
    }

    Scaffold { inner ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(inner)
                .padding(horizontal = MaterialTheme.spacing.xxl),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(top = MaterialTheme.spacing.sm),
                horizontalArrangement = Arrangement.End,
            ) {
                TextButton(onClick = onFinished) {
                    Text(stringResource(R.string.action_skip))
                }
            }

            HorizontalPager(
                state = pagerState,
                modifier = Modifier.weight(1f),
            ) { page ->
                when (page) {
                    PAGE_WELCOME -> WelcomePage()
                    PAGE_FOLDER -> FolderPage(folderUri = settings.gameFolderUri)
                    PAGE_THEME -> ThemePage(
                        settings = settings,
                        onTheme = viewModel::setThemeMode,
                        onDynamicColor = viewModel::setDynamicColor,
                    )
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth().padding(vertical = MaterialTheme.spacing.lg),
                horizontalArrangement = Arrangement.Center,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                repeat(3) { index ->
                    Box(
                        modifier = Modifier
                            .padding(horizontal = MaterialTheme.spacing.xs)
                            // Pontos do indicador de pagina (dimensao de componente, nao espacamento; sem token no tema).
                            .size(if (index == pagerState.currentPage) 10.dp else 7.dp)
                            .background(
                                color = if (index == pagerState.currentPage) {
                                    MaterialTheme.colorScheme.primary
                                } else {
                                    MaterialTheme.colorScheme.outlineVariant
                                },
                                shape = CircleShape,
                            ),
                    )
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth().padding(bottom = MaterialTheme.spacing.xxl),
                horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
            ) {
                if (pagerState.currentPage > 0) {
                    FilledTonalButton(
                        onClick = {
                            scope.launch {
                                pagerState.animateScrollToPage(pagerState.currentPage - 1)
                            }
                        },
                        modifier = Modifier.weight(1f).height(56.dp), // Altura do botao (56dp: dimensao de componente, nao espacamento).
                    ) {
                        Text(stringResource(R.string.action_back))
                    }
                }
                Button(
                    onClick = {
                        when (pagerState.currentPage) {
                            PAGE_FOLDER -> {
                                if (settings.gameFolderUri == null) {
                                    pickFolder(null)
                                } else {
                                    scope.launch { pagerState.animateScrollToPage(PAGE_THEME) }
                                }
                            }
                            PAGE_THEME -> onFinished()
                            else -> {
                                scope.launch { pagerState.animateScrollToPage(PAGE_FOLDER) }
                            }
                        }
                    },
                    modifier = Modifier.weight(1f).height(56.dp), // Altura do botao (56dp: dimensao de componente, nao espacamento).
                    colors = ButtonDefaults.buttonColors(
                        containerColor = MaterialTheme.colorScheme.primary,
                    ),
                ) {
                    Text(
                        when (pagerState.currentPage) {
                            PAGE_FOLDER -> if (settings.gameFolderUri == null) {
                                stringResource(R.string.action_choose_folder)
                            } else {
                                stringResource(R.string.action_continue)
                            }
                            PAGE_THEME -> stringResource(R.string.onboarding_finish)
                            else -> stringResource(R.string.action_continue)
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun WelcomePage() {
    Column(
        modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(MaterialTheme.spacing.xxxl))
        AppLogo(contentDescription = stringResource(R.string.app_name))
        Spacer(Modifier.height(MaterialTheme.spacing.xxxl))
        Text(
            text = stringResource(R.string.onboarding_welcome_title),
            style = MaterialTheme.typography.displaySmall,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(MaterialTheme.spacing.lg))
        Text(
            text = stringResource(R.string.onboarding_welcome_body),
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(MaterialTheme.spacing.xxxl))
        OnboardingFeature(
            title = stringResource(R.string.onboarding_feature_library),
            body = stringResource(R.string.onboarding_feature_library_body),
        )
        OnboardingFeature(
            title = stringResource(R.string.onboarding_feature_expressive),
            body = stringResource(R.string.onboarding_feature_expressive_body),
        )
        OnboardingFeature(
            title = stringResource(R.string.onboarding_feature_real),
            body = stringResource(R.string.onboarding_feature_real_body),
        )
    }
}

@Composable
private fun OnboardingFeature(title: String, body: String) {
    Surface(
        modifier = Modifier.fillMaxWidth().padding(vertical = MaterialTheme.spacing.sm),
        shape = MaterialTheme.shapes.large,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
    ) {
        Column(Modifier.padding(MaterialTheme.spacing.xl)) {
            Text(text = title, style = MaterialTheme.typography.titleMedium)
            Spacer(Modifier.height(MaterialTheme.spacing.xs))
            Text(
                text = body,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun FolderPage(folderUri: String?) {
    val label = folderUri?.let { GameFolder.displayName(Uri.parse(it)) }
    Column(
        modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(MaterialTheme.spacing.xxxl))
        Text(
            text = stringResource(R.string.onboarding_folder_title),
            style = MaterialTheme.typography.displaySmall,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(MaterialTheme.spacing.md))
        Text(
            text = stringResource(R.string.onboarding_folder_body),
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(MaterialTheme.spacing.xxxl))
        Surface(
            modifier = Modifier.fillMaxWidth(),
            shape = MaterialTheme.shapes.extraLarge,
            color = MaterialTheme.colorScheme.surfaceContainerLow,
        ) {
            Column(Modifier.padding(MaterialTheme.spacing.xl)) {
                Text(
                    text = stringResource(R.string.onboarding_folder_selected_label),
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.primary,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.sm))
                Text(
                    text = label ?: stringResource(R.string.onboarding_no_folder),
                    style = MaterialTheme.typography.titleLarge,
                )
            }
        }
        Spacer(Modifier.height(MaterialTheme.spacing.xl))
        Text(
            text = stringResource(R.string.onboarding_folder_hint),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(MaterialTheme.spacing.md))
        Text(
            text = stringResource(R.string.onboarding_permission_all_files),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
    }
}

@Composable
private fun ThemePage(
    settings: AppSettings,
    onTheme: (ThemeMode) -> Unit,
    onDynamicColor: (Boolean) -> Unit,
) {
    Column(
        modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()),
    ) {
        Spacer(Modifier.height(MaterialTheme.spacing.xxxl))
        Text(
            text = stringResource(R.string.onboarding_theme_title),
            style = MaterialTheme.typography.displaySmall,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
        Spacer(Modifier.height(MaterialTheme.spacing.md))
        Text(
            text = stringResource(R.string.onboarding_theme_body),
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
        Spacer(Modifier.height(MaterialTheme.spacing.xxl))
        ThemeModeButtonGroup(
            selected = settings.themeMode,
            onSelect = onTheme,
            modifier = Modifier.fillMaxWidth(),
        )
        Spacer(Modifier.height(MaterialTheme.spacing.xl))
        Surface(
            shape = MaterialTheme.shapes.extraLarge,
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column {
                SwitchRow(
                    title = stringResource(R.string.settings_dynamic_color),
                    summary = stringResource(R.string.settings_dynamic_color_summary),
                    checked = settings.dynamicColor,
                    onCheckedChange = onDynamicColor,
                )
            }
        }
        Spacer(Modifier.height(MaterialTheme.spacing.lg))
        Text(
            text = stringResource(R.string.onboarding_theme_footer),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/**
 * Duas linhas de ButtonGroup (2+2). Uma única linha de 4 não cabe em 360dp
 * sem cortar "AMOLED" no padding padrão do toggle.
 */
@Composable
fun ThemeModeButtonGroup(
    selected: ThemeMode,
    onSelect: (ThemeMode) -> Unit,
    modifier: Modifier = Modifier,
) {
    // themeLabel é @Composable: o mapa tem que rodar no escopo de
    // composição, não dentro do cálculo do remember (não é escopo
    // @Composable). São 4 rótulos, refeitos só quando o grupo recompõe.
    val labels = ThemeMode.entries.map { themeLabel(it) }
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm)) {
        ThemeMode.entries.chunked(2).forEach { row ->
            ButtonGroup(
                overflowIndicator = { ButtonGroupDefaults.OverflowIndicator(it) },
                modifier = Modifier.fillMaxWidth(),
            ) {
                row.forEach { mode ->
                    toggleableItem(
                        checked = selected == mode,
                        label = labels[ThemeMode.entries.indexOf(mode)],
                        onCheckedChange = { checked -> if (checked) onSelect(mode) },
                        weight = 1f,
                    )
                }
            }
        }
    }
}

@Composable
fun themeLabel(mode: ThemeMode): String = when (mode) {
    ThemeMode.SYSTEM -> stringResource(R.string.settings_theme_system)
    ThemeMode.LIGHT -> stringResource(R.string.settings_theme_light)
    ThemeMode.DARK -> stringResource(R.string.settings_theme_dark)
    ThemeMode.AMOLED -> stringResource(R.string.settings_theme_amoled)
}

@Preview(name = "Onboarding — boas-vindas", widthDp = 390, heightDp = 844)
@Composable
private fun WelcomePagePreview() {
    MdgTheme(AppSettings(themeMode = ThemeMode.DARK, dynamicColor = false)) {
        Surface {
            androidx.compose.foundation.layout.Column(Modifier.padding(MaterialTheme.spacing.xxl)) {
                WelcomePage()
            }
        }
    }
}
