// Espaçamento do MDG Emu — âncora Material You (ver DESIGN_RULES.md).
// Escala em grade de 4dp, exposta via CompositionLocal como
// MaterialTheme.spacing. Nenhum literal .dp de espaçamento/padding pode
// aparecer fora deste arquivo — use MaterialTheme.spacing.*.
// Exceções documentadas (não são espaçamento, ficam como literais com
// comentário no local): tamanhos de ícone da tabela do Material 3 (18/20/24dp),
// dimensões de componentes da especificação (48dp de alvo de toque, 56dp de
// FAB/indicador), elevações (1/6dp), larguras de borda (1/1.5dp) e a geometria
// calculada do overlay de gamepad (tamanho base 54dp × escala do usuário).

package com.mdgemu.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

data class Spacing(
    val xs: Dp = 4.dp,
    val sm: Dp = 8.dp,
    val md: Dp = 12.dp,
    val lg: Dp = 16.dp,
    val xl: Dp = 20.dp,
    val xxl: Dp = 24.dp,
    val xxxl: Dp = 32.dp,
    // Alvo mínimo de toque (Material 3, 48dp). Não é espaçamento: é a
    // dimensão mínima de um componente interativo.
    val touchTarget: Dp = 48.dp,
    // Espaçamento de seção (telas e blocos de nível superior).
    val sectionSm: Dp = 32.dp,
    val sectionMd: Dp = 48.dp,
    val sectionLg: Dp = 64.dp,
    // Folga inferior de listas acima da barra de navegação (96dp: barra +
    // respiro). Sem ele, o último item ficaria colado na barra.
    val sectionXl: Dp = 96.dp,
)

val LocalSpacing = staticCompositionLocalOf { Spacing() }

// Extension on MaterialTheme so callsites read: MaterialTheme.spacing.md
val MaterialTheme.spacing: Spacing
    @Composable
    @ReadOnlyComposable
    get() = LocalSpacing.current
