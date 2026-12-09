package com.mdgemu.ui.theme

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalContext
import com.mdgemu.data.AppSettings
import com.mdgemu.data.ThemeMode

/** `true` quando o AMOLED preto está ativo (usado por superfícies do jogo). */
val LocalAmoled = staticCompositionLocalOf { false }

@Immutable
data class ThemeState(val isDark: Boolean, val isAmoled: Boolean)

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
                themeState.isDark -> androidx.compose.material3.dynamicDarkColorScheme(context)
            settings.dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S ->
                androidx.compose.material3.dynamicLightColorScheme(context)
            themeState.isDark -> DarkColors
            else -> LightColors.expressiveContainerFallback()
        }
        if (themeState.isAmoled) base.amoled() else base
    }

    MaterialExpressiveTheme(
        colorScheme = scheme,
        motionScheme = MotionScheme.expressive(),
        typography = MdgTypography,
        shapes = MdgShapes,
    ) {
        CompositionLocalProvider(
            LocalSpacing provides Spacing(),
            LocalAmoled provides themeState.isAmoled,
        ) {
            content()
        }
    }
}
