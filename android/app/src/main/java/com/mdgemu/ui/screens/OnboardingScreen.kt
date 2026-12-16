package com.mdgemu.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Verified
import androidx.compose.material.icons.filled.VideoLibrary
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import com.mdgemu.AppViewModel
import com.mdgemu.GameFolder
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ThemeMode
import com.mdgemu.ui.components.AppLogo
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.components.ThemeModeButtonGroup
import com.mdgemu.ui.components.ValueRow
import com.mdgemu.ui.rememberFolderPicker
import com.mdgemu.ui.theme.MdgTheme
import com.mdgemu.ui.theme.spacing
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

    // Voltar na página 2/3 volta uma página, em vez de sair do app: o
    // onboarding não é uma rota do NavHost, então sem isto o gesto
    // encerrava a Activity. Na página 1, o padrão (sair) é o esperado
    // de uma tela raiz.
    BackHandler(enabled = pagerState.currentPage > 0) {
        scope.launch { pagerState.animateScrollToPage(pagerState.currentPage - 1) }
    }

    Scaffold { inner ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(inner)
                // Conteúdo limitado a 840dp em telas largas (tablet) e
                // centralizado — breakpoint documentado em DESIGN_RULES.md
                // (largura máxima de leitura das telas de conteúdo).
                .widthIn(max = 840.dp)
                .wrapContentWidth(Alignment.CenterHorizontally)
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
                    PAGE_FOLDER -> FolderPage(
                        folderUri = settings.gameFolderUri,
                        onPickFolder = { pickFolder(null) },
                    )
                    PAGE_THEME -> ThemePage(
                        settings = settings,
                        onTheme = viewModel::setThemeMode,
                        onDynamicColor = viewModel::setDynamicColor,
                    )
                }
            }

            // O stringResource fica fora do bloco semantics: ele não é
            // contexto @Composable.
            val pageIndicatorDescription = stringResource(
                R.string.onboarding_page_indicator,
                pagerState.currentPage + 1,
                3,
            )
            Row(
                modifier = Modifier.fillMaxWidth().padding(vertical = MaterialTheme.spacing.lg)
                    .semantics(mergeDescendants = true) {
                        contentDescription = pageIndicatorDescription
                    },
                horizontalArrangement = Arrangement.Center,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                repeat(3) { index ->
                    // Pontos do indicador de página: os dois tamanhos são a
                    // exceção documentada em DESIGN_RULES.md (7/10dp —
                    // dimensão de componente do indicador, sem token no
                    // tema); o animateDpAsState anima entre eles, sem criar
                    // valores novos.
                    val dotSize by animateDpAsState(
                        targetValue = if (index == pagerState.currentPage) {
                            10.dp
                        } else {
                            7.dp
                        },
                        label = "onboardingDot",
                    )
                    Box(
                        modifier = Modifier
                            .padding(horizontal = MaterialTheme.spacing.xs)
                            .size(dotSize)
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
                        // Botão large da especificação do Material 3 (56dp) —
                        // exceção documentada em DESIGN_RULES.md; dimensão de
                        // componente, não espaçamento.
                        modifier = Modifier.weight(1f).height(56.dp),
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
                    // Botão large da especificação do Material 3 (56dp) —
                    // exceção documentada em DESIGN_RULES.md; dimensão de
                    // componente, não espaçamento.
                    modifier = Modifier.weight(1f).height(56.dp),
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
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(MaterialTheme.spacing.xxl))
        // Os diferenciais como lista vertical com ícone tonal (não cards
        // idênticos empilhados): o círculo dá o peso visual e a hierarquia
        // fica no título, o que mantém a página leve e legível.
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
        ) {
            OnboardingFeature(
                icon = Icons.Filled.VideoLibrary,
                title = stringResource(R.string.onboarding_feature_library),
                body = stringResource(R.string.onboarding_feature_library_body),
            )
            OnboardingFeature(
                icon = Icons.Filled.AutoAwesome,
                title = stringResource(R.string.onboarding_feature_expressive),
                body = stringResource(R.string.onboarding_feature_expressive_body),
            )
            OnboardingFeature(
                icon = Icons.Filled.Verified,
                title = stringResource(R.string.onboarding_feature_real),
                body = stringResource(R.string.onboarding_feature_real_body),
            )
        }
    }
}

/**
 * Item de diferencial do onboarding: ícone em círculo tonal de 48dp
 * (alvo de toque do tema, [TonalIconBadge]) + título e corpo — a estrutura
 * de lista do Material, sem superfícies repetidas.
 */
@Composable
private fun OnboardingFeature(icon: ImageVector, title: String, body: String) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        TonalIconBadge(icon = icon)
        Column(modifier = Modifier.weight(1f)) {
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
private fun FolderPage(folderUri: String?, onPickFolder: () -> Unit) {
    val label = folderUri?.let { GameFolder.displayName(it.toUri()) }
    Column(
        modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(MaterialTheme.spacing.xxxl))
        // Âncora visual da página: a pasta é o protagonista, num bloco
        // primário (primaryContainer) — não mais um card neutro igual aos
        // demais. O título e o texto da página vivem dentro dele.
        Surface(
            modifier = Modifier.fillMaxWidth(),
            shape = MaterialTheme.shapes.extraLarge,
            color = MaterialTheme.colorScheme.primaryContainer,
            contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
        ) {
            Column(
                modifier = Modifier.padding(MaterialTheme.spacing.xl),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Icon(
                    imageVector = Icons.Filled.Folder,
                    contentDescription = null,
                    // Ícone-âncora no alvo de toque do tema (dimensão de
                    // componente da especificação, via token touchTarget).
                    modifier = Modifier.size(MaterialTheme.spacing.touchTarget),
                )
                Spacer(Modifier.height(MaterialTheme.spacing.lg))
                Text(
                    text = stringResource(R.string.onboarding_folder_title),
                    style = MaterialTheme.typography.displaySmall,
                    textAlign = TextAlign.Center,
                )
                Spacer(Modifier.height(MaterialTheme.spacing.md))
                Text(
                    text = stringResource(R.string.onboarding_folder_body),
                    style = MaterialTheme.typography.bodyLarge,
                    textAlign = TextAlign.Center,
                )
            }
        }
        Spacer(Modifier.height(MaterialTheme.spacing.xxl))
        // Estado da pasta escolhida: o nome é o título da fileira (o valor
        // à direita cortaria nomes longos) e o rótulo "Pasta escolhida" vira
        // o resumo quando há pasta.
        SectionCard {
            ValueRow(
                title = label ?: stringResource(R.string.onboarding_no_folder),
                value = "",
                summary = label?.let { stringResource(R.string.onboarding_folder_selected_label) },
                leadingContent = { TonalIconBadge(icon = Icons.Filled.Folder) },
            )
        }
        Spacer(Modifier.height(MaterialTheme.spacing.lg))
        // CTA da página: primário enquanto não há pasta; depois que existe,
        // vira ação secundária (tonal) porque o próximo passo é Continuar.
        if (label == null) {
            Button(
                onClick = onPickFolder,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(stringResource(R.string.action_choose_folder))
            }
        } else {
            FilledTonalButton(
                onClick = onPickFolder,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(stringResource(R.string.action_choose_folder))
            }
        }
        Spacer(Modifier.height(MaterialTheme.spacing.md))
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
        // Prévia do tema: três mini-superfícies montadas só com papéis do
        // colorScheme e formas do tema (surface, surfaceContainer e
        // primaryContainer). A surface leva contorno porque surface sobre
        // surface não apareceria; a largura da borda vem do token de
        // espaçamento — nenhum valor fora dos tokens.
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            Surface(
                modifier = Modifier.weight(1f).aspectRatio(1.6f),
                shape = MaterialTheme.shapes.extraLarge,
                color = MaterialTheme.colorScheme.surface,
                border = BorderStroke(
                    1.dp, // Largura de borda (1dp) — exceção documentada em DESIGN_RULES.md.
                    MaterialTheme.colorScheme.outlineVariant,
                ),
            ) {}
            Surface(
                modifier = Modifier.weight(1f).aspectRatio(1.6f),
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.surfaceContainer,
            ) {}
            Surface(
                modifier = Modifier.weight(1f).aspectRatio(1.6f),
                shape = MaterialTheme.shapes.medium,
                color = MaterialTheme.colorScheme.primaryContainer,
            ) {}
        }
        Spacer(Modifier.height(MaterialTheme.spacing.xxl))
        ThemeModeButtonGroup(
            selected = settings.themeMode,
            onSelect = onTheme,
            modifier = Modifier.fillMaxWidth(),
        )
        Spacer(Modifier.height(MaterialTheme.spacing.xl))
        SectionCard {
            SwitchRow(
                title = stringResource(R.string.settings_dynamic_color),
                summary = stringResource(R.string.settings_dynamic_color_summary),
                checked = settings.dynamicColor,
                onCheckedChange = onDynamicColor,
            )
        }
        Spacer(Modifier.height(MaterialTheme.spacing.lg))
        Text(
            text = stringResource(R.string.onboarding_theme_footer),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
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
