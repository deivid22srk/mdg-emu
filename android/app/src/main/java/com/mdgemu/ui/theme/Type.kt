// Tipografia do MDG Emu — âncora Material You (ver DESIGN_RULES.md).
// A fonte do sistema no Android 14+ é o Roboto Flex via FontFamily.Default;
// nenhuma fonte customizada é declarada. A escala de tipos é a do Material 3
// Expressive: os papéis display/headline/title/label usam as variantes
// "emphasized" do material3 1.5.0 (mais peso e presença nos títulos), e o
// corpo mantém os estilos padrão. Nenhum TextStyle/fontSize inline pode
// aparecer fora deste arquivo — use MaterialTheme.typography.*.

package com.mdgemu.ui.theme

import androidx.compose.material3.Typography
import androidx.compose.ui.text.font.FontFamily

// ─── FontFamily ─────────────────────────────────────────────────────────────
// Roboto Flex via sistema (Android 14+). Mono para contadores/logs do HUD.
val DisplayFamily: FontFamily = FontFamily.Default
val BodyFamily: FontFamily = FontFamily.Default
val MonoFamily: FontFamily = FontFamily.Monospace

// ─── Escala de tipos do Material 3 Expressive ───────────────────────────────
// Constante, criada uma vez (antes era realocada a cada recomposição do
// MdgTheme). Os papéis de corpo (bodyLarge/bodyMedium/bodySmall) ficam com
// os estilos padrão do Material 3; os demais usam as variantes emphasized.
val MdgTypography: Typography = Typography().let { base ->
    base.copy(
        displayLarge = base.displayLargeEmphasized,
        displayMedium = base.displayMediumEmphasized,
        displaySmall = base.displaySmallEmphasized,
        headlineLarge = base.headlineLargeEmphasized,
        headlineMedium = base.headlineMediumEmphasized,
        headlineSmall = base.headlineSmallEmphasized,
        titleLarge = base.titleLargeEmphasized,
        titleMedium = base.titleMediumEmphasized,
        titleSmall = base.titleSmallEmphasized,
        labelLarge = base.labelLargeEmphasized,
        labelMedium = base.labelMediumEmphasized,
        labelSmall = base.labelSmallEmphasized,
    )
}
