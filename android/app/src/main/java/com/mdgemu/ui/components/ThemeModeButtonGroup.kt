package com.mdgemu.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.ButtonGroup
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import com.mdgemu.R
import com.mdgemu.data.ThemeMode
import com.mdgemu.ui.theme.spacing

/**
 * Seletor de modo de tema (Sistema / Claro / Escuro / AMOLED), usado pelo
 * onboarding e pela categoria Aparência das Configurações. Antes vivia em
 * `OnboardingScreen.kt`, onde um agente procurando o seletor não o achava.
 *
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
