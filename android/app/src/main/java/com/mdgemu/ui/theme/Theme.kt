package com.mdgemu.ui.theme

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.expressiveLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ThemeMode

/** `true` quando o AMOLED preto está ativo (usado por superfícies do jogo). */
val LocalAmoled = staticCompositionLocalOf { false }

@Immutable
data class ThemeState(val isDark: Boolean, val isAmoled: Boolean)

private val Seed = Color(0xFF6750A4)
private val SeedLight: ColorScheme = lightColorScheme(
    primary = Seed,
    onPrimary = Color.White,
    primaryContainer = Color(0xFFEADDFF),
    onPrimaryContainer = Color(0xFF21005D),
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
)

private val SeedDark: ColorScheme = darkColorScheme(
    primary = Color(0xFFD0BCFF),
    onPrimary = Color(0xFF381E72),
    primaryContainer = Color(0xFF4F378B),
    onPrimaryContainer = Color(0xFFEADDFF),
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
)

/** Papéis que o AMOLED zera para preto puro; o resto mantém a paleta. */
private fun ColorScheme.amoled(): ColorScheme = copy(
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

@Composable
fun rememberThemeState(settings: AppSettings): ThemeState {
    val systemDark = isSystemInDarkTheme()
    val isDark = when (settings.themeMode) {
        ThemeMode.SYSTEM -> systemDark
        ThemeMode.LIGHT -> false
        ThemeMode.DARK, ThemeMode.AMOLED -> true
    }
    return remember(settings.themeMode, systemDark) {
        ThemeState(isDark = isDark, isAmoled = settings.themeMode == ThemeMode.AMOLED)
    }
}

/** Tipografia e formas do tema: constantes, criadas uma vez (antes eram
 * realocadas a cada recomposição do `MdgTheme`). */
private val mdgTypography: Typography = Typography().let { base ->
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

private val mdgShapes = Shapes(
    extraSmall = androidx.compose.foundation.shape.RoundedCornerShape(6.dp),
    small = androidx.compose.foundation.shape.RoundedCornerShape(10.dp),
    medium = androidx.compose.foundation.shape.RoundedCornerShape(16.dp),
    large = androidx.compose.foundation.shape.RoundedCornerShape(22.dp),
    largeIncreased = androidx.compose.foundation.shape.RoundedCornerShape(28.dp),
    extraLarge = androidx.compose.foundation.shape.RoundedCornerShape(32.dp),
    extraLargeIncreased = androidx.compose.foundation.shape.RoundedCornerShape(38.dp),
    extraExtraLarge = androidx.compose.foundation.shape.RoundedCornerShape(44.dp),
)

@Composable
fun MdgTheme(settings: AppSettings, content: @Composable () -> Unit) {
    val themeState = rememberThemeState(settings)
    val context = LocalContext.current
    val supportsDynamic = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S

    val scheme = remember(
        themeState.isDark,
        themeState.isAmoled,
        settings.dynamicColor,
        supportsDynamic,
    ) {
        val base = when {
            settings.dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
                themeState.isDark -> dynamicDarkColorScheme(context)
            settings.dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S ->
                dynamicLightColorScheme(context)
            themeState.isDark -> SeedDark
            else -> SeedLight.ifBlankRoleFallback()
        }
        if (themeState.isAmoled) base.amoled() else base
    }

    val typography = mdgTypography
    val shapes = mdgShapes

    MaterialExpressiveTheme(
        colorScheme = scheme,
        motionScheme = MotionScheme.expressive(),
        typography = typography,
        shapes = shapes,
    ) {
        CompositionLocalProvider(LocalAmoled provides themeState.isAmoled) {
            content()
        }
    }
}

/**
 * `expressiveLightColorScheme` só existe na variante clara; os papéis que ele
 * sobrescreve são aplicados sobre a semente estática para manter o fallback
 * coerente no Android < 12.
 */
private fun ColorScheme.ifBlankRoleFallback(): ColorScheme {
    val expressive = expressiveLightColorScheme()
    return copy(
        onPrimaryContainer = expressive.onPrimaryContainer,
        onSecondaryContainer = expressive.onSecondaryContainer,
        onTertiaryContainer = expressive.onTertiaryContainer,
        onErrorContainer = expressive.onErrorContainer,
    )
}
