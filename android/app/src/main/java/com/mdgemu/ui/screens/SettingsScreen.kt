@file:OptIn(
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
    androidx.compose.material3.ExperimentalMaterial3Api::class,
)

package com.mdgemu.ui.screens

import android.app.LocaleManager
import android.os.Build
import android.os.LocaleList
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.BugReport
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Movie
import androidx.compose.material.icons.filled.Palette
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonGroup
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.rememberTopAppBarState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.core.net.toUri
import com.mdgemu.AppViewModel
import com.mdgemu.InstalledDriver
import com.mdgemu.NativeBridge
import java.io.File
import com.mdgemu.NativeConfig
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.data.CpuMode
import com.mdgemu.data.Resolution
import com.mdgemu.ui.components.OptionPillRow
import com.mdgemu.ui.components.RestartBadge
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.components.ThemeModeButtonGroup
import com.mdgemu.ui.components.ValueRow
import com.mdgemu.ui.layout.MdgContentColumn
import com.mdgemu.ui.layout.MdgScreenScaffold
import com.mdgemu.ui.layout.SectionHeader
import com.mdgemu.ui.theme.spacing

/**
 * Categorias do índice de Configurações. O [segment] também vira a rota
 * `settings/<segment>` no NavHost, então cada categoria tem sua própria tela.
 */
enum class SettingsCategory(
    val segment: String,
    @StringRes val titleRes: Int,
    @StringRes val summaryRes: Int,
    val icon: ImageVector,
) {
    APPEARANCE(
        segment = "appearance",
        titleRes = R.string.settings_appearance,
        summaryRes = R.string.settings_appearance_summary,
        icon = Icons.Filled.Palette,
    ),
    PERFORMANCE(
        segment = "performance",
        titleRes = R.string.settings_performance,
        summaryRes = R.string.settings_performance_summary,
        icon = Icons.Filled.Speed,
    ),
    VIDEO(
        segment = "video",
        titleRes = R.string.settings_video,
        summaryRes = R.string.settings_video_summary,
        icon = Icons.Filled.Movie,
    ),
    CONTROLS(
        segment = "controls",
        titleRes = R.string.settings_controls,
        summaryRes = R.string.controls_subtitle,
        icon = Icons.Filled.Tune,
    ),
    SYSTEM(
        segment = "system",
        titleRes = R.string.settings_system,
        summaryRes = R.string.settings_system_summary,
        icon = Icons.Filled.Settings,
    ),
    ADVANCED(
        segment = "advanced",
        titleRes = R.string.settings_advanced,
        summaryRes = R.string.settings_advanced_summary,
        icon = Icons.Filled.Build,
    ),
}

/**
 * Agrupamento das categorias do índice por INTENÇÃO, não por listagem:
 * aparência + vídeo são "como o app parece" (tema, resolução, driver);
 * desempenho + controles são "como o jogo roda e como se joga"; sistema +
 * avançado é a manutenção (pasta, idioma, sobre, restaurar padrões, logs,
 * diagnóstico). A copy dos cabeçalhos descreve a intenção do grupo (não
 * concatena nomes de filhos); nem o [SettingsCategory.segment] nem as
 * rotas mudam — só a apresentação do índice.
 */
private enum class SettingsGroup(
    @StringRes val titleRes: Int,
    val categories: List<SettingsCategory>,
) {
    LOOK(R.string.settings_section_look, listOf(SettingsCategory.APPEARANCE, SettingsCategory.VIDEO)),
    PLAY(R.string.settings_section_play, listOf(SettingsCategory.PERFORMANCE, SettingsCategory.CONTROLS)),
    MAINTENANCE(R.string.settings_section_system, listOf(SettingsCategory.SYSTEM, SettingsCategory.ADVANCED)),
}

/**
 * Ícone dentro de um círculo tonal (secondaryContainer) no alvo de toque
 * do tema. Usado pelas fileiras de categoria do índice e pelos itens do
 * onboarding: o círculo dá peso de "tile" à fileira sem virar outro card.
 * O tamanho é o token touchTarget (dimensão de componente da
 * especificação), não um literal.
 */
@Composable
internal fun TonalIconBadge(icon: ImageVector) {
    Box(
        modifier = Modifier
            .size(MaterialTheme.spacing.touchTarget)
            .clip(CircleShape)
            .background(MaterialTheme.colorScheme.secondaryContainer),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSecondaryContainer,
        )
    }
}

/**
 * Índice de Configurações: as categorias de [SettingsGroup] em blocos com
 * cabeçalho ([SectionHeader]) e um cartão por grupo. O grupo é anunciado
 * fora do cartão (TalkBack navega por headings) e cada fileira abre a tela
 * dedicada da categoria (rota própria, inalterada).
 */
@Composable
fun SettingsScreen(onOpenCategory: (SettingsCategory) -> Unit) {
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior(
        rememberTopAppBarState(),
    )
    MdgScreenScaffold(
        title = stringResource(R.string.settings_title),
        subtitle = stringResource(R.string.settings_subtitle),
        scrollBehavior = scrollBehavior,
    ) { inner ->
        MdgContentColumn(
            inner = inner,
            scrollBehavior = scrollBehavior,
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sectionMd),
        ) {
            SettingsGroup.entries.forEach { group ->
                // Cabeçalho colado ao cartão do grupo (respiro sm); o ritmo
                // entre grupos é o sectionMd da coluna de conteúdo.
                Column(verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm)) {
                    SectionHeader(title = stringResource(group.titleRes))
                    SectionCard {
                        group.categories.forEachIndexed { index, category ->
                            key(category.name) {
                                ValueRow(
                                    title = stringResource(category.titleRes),
                                    value = "",
                                    summary = stringResource(category.summaryRes),
                                    leadingContent = { TonalIconBadge(icon = category.icon) },
                                    trailingIcon = Icons.Filled.ChevronRight,
                                    onClick = { onOpenCategory(category) },
                                )
                            }
                            if (index != group.categories.lastIndex) {
                                SettingsDivider()
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Tela dedicada de uma categoria de configurações. */
@Composable
fun SettingsCategoryScreen(
    viewModel: AppViewModel,
    category: SettingsCategory,
    onBack: () -> Unit,
    onOpenAbout: () -> Unit,
    onOpenFolders: () -> Unit,
    onOpenControls: () -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val context = LocalContext.current
    var showResetDialog by remember { mutableStateOf(false) }
    var showLanguageDialog by remember { mutableStateOf(false) }
    var diagnostic by remember { mutableStateOf<String?>(null) }
    // Achado V-04 do crítico (rodada 5, evidência em vídeo): com
    // exitUntilCollapsed, a barra compacta saía inteira ao rolar e a seta de
    // voltar desaparecia da tela. Pinned mantém a barra (e o back) visível.
    val scrollBehavior = TopAppBarDefaults.pinnedScrollBehavior(
        rememberTopAppBarState(),
    )

    MdgScreenScaffold(
        title = stringResource(category.titleRes),
        onBack = onBack,
        scrollBehavior = scrollBehavior,
    ) { inner ->
        MdgContentColumn(
            inner = inner,
            scrollBehavior = scrollBehavior,
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl),
        ) {
            when (category) {
                SettingsCategory.APPEARANCE -> AppearanceSection(settings, viewModel)
                SettingsCategory.PERFORMANCE -> PerformanceSection(
                    settings = settings,
                    viewModel = viewModel,
                    nativeConfig = viewModel.gameSession.nativeConfig,
                )
                SettingsCategory.VIDEO -> {
                    VideoSection(settings, viewModel)
                    DriverSection(settings, viewModel)
                }
                SettingsCategory.CONTROLS -> ControlsSection(settings, viewModel, onOpenControls)
                SettingsCategory.SYSTEM -> SystemSection(
                    settings = settings,
                    viewModel = viewModel,
                    onOpenFolders = onOpenFolders,
                    onOpenAbout = onOpenAbout,
                    onLanguage = { showLanguageDialog = true },
                )
                SettingsCategory.ADVANCED -> AdvancedSection(
                    onRestoreDefaults = { showResetDialog = true },
                    onOpenLogs = onOpenAbout,
                    onDiagnostic = { diagnostic = runNativeDiagnostic(context, settings) },
                )
            }
        }
    }

    if (showResetDialog) {
        AlertDialog(
            onDismissRequest = { showResetDialog = false },
            icon = { Icon(Icons.Filled.RestartAlt, contentDescription = null) },
            title = { Text(stringResource(R.string.settings_restore_confirm_title)) },
            text = { Text(stringResource(R.string.settings_restore_confirm_body)) },
            confirmButton = {
                Button(
                    onClick = {
                        showResetDialog = false
                        viewModel.resetBehaviorToDefaults()
                    },
                ) { Text(stringResource(R.string.action_reset)) }
            },
            dismissButton = {
                TextButton(onClick = { showResetDialog = false }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }

    diagnostic?.let { report ->
        AlertDialog(
            onDismissRequest = { diagnostic = null },
            title = { Text(stringResource(R.string.settings_diagnostic_title)) },
            text = { Text(report) },
            confirmButton = {
                TextButton(onClick = { diagnostic = null }) {
                    Text(stringResource(R.string.action_close))
                }
            },
        )
    }

    if (showLanguageDialog) {
        LanguageDialog(
            current = settings.languageTag,
            onDismiss = { showLanguageDialog = false },
            onSelect = { tag ->
                showLanguageDialog = false
                applyLanguageTag(viewModel, tag)
            },
        )
    }
}

@Composable
private fun AppearanceSection(
    settings: AppSettings,
    viewModel: AppViewModel,
) {
    SectionCard {
        Column(Modifier.padding(MaterialTheme.spacing.xl)) {
            Text(
                text = stringResource(R.string.settings_theme),
                style = MaterialTheme.typography.bodyLarge,
            )
            Spacer(Modifier.height(MaterialTheme.spacing.md))
            ThemeModeButtonGroup(
                selected = settings.themeMode,
                onSelect = viewModel::setThemeMode,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        SettingsDivider()
        val supportsDynamic = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
        SwitchRow(
            title = stringResource(R.string.settings_dynamic_color),
            summary = if (supportsDynamic) {
                stringResource(R.string.settings_dynamic_color_summary)
            } else {
                stringResource(R.string.settings_dynamic_color_unavailable)
            },
            checked = settings.dynamicColor,
            enabled = supportsDynamic,
            onCheckedChange = viewModel::setDynamicColor,
        )
    }
}

@Composable
private fun PerformanceSection(
    settings: AppSettings,
    viewModel: AppViewModel,
    nativeConfig: NativeConfig,
) {
    SectionCard {
        Column(Modifier.padding(MaterialTheme.spacing.xl)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.settings_cpu_mode),
                        style = MaterialTheme.typography.bodyLarge,
                    )
                    Text(
                        text = stringResource(R.string.settings_cpu_summary),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                RestartBadge()
            }
            Spacer(Modifier.height(MaterialTheme.spacing.md))
            val jitLabel = stringResource(R.string.settings_cpu_jit)
            val interpLabel = stringResource(R.string.settings_cpu_interp)
            ButtonGroup(
                overflowIndicator = { ButtonGroupDefaults.OverflowIndicator(it) },
                modifier = Modifier.fillMaxWidth(),
            ) {
                toggleableItem(
                    checked = settings.cpuMode == CpuMode.JIT,
                    label = jitLabel,
                    onCheckedChange = { if (it) viewModel.setCpuMode(CpuMode.JIT) },
                    icon = { Icon(Icons.Filled.Speed, contentDescription = null, modifier = Modifier.size(18.dp)) },
                    weight = 1f,
                )
                toggleableItem(
                    checked = settings.cpuMode == CpuMode.INTERPRETER,
                    label = interpLabel,
                    onCheckedChange = { if (it) viewModel.setCpuMode(CpuMode.INTERPRETER) },
                    weight = 1f,
                )
            }
            Spacer(Modifier.height(MaterialTheme.spacing.md))
            Text(
                text = when {
                    nativeConfig.width == 0 ->
                        stringResource(R.string.settings_cpu_not_measured)
                    nativeConfig.jitSupported ->
                        stringResource(R.string.settings_cpu_effective, cpuLabel(nativeConfig.effectiveCpu))
                    else -> stringResource(R.string.settings_cpu_jit_unsupported)
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(MaterialTheme.spacing.sm))
            Text(
                text = stringResource(R.string.settings_cpu_live_hint),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        SettingsDivider()
        Column(Modifier.padding(MaterialTheme.spacing.xl)) {
            Text(
                text = stringResource(R.string.settings_fps_limit),
                style = MaterialTheme.typography.bodyLarge,
            )
            Text(
                text = stringResource(R.string.settings_fps_summary),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(MaterialTheme.spacing.md))
            val unlimitedLabel = stringResource(R.string.settings_fps_unlimited_short)
            val fpsOptions = remember(unlimitedLabel) {
                listOf("30", "45", "60", "90", "120", unlimitedLabel)
            }
            OptionPillRow(
                options = fpsOptions,
                selectedIndex = AppSettings.FPS_OPTIONS.indexOf(settings.fpsLimit).coerceAtLeast(0),
                onSelected = { index -> viewModel.setFpsLimit(AppSettings.FPS_OPTIONS[index]) },
            )
            Spacer(Modifier.height(MaterialTheme.spacing.sm))
            Text(
                text = stringResource(R.string.settings_fps_note),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun VideoSection(
    settings: AppSettings,
    viewModel: AppViewModel,
) {
    SectionCard {
        Column(Modifier.padding(MaterialTheme.spacing.xl)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(
                        text = stringResource(R.string.settings_resolution),
                        style = MaterialTheme.typography.bodyLarge,
                    )
                    Text(
                        text = stringResource(R.string.settings_resolution_summary),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                RestartBadge()
            }
            Spacer(Modifier.height(MaterialTheme.spacing.md))
            // resolutionLabel é @Composable: o mapa tem que rodar no escopo
            // de composição, não dentro do cálculo do remember.
            val resolutionOptions = Resolution.entries.map { resolutionLabel(it) }
            OptionPillRow(
                options = resolutionOptions,
                selectedIndex = Resolution.entries.indexOf(settings.resolution),
                onSelected = { index -> viewModel.setResolution(Resolution.entries[index]) },
            )
            Spacer(Modifier.height(MaterialTheme.spacing.sm))
            Text(
                text = stringResource(R.string.settings_resolution_note),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(MaterialTheme.spacing.lg))
            Text(
                text = stringResource(R.string.settings_aspect_ratio),
                style = MaterialTheme.typography.bodyLarge,
            )
            Text(
                text = stringResource(R.string.settings_aspect_ratio_summary),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(MaterialTheme.spacing.md))
            val aspectOptions = com.mdgemu.data.AspectRatioMode.entries.map {
                aspectRatioLabel(it)
            }
            OptionPillRow(
                options = aspectOptions,
                selectedIndex = com.mdgemu.data.AspectRatioMode.entries.indexOf(settings.aspectRatio),
                onSelected = { index ->
                    viewModel.setAspectRatio(com.mdgemu.data.AspectRatioMode.entries[index])
                },
            )
            Spacer(Modifier.height(MaterialTheme.spacing.sm))
            Text(
                text = stringResource(R.string.settings_aspect_ratio_note),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/**
 * Driver Vulkan personalizado (Turnip/AdrenoTools) na tela Vídeo: lista o
 * driver do sistema + todos os drivers Turnip importados (miniatura de
 * cartão com metadados, seleção por RadioButton e apagar com confirmação)
 * e permite importar novos pacotes `.zip`/`.so` sem substituir os antigos.
 * O driver escolhido é carregado pelo libadrenotools no próximo início do
 * jogo.
 */
@Composable
internal fun DriverSection(
    settings: AppSettings,
    viewModel: AppViewModel,
) {
    val pickDriver = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri != null) viewModel.installTurnipDriver(uri)
    }
    val drivers = viewModel.installedDrivers
    val selectedId = settings.customDriverId
        ?: drivers.firstOrNull { it.soPath == settings.customDriverPath }?.id
    val busy = viewModel.driverInstallInProgress
    var deleteTarget by remember { mutableStateOf<InstalledDriver?>(null) }

    SectionCard {
        Column(
            modifier = Modifier.padding(MaterialTheme.spacing.xl),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
        ) {
            Text(
                text = stringResource(R.string.settings_driver_summary),
                // V2-01 do crítico (rodada 6): no drawer estreito, o
                // corpo em bodySmall ficava denso demais; bodyMedium é o
                // padrão M3 para texto de apoio.
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            DriverOptionCard(
                selected = selectedId == null,
                title = stringResource(R.string.settings_driver_system),
                subtitle = stringResource(R.string.settings_driver_system_summary),
                icon = Icons.Filled.Memory,
                activeLabel = stringResource(R.string.settings_driver_active),
                enabled = !busy,
                onClick = { viewModel.selectTurnipDriver(null) },
            )
            if (drivers.isNotEmpty()) {
                Text(
                    text = stringResource(R.string.settings_driver_installed_title, drivers.size),
                    style = MaterialTheme.typography.titleSmall,
                    color = MaterialTheme.colorScheme.primary,
                )
                drivers.forEach { driver ->
                    DriverOptionCard(
                        selected = driver.id == selectedId,
                        title = driver.displayName,
                        subtitle = driver.libraryName + (driver.sourceName?.let { " • $it" } ?: ""),
                        meta = driver.metadataLine().takeIf { it.isNotBlank() },
                        icon = Icons.Filled.Memory,
                        activeLabel = stringResource(R.string.settings_driver_active),
                        enabled = !busy,
                        onClick = { viewModel.selectTurnipDriver(driver.id) },
                        onDelete = { deleteTarget = driver },
                    )
                }
            } else {
                Text(
                    text = stringResource(R.string.settings_driver_empty),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Button(
                onClick = { pickDriver.launch(arrayOf("*/*")) },
                enabled = !busy,
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = MaterialTheme.spacing.touchTarget),
            ) {
                if (busy) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(MaterialTheme.spacing.lg),
                        color = MaterialTheme.colorScheme.onPrimary,
                    )
                } else {
                    Icon(Icons.Filled.Add, contentDescription = null)
                }
                Spacer(Modifier.width(MaterialTheme.spacing.sm))
                Text(
                    text = stringResource(
                        if (busy) R.string.settings_driver_importing
                        else R.string.settings_driver_import,
                    ),
                )
            }
            // O caminho persistido pode apontar para um arquivo já apagado
            // (ou removido por limpeza de dados): sem o aviso, o jogo cairia
            // no driver do sistema em silêncio.
            val driverMissing = settings.customDriverPath?.let { !File(it).exists() } ?: false
            if (driverMissing) {
                Text(
                    text = stringResource(R.string.settings_driver_missing),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                )
            }
            viewModel.driverInstallError?.let { error ->
                Text(
                    text = stringResource(R.string.settings_driver_error, error),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                )
            }
            Text(
                text = stringResource(R.string.settings_driver_note),
                // V2-01 do crítico (rodada 6): mesmo ajuste do resumo —
                // o parágrafo longo a 12sp era ilegível no drawer.
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }

    deleteTarget?.let { driver ->
        AlertDialog(
            onDismissRequest = { deleteTarget = null },
            icon = { Icon(Icons.Filled.Delete, contentDescription = null) },
            title = {
                Text(stringResource(R.string.settings_driver_delete_title, driver.displayName))
            },
            text = { Text(stringResource(R.string.settings_driver_delete_body)) },
            confirmButton = {
                TextButton(
                    onClick = {
                        viewModel.deleteTurnipDriver(driver.id)
                        deleteTarget = null
                    },
                ) {
                    Text(stringResource(R.string.action_delete))
                }
            },
            dismissButton = {
                TextButton(onClick = { deleteTarget = null }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }
}

/** Cartão selecionável de um driver (sistema ou Turnip) na lista de Vídeo. */
@Composable
private fun DriverOptionCard(
    selected: Boolean,
    title: String,
    subtitle: String?,
    icon: ImageVector,
    activeLabel: String,
    enabled: Boolean,
    onClick: () -> Unit,
    meta: String? = null,
    onDelete: (() -> Unit)? = null,
) {
    val container = if (selected) {
        MaterialTheme.colorScheme.primaryContainer
    } else {
        MaterialTheme.colorScheme.surfaceContainerLow
    }
    val content = if (selected) {
        MaterialTheme.colorScheme.onPrimaryContainer
    } else {
        MaterialTheme.colorScheme.onSurface
    }
    val supporting = if (selected) {
        MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.8f)
    } else {
        MaterialTheme.colorScheme.onSurfaceVariant
    }
    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .clip(MaterialTheme.shapes.large)
            .clickable(enabled = enabled, role = Role.RadioButton, onClick = onClick),
        shape = MaterialTheme.shapes.large,
        color = container,
        contentColor = content,
    ) {
        Row(
            modifier = Modifier.padding(MaterialTheme.spacing.lg),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
        ) {
            Surface(
                shape = CircleShape,
                color = if (selected) {
                    MaterialTheme.colorScheme.primary
                } else {
                    MaterialTheme.colorScheme.secondaryContainer
                },
                contentColor = if (selected) {
                    MaterialTheme.colorScheme.onPrimary
                } else {
                    MaterialTheme.colorScheme.onSecondaryContainer
                },
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    modifier = Modifier
                        .padding(MaterialTheme.spacing.sm)
                        .size(MaterialTheme.spacing.xxl),
                )
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                ) {
                    Text(
                        text = title,
                        style = MaterialTheme.typography.titleMedium,
                        maxLines = 1,
                        overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                    )
                    if (selected) {
                        Text(
                            text = activeLabel,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    }
                }
                if (!subtitle.isNullOrBlank()) {
                    Text(
                        text = subtitle,
                        style = MaterialTheme.typography.bodySmall,
                        color = supporting,
                        maxLines = 1,
                        overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                    )
                }
                if (!meta.isNullOrBlank()) {
                    Text(
                        text = meta,
                        style = MaterialTheme.typography.labelSmall,
                        color = supporting,
                    )
                }
            }
            RadioButton(
                selected = selected,
                onClick = null,
                enabled = enabled,
            )
            if (onDelete != null) {
                IconButton(
                    onClick = onDelete,
                    enabled = enabled,
                ) {
                    Icon(
                        imageVector = Icons.Filled.Delete,
                        contentDescription = stringResource(R.string.settings_driver_delete),
                        tint = MaterialTheme.colorScheme.error,
                    )
                }
            }
        }
    }
}

@Composable
private fun ControlsSection(
    settings: AppSettings,
    viewModel: AppViewModel,
    onOpenControls: () -> Unit,
) {
    SectionCard {
        TouchBasicRows(settings, viewModel)
        ValueRow(
            title = stringResource(R.string.controls_title),
            value = stringResource(R.string.about_open),
            summary = stringResource(R.string.controls_subtitle),
            leadingContent = { Icon(Icons.Filled.Tune, contentDescription = null) },
            onClick = onOpenControls,
        )
    }
}

@Composable
private fun SystemSection(
    settings: AppSettings,
    viewModel: AppViewModel,
    onOpenFolders: () -> Unit,
    onOpenAbout: () -> Unit,
    onLanguage: () -> Unit,
) {
    SectionCard {
        ValueRow(
            title = stringResource(R.string.folders_current),
            value = settings.gameFolderUri?.let {
                com.mdgemu.GameFolder.displayName(it.toUri())
            } ?: stringResource(R.string.folders_none),
            summary = stringResource(R.string.folders_subtitle),
            leadingContent = { Icon(Icons.Filled.Folder, contentDescription = null) },
            onClick = onOpenFolders,
        )
        SettingsDivider()
        val supportsLanguage = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU
        ValueRow(
            title = stringResource(R.string.settings_language),
            value = languageLabel(settings.languageTag),
            summary = if (supportsLanguage) {
                stringResource(R.string.settings_language_summary)
            } else {
                stringResource(R.string.settings_language_unavailable)
            },
            onClick = if (supportsLanguage) onLanguage else null,
        )
        SettingsDivider()
        ValueRow(
            title = stringResource(R.string.about_title),
            value = stringResource(R.string.about_open),
            summary = stringResource(R.string.about_subtitle),
            leadingContent = { Icon(Icons.Filled.Info, contentDescription = null) },
            onClick = onOpenAbout,
        )
    }
}

@Composable
private fun AdvancedSection(
    onRestoreDefaults: () -> Unit,
    onOpenLogs: () -> Unit,
    onDiagnostic: () -> Unit,
) {
    SectionCard {
        ValueRow(
            title = stringResource(R.string.settings_restore_defaults),
            value = "",
            summary = stringResource(R.string.settings_restore_summary),
            leadingContent = { Icon(Icons.Filled.RestartAlt, contentDescription = null) },
            onClick = onRestoreDefaults,
        )
        SettingsDivider()
        ValueRow(
            title = stringResource(R.string.about_logs),
            value = stringResource(R.string.about_open),
            summary = stringResource(R.string.about_logs_summary),
            leadingContent = { Icon(Icons.Filled.BugReport, contentDescription = null) },
            onClick = onOpenLogs,
        )
        SettingsDivider()
        ValueRow(
            title = stringResource(R.string.settings_diagnostic),
            value = stringResource(R.string.action_test),
            summary = stringResource(R.string.settings_diagnostic_summary),
            leadingContent = { Icon(Icons.Filled.Build, contentDescription = null) },
            onClick = onDiagnostic,
        )
    }
}

@Composable
private fun LanguageDialog(
    current: String?,
    onDismiss: () -> Unit,
    onSelect: (String?) -> Unit,
) {
    val options = listOf(
        null to stringResource(R.string.settings_language_system),
        "pt-BR" to "Português (Brasil)",
        "en" to "English",
    )
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.settings_language)) },
        text = {
            Column {
                // Escolha única entre opções visíveis: RadioButton (M3),
                // não o " ✓" em texto — o estado não era comunicado por
                // semântica, só por um caractere.
                options.forEach { (tag, label) ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            // Alvo mínimo de toque (token do tema). O
                            // Modifier.minimumInteractiveComponentSize()
                            // existe no foundation e aplicaria o mesmo piso,
                            // mas ele espelha/espalha o filho quando preciso;
                            // aqui o piso explícito com sizeIn mantém o
                            // desenho da fileira sob controle.
                            .sizeIn(
                                minWidth = MaterialTheme.spacing.touchTarget,
                                minHeight = MaterialTheme.spacing.touchTarget,
                            )
                            .clickable(role = Role.RadioButton) { onSelect(tag) }
                            .padding(vertical = MaterialTheme.spacing.xs),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(
                            selected = tag == current,
                            onClick = null,
                        )
                        Spacer(Modifier.width(MaterialTheme.spacing.md))
                        Text(text = label)
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_close)) }
        },
    )
}

private fun applyLanguageTag(viewModel: AppViewModel, tag: String?) {
    viewModel.setLanguageTag(tag)
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        val context = viewModel.getApplication<android.app.Application>()
        val manager = context.getSystemService(LocaleManager::class.java) ?: return
        manager.applicationLocales = if (tag.isNullOrBlank()) {
            LocaleList.getEmptyLocaleList()
        } else {
            LocaleList.forLanguageTags(tag)
        }
    }
}

internal fun runNativeDiagnostic(context: android.content.Context, settings: AppSettings): String {
    if (!NativeBridge.isAvailable) {
        return context.getString(R.string.settings_diagnostic_unavailable)
    }
    return runCatching {
        NativeBridge.nativeSetCpuMode(settings.cpuMode.wire)
        NativeBridge.nativeSetFpsLimit(settings.fpsLimit)
        if (settings.resolution != Resolution.NATIVE) {
            NativeBridge.nativeResize(settings.resolution.width, settings.resolution.height)
        } else {
            NativeBridge.nativeResize(0, 0)
        }
        val config = NativeBridge.nativeGetConfig()
        val version = NativeBridge.nativeVersion()
        context.getString(
            R.string.settings_diagnostic_result,
            version,
            config.getOrNull(0) ?: -1,
            config.getOrNull(1) ?: -1,
            config.getOrNull(2) ?: -1,
            config.getOrNull(3) ?: -1,
            config.getOrNull(4) ?: -1,
            if (config.getOrNull(5) == 1) "true" else "false",
        )
    }.getOrElse { context.getString(R.string.settings_diagnostic_error, it.message ?: "?") }
}

@Composable
fun languageLabel(tag: String?): String = when (tag) {
    "pt-BR" -> "Português (Brasil)"
    "en" -> "English"
    else -> stringResource(R.string.settings_language_system)
}

@Composable
fun cpuLabel(mode: CpuMode): String = if (mode == CpuMode.JIT) {
    stringResource(R.string.settings_cpu_jit)
} else {
    stringResource(R.string.settings_cpu_interp)
}
