package com.mdgemu.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Info
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import com.mdgemu.GameEntry
import com.mdgemu.data.AppSettings
import com.mdgemu.data.CpuMode
import com.mdgemu.data.EffectiveSettings
import com.mdgemu.data.Resolution
import com.mdgemu.data.ThemeMode
import com.mdgemu.ui.components.AppLogo
import com.mdgemu.ui.components.EmptyState
import com.mdgemu.ui.components.GameCover
import com.mdgemu.ui.components.GamepadOverlay
import com.mdgemu.ui.components.LoadingState
import com.mdgemu.ui.components.InfoPill
import com.mdgemu.ui.components.RestartBadge
import com.mdgemu.ui.components.SectionCard
import com.mdgemu.ui.components.SettingsDivider
import com.mdgemu.ui.components.SwitchRow
import com.mdgemu.ui.components.ValueRow
import com.mdgemu.ui.theme.MdgTheme
import com.mdgemu.ui.theme.spacing

private val sampleGame = GameEntry(
    name = "Madagascar",
    relativeExe = "Game/Game.exe",
    folderLabel = "Madagascar",
)

@Preview(name = "Material 3 Expressive — claro", widthDp = 390, heightDp = 844)
@Composable
private fun ComponentsPreviewLight() {
    MdgTheme(AppSettings(themeMode = ThemeMode.LIGHT, dynamicColor = false)) {
        Surface(color = MaterialTheme.colorScheme.background) {
            Column(Modifier.padding(MaterialTheme.spacing.xl), verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg)) {
                AppLogo()
                // Largura da capa no preview (dimensao de componente, nao espacamento).
                GameCover(sampleGame, Modifier.width(180.dp))
                InfoPill("JIT · 720p")
                RestartBadge()
                LoadingState("Procurando jogos…")
            }
        }
    }
}

@Preview(name = "Settings — escuro", widthDp = 390, heightDp = 844)
@Composable
private fun SettingsPreviewDark() {
    MdgTheme(
        AppSettings(themeMode = ThemeMode.DARK, dynamicColor = false),
    ) {
        Surface(color = MaterialTheme.colorScheme.background) {
            Column(Modifier.padding(MaterialTheme.spacing.xl), verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xl)) {
                SectionCard(title = "Aparência") {
                    SwitchRow(
                        title = "Cor dinâmica",
                        summary = "Extrai as cores do papel de parede.",
                        checked = true,
                        onCheckedChange = {},
                    )
                    SettingsDivider()
                    ValueRow(
                        title = "Tema",
                        value = "AMOLED",
                        onClick = {},
                    )
                }
                EmptyState(
                    icon = androidx.compose.material.icons.Icons.Filled.Info,
                    title = "Nada por aqui",
                    body = "Estado vazio de exemplo para conferir hierarquia e contraste.",
                )
            }
        }
    }
}

@Preview(name = "Controles — AMOLED", widthDp = 700, heightDp = 390)
@Composable
private fun GamepadPreview() {
    MdgTheme(
        AppSettings(themeMode = ThemeMode.AMOLED, dynamicColor = false),
    ) {
        Surface(color = MaterialTheme.colorScheme.background) {
            GamepadOverlay(
                settings = EffectiveSettings(
                    cpuMode = CpuMode.JIT,
                    fpsLimit = 60,
                    resolution = Resolution.NATIVE,
                    touchScale = 1f,
                    touchOpacity = 0.6f,
                    leftHanded = false,
                    haptics = false,
                    showFps = true,
                ),
                onInput = { _, _ -> },
                // Largura do preview do gamepad (dimensao de componente, nao espacamento).
                modifier = Modifier.width(640.dp).padding(MaterialTheme.spacing.sm),
            )
        }
    }
}
