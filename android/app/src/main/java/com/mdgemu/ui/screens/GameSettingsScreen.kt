@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.mdgemu.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.material3.rememberTopAppBarState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.AppViewModel
import com.mdgemu.R
import com.mdgemu.data.GameOverrides
import com.mdgemu.ui.components.ErrorState
import com.mdgemu.ui.layout.MdgScreenScaffold
import com.mdgemu.ui.layout.mdgContentWidth
import com.mdgemu.ui.theme.spacing

@Composable
fun GameSettingsScreen(
    viewModel: AppViewModel,
    onBack: () -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val game = viewModel.selectedGame
    if (game == null) {
        // C3-04 (rodada 7): estado de erro pela receita (ErrorState) em vez
        // de Text solto dentro de um Scaffold artesanal.
        MdgScreenScaffold(
            title = stringResource(R.string.game_settings_title),
            onBack = onBack,
        ) { inner ->
            ErrorState(
                title = stringResource(R.string.error_generic_title),
                body = stringResource(R.string.game_settings_missing_body),
                onRetry = null,
                modifier = Modifier.fillMaxSize().padding(inner),
            )
        }
        return
    }

    val stored = settings.gameOverrides[game.key] ?: GameOverrides()
    var currentOverride by remember(game.key, stored) { mutableStateOf(stored) }
    var touchScale by remember(game.key, stored.touchScale) {
        mutableFloatStateOf(stored.touchScale ?: settings.touchScale)
    }
    val effective = settings.effectiveFor(game.key)
    // Texto dos args fica em estado local (não salva a cada tecla): só vai
    // para o DataStore no Done do teclado, ao perder o foco ou ao sair da
    // tela. O `remember` depende só de `game.key` para uma recomposição
    // (ex.: o `stored` mudar após outro save) não apagar o texto digitado.
    // Inicia com o valor efetivo (override ou padrão do jogo, ex.: -C2
    // no Antz) para o usuário ver o que o jogo realmente vai usar.
    var argsText by remember(game.key) { mutableStateOf(effective.cmdlineArgs) }
    var argsDirty by remember(game.key) { mutableStateOf(false) }
    var showResetDialog by remember { mutableStateOf(false) }

    fun save(updated: GameOverrides) {
        currentOverride = updated
        viewModel.setGameOverride(game, updated)
    }

    fun saveArgs() {
        if (!argsDirty) return
        argsDirty = false
        val clean = argsText.trim()
        save(currentOverride.copy(cmdlineArgs = clean.ifBlank { null }))
    }

    fun backSaving() {
        saveArgs()
        onBack()
    }

    // O voltar do sistema tem que salvar como o botão da barra: sem
    // BackHandler, o gesto saía direto e o texto dos args (só salvo ao
    // sair, no Done ou ao perder o foco) se perdia. Não há diálogo aqui —
    // o contrato da tela é salvar ao sair ("Salvo automaticamente.");
    // descartar é explícito no "Redefinir", que pede confirmação.
    BackHandler { backSaving() }

    // Rodada 7 (C3-06): esqueleto da receita — barra pinned; a seta da
    // barra salva ao sair, como antes (backSaving).
    val scrollBehavior = TopAppBarDefaults.pinnedScrollBehavior(rememberTopAppBarState())

    MdgScreenScaffold(
        title = stringResource(R.string.game_settings_title),
        onBack = { backSaving() },
        scrollBehavior = scrollBehavior,
    ) { inner ->
        LazyColumn(
            modifier = Modifier.fillMaxSize().padding(inner).mdgContentWidth(),
            contentPadding = androidx.compose.foundation.layout.PaddingValues(
                start = MaterialTheme.spacing.xl,
                end = MaterialTheme.spacing.xl,
                top = MaterialTheme.spacing.sm,
                bottom = MaterialTheme.spacing.sectionXl,
            ),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl),
        ) {
            item(key = "game_settings_header") {
                Column {
                    Text(
                        text = game.name,
                        style = MaterialTheme.typography.headlineSmall,
                    )
                    Text(
                        text = stringResource(R.string.game_settings_subtitle),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            if (game.allExecutables.size > 1) {
                item(key = "game_settings_executable") {
                    GameExecutableCard(game, viewModel)
                }
            }
            item(key = "game_settings_performance") {
                GamePerformanceOverrideCard(
                    currentOverride = currentOverride,
                    onSave = { save(it) },
                )
            }
            item(key = "game_settings_controls") {
                GameTouchOverrideCard(
                    settings = settings,
                    currentOverride = currentOverride,
                    touchScale = touchScale,
                    onTouchScaleChange = { touchScale = it },
                    onSave = { save(it) },
                )
            }
            item(key = "game_settings_cmdline") {
                GameCmdlineCard(
                    argsText = argsText,
                    onArgsChange = { argsText = it; argsDirty = true },
                    onSaveArgs = { saveArgs() },
                )
            }
            item(key = "game_settings_footer") {
                Column {
                    Text(
                        text = stringResource(
                            R.string.game_settings_effective,
                            cpuLabel(effective.cpuMode),
                            fpsLabel(effective.fpsLimit),
                            resolutionLabel(effective.resolution),
                        ),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(MaterialTheme.spacing.lg))
                    Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md)) {
                        Button(
                            onClick = { backSaving() },
                            // C3-03 (rodada 7): alvo de toque mínimo 48dp.
                            modifier = Modifier.weight(1f).heightIn(min = MaterialTheme.spacing.touchTarget),
                        ) {
                            Text(stringResource(R.string.action_done))
                        }
                        TextButton(
                            onClick = { showResetDialog = true },
                            modifier = Modifier.heightIn(min = MaterialTheme.spacing.touchTarget),
                        ) {
                            Icon(Icons.Filled.RestartAlt, contentDescription = null)
                            Spacer(Modifier.size(MaterialTheme.spacing.sm))
                            Text(stringResource(R.string.game_settings_reset))
                        }
                    }
                    Text(
                        text = stringResource(R.string.game_settings_autosave),
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }

    // "Redefinir" apaga os ajustes deste jogo: pede confirmação, como o
    // "Restaurar padrões" global. Sem isto, um toque acidental perdia os
    // overrides sem volta.
    if (showResetDialog) {
        AlertDialog(
            onDismissRequest = { showResetDialog = false },
            title = { Text(stringResource(R.string.game_settings_reset_confirm_title)) },
            text = { Text(stringResource(R.string.game_settings_reset_confirm_body)) },
            confirmButton = {
                Button(
                    onClick = {
                        showResetDialog = false
                        currentOverride = GameOverrides()
                        touchScale = settings.touchScale
                        argsText = ""
                        argsDirty = false
                        viewModel.clearGameOverride(game)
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
}
