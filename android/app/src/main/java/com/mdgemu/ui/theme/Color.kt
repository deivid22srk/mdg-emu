// Tokens de cor do MDG Emu — âncora Material You (ver DESIGN_RULES.md).
// Semente da marca: #6750A4 (baseline do Material 3). Os papéis que o tema
// antigo já populava mantêm os mesmos valores; os papéis que faltavam foram
// preenchidos com os valores baseline do Material 3 para essa semente (os
// mesmos que o lightColorScheme()/darkColorScheme() usam por padrão), então
// a aparência não muda. Nenhum literal Color(0xFF...) pode aparecer fora
// deste arquivo.

package com.mdgemu.ui.theme

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.expressiveLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.ui.graphics.Color

/** Semente da marca (Material 3 baseline). */
val BrandSeed = Color(0xFF6750A4)

/** Papel da tela de pausa (claro/escuro) — tokens do efeito de papel. */
val PaperLight = Color(0xFFF4EBDC)
val PaperDark = Color(0xFF231F1A)

val LightColors = lightColorScheme(
    primary = BrandSeed,
    onPrimary = Color.White,
    primaryContainer = Color(0xFFEADDFF),
    onPrimaryContainer = Color(0xFF21005D),
    inversePrimary = Color(0xFFD0BCFF),

    secondary = Color(0xFF625B71),
    onSecondary = Color.White,
    secondaryContainer = Color(0xFFE8DEF8),
    onSecondaryContainer = Color(0xFF1D192B),

    tertiary = Color(0xFF7D5260),
    onTertiary = Color.White,
    tertiaryContainer = Color(0xFFFFD8E4),
    onTertiaryContainer = Color(0xFF31111D),

    background = Color(0xFFFFFBFE),
    onBackground = Color(0xFF1C1B1F),

    surface = Color(0xFFFFFBFE),
    onSurface = Color(0xFF1C1B1F),
    surfaceVariant = Color(0xFFE7E0EC),
    onSurfaceVariant = Color(0xFF49454F),
    surfaceTint = BrandSeed,
    surfaceDim = Color(0xFFDED8E1),
    surfaceBright = Color(0xFFFFFBFE),
    surfaceContainerLowest = Color.White,
    surfaceContainerLow = Color(0xFFF7F2FA),
    surfaceContainer = Color(0xFFF3EDF7),
    surfaceContainerHigh = Color(0xFFECE6F0),
    surfaceContainerHighest = Color(0xFFE6E0E9),
    inverseSurface = Color(0xFF322F35),
    inverseOnSurface = Color(0xFFF5EFF7),

    error = Color(0xFFB3261E),
    onError = Color.White,
    errorContainer = Color(0xFFF9DEDC),
    onErrorContainer = Color(0xFF410E0B),

    outline = Color(0xFF79747E),
    outlineVariant = Color(0xFFCAC4D0),
    scrim = Color.Black,
)

val DarkColors = darkColorScheme(
    primary = Color(0xFFD0BCFF),
    onPrimary = Color(0xFF381E72),
    primaryContainer = Color(0xFF4F378B),
    onPrimaryContainer = Color(0xFFEADDFF),
    inversePrimary = BrandSeed,

    secondary = Color(0xFFCCC2DC),
    onSecondary = Color(0xFF332D41),
    secondaryContainer = Color(0xFF4A4458),
    onSecondaryContainer = Color(0xFFE8DEF8),

    tertiary = Color(0xFFEFB8C8),
    onTertiary = Color(0xFF492532),
    tertiaryContainer = Color(0xFF633B48),
    onTertiaryContainer = Color(0xFFFFD8E4),

    background = Color(0xFF141218),
    onBackground = Color(0xFFE6E1E5),

    surface = Color(0xFF141218),
    onSurface = Color(0xFFE6E1E5),
    surfaceVariant = Color(0xFF49454F),
    onSurfaceVariant = Color(0xFFCAC4D0),
    surfaceTint = Color(0xFFD0BCFF),
    surfaceDim = Color(0xFF141218),
    surfaceBright = Color(0xFF3B383E),
    surfaceContainerLowest = Color(0xFF0F0D13),
    surfaceContainerLow = Color(0xFF1D1B20),
    surfaceContainer = Color(0xFF211F26),
    surfaceContainerHigh = Color(0xFF2B2930),
    surfaceContainerHighest = Color(0xFF36343B),
    inverseSurface = Color(0xFFE6E1E5),
    inverseOnSurface = Color(0xFF322F35),

    error = Color(0xFFF2B8B5),
    onError = Color(0xFF601410),
    errorContainer = Color(0xFF8C1D18),
    onErrorContainer = Color(0xFFF9DEDC),

    outline = Color(0xFF938F99),
    outlineVariant = Color(0xFF49454F),
    scrim = Color.Black,
)

/**
 * Cor de "atenção" (ex.: o texto "Pausado" na pílula de stats do jogo).
 * O Material 3 não tem papel de warning; este é um token semântico do app,
 * documentado aqui e não um literal solto. O valor é o mesmo nos dois temas
 * porque a pílula do HUD fica sempre sobre a superfície preta do jogo.
 */
val ColorScheme.warning: Color
    get() = Color(0xFFFFD54F)

/** Papéis que o AMOLED zera para preto puro; o resto mantém a paleta. */
fun ColorScheme.amoled(): ColorScheme = copy(
    background = Color.Black,
    surface = Color.Black,
    surfaceDim = Color.Black,
    surfaceContainerLowest = Color.Black,
    surfaceContainerLow = Color(0xFF0B0A0E),
    surfaceContainer = Color(0xFF121016),
    surfaceContainerHigh = Color(0xFF1A171F),
    surfaceContainerHighest = Color(0xFF221F27),
    onBackground = Color(0xFFE6E1E5),
    onSurface = Color(0xFFE6E1E5),
)

/**
 * `expressiveLightColorScheme` só existe na variante clara; os papéis que ele
 * sobrescreve são aplicados sobre a semente estática para manter o fallback
 * coerente no Android < 12.
 */
fun ColorScheme.expressiveContainerFallback(): ColorScheme {
    val expressive = expressiveLightColorScheme()
    return copy(
        onPrimaryContainer = expressive.onPrimaryContainer,
        onSecondaryContainer = expressive.onSecondaryContainer,
        onTertiaryContainer = expressive.onTertiaryContainer,
        onErrorContainer = expressive.onErrorContainer,
    )
}
