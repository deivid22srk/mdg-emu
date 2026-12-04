package com.mdgemu.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationItemIconPosition
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ShortNavigationBar
import androidx.compose.material3.ShortNavigationBarItem
import androidx.compose.material3.Text
import androidx.compose.material3.WideNavigationRail
import androidx.compose.material3.WideNavigationRailItem
import androidx.compose.material3.rememberWideNavigationRailState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import com.mdgemu.AppViewModel
import com.mdgemu.R
import com.mdgemu.data.AppSettings
import com.mdgemu.ui.components.AppLogo
import com.mdgemu.ui.components.LoadingState
import com.mdgemu.ui.screens.AboutScreen
import com.mdgemu.ui.screens.ControlsScreen
import com.mdgemu.ui.screens.DetailsScreen
import com.mdgemu.ui.screens.FavoritesNotAvailableScreen
import com.mdgemu.ui.screens.FoldersScreen
import com.mdgemu.ui.screens.GameScreen
import com.mdgemu.ui.screens.GameSettingsScreen
import com.mdgemu.ui.screens.LibraryScreen
import com.mdgemu.ui.screens.OnboardingScreen
import com.mdgemu.ui.screens.SavesScreen
import com.mdgemu.ui.screens.SettingsScreen

object Routes {
    const val LIBRARY = "library"
    const val DETAILS = "details"
    const val SETTINGS = "settings"
    const val GAME_SETTINGS = "game_settings"
    const val CONTROLS = "controls"
    const val FOLDERS = "folders"
    const val SAVES = "saves"
    const val ABOUT = "about"
    const val GAME = "game"
    const val FAVORITES = "favorites"
}

private data class TopDestination(
    val route: String,
    val labelRes: Int,
    val icon: androidx.compose.ui.graphics.vector.ImageVector,
)

private val topDestinations = listOf(
    TopDestination(Routes.LIBRARY, R.string.nav_library, Icons.Filled.Home),
    TopDestination(Routes.FOLDERS, R.string.nav_folders, Icons.Filled.Folder),
    TopDestination(Routes.CONTROLS, R.string.nav_controls, Icons.Filled.Tune),
    TopDestination(Routes.SETTINGS, R.string.nav_settings, Icons.Filled.Settings),
)

@Composable
fun MdgApp(
    viewModel: AppViewModel,
    onGameMode: (Boolean) -> Unit,
) {
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    if (!settings.loaded) {
        BootScreen()
        return
    }
    if (!settings.onboardingDone) {
        OnboardingScreen(
            settings = settings,
            viewModel = viewModel,
            onFinished = { viewModel.setOnboardingDone(true) },
        )
    } else {
        MainShell(settings, viewModel, onGameMode)
    }
}

@Composable
private fun BootScreen() {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            AppLogo(contentDescription = stringResource(R.string.app_name))
            LinearWavyProgressIndicator(Modifier.width(160.dp).padding(top = 24.dp))
        }
    }
}

@Composable
private fun MainShell(
    settings: AppSettings,
    viewModel: AppViewModel,
    onGameMode: (Boolean) -> Unit,
) {
    val navController = rememberNavController()
    val backStack by navController.currentBackStackEntryAsState()
    val route = backStack?.destination?.route ?: Routes.LIBRARY
    val isTop = topDestinations.any { it.route == route }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val expanded = maxWidth >= 600.dp
        val wide = maxWidth >= 840.dp
        Scaffold(
            contentWindowInsets = WindowInsets(0, 0, 0, 0),
            containerColor = MaterialTheme.colorScheme.background,
            bottomBar = {
                if (!expanded && isTop) {
                    ShortNavigationBar {
                        topDestinations.forEach { destination ->
                            ShortNavigationBarItem(
                                selected = route == destination.route,
                                onClick = { navController.navigateTop(destination.route) },
                                icon = {
                                    Icon(destination.icon, contentDescription = null)
                                },
                                label = { Text(stringResource(destination.labelRes)) },
                            )
                        }
                    }
                }
            },
        ) { inner ->
            Row(Modifier.fillMaxSize().padding(inner)) {
                if (expanded && isTop) {
                    val railState = rememberWideNavigationRailState()
                    WideNavigationRail(
                        state = railState,
                        header = {
                            AppLogo(
                                modifier = Modifier.padding(12.dp).size(56.dp),
                                contentDescription = stringResource(R.string.app_name),
                            )
                        },
                    ) {
                        topDestinations.forEach { destination ->
                            WideNavigationRailItem(
                                selected = route == destination.route,
                                onClick = { navController.navigateTop(destination.route) },
                                icon = {
                                    Icon(destination.icon, contentDescription = null)
                                },
                                label = { Text(stringResource(destination.labelRes)) },
                                railExpanded = false,
                                iconPosition = NavigationItemIconPosition.Top,
                            )
                        }
                    }
                }
                val navModifier = Modifier.fillMaxSize()
                NavHost(
                    navController = navController,
                    startDestination = Routes.LIBRARY,
                    modifier = navModifier,
                ) {
                    composable(Routes.LIBRARY) {
                        LibraryScreen(
                            viewModel = viewModel,
                            wide = wide,
                            onOpenGame = { game ->
                                viewModel.selectGame(game)
                                navController.navigate(Routes.DETAILS)
                            },
                            onOpenSettings = { navController.navigateTop(Routes.SETTINGS) },
                            onOpenFolders = { navController.navigateTop(Routes.FOLDERS) },
                            onOpenControls = { navController.navigateTop(Routes.CONTROLS) },
                        )
                    }
                    composable(
                        Routes.DETAILS,
                        enterTransition = {
                            androidx.compose.animation.scaleIn(initialScale = 0.94f) +
                                androidx.compose.animation.fadeIn()
                        },
                        exitTransition = {
                            androidx.compose.animation.scaleOut(targetScale = 1.02f) +
                                androidx.compose.animation.fadeOut()
                        },
                    ) {
                        DetailsScreen(
                            viewModel = viewModel,
                            wide = wide,
                            onBack = { navController.popBackStack() },
                            onPlay = { game ->
                                viewModel.prepareGame(game)
                                navController.navigate(Routes.GAME)
                            },
                            onOpenGameSettings = { navController.navigate(Routes.GAME_SETTINGS) },
                            onOpenControls = { navController.navigate(Routes.CONTROLS) },
                            onOpenSaves = { navController.navigate(Routes.SAVES) },
                            onOpenFolders = { navController.navigateTop(Routes.FOLDERS) },
                        )
                    }
                    composable(Routes.GAME_SETTINGS) {
                        GameSettingsScreen(
                            viewModel = viewModel,
                            onBack = { navController.popBackStack() },
                        )
                    }
                    composable(Routes.SETTINGS) {
                        SettingsScreen(
                            viewModel = viewModel,
                            onOpenAbout = { navController.navigate(Routes.ABOUT) },
                            onOpenFolders = { navController.navigateTop(Routes.FOLDERS) },
                            onOpenControls = { navController.navigateTop(Routes.CONTROLS) },
                        )
                    }
                    composable(Routes.CONTROLS) {
                        ControlsScreen(
                            viewModel = viewModel,
                            onBack = {
                                if (!navController.popBackStack()) {
                                    navController.navigateTop(Routes.LIBRARY)
                                }
                            },
                        )
                    }
                    composable(Routes.FOLDERS) {
                        FoldersScreen(
                            viewModel = viewModel,
                            onBack = {
                                if (!navController.popBackStack()) {
                                    navController.navigateTop(Routes.LIBRARY)
                                }
                            },
                        )
                    }
                    composable(Routes.SAVES) {
                        SavesScreen(onBack = { navController.popBackStack() })
                    }
                    composable(Routes.ABOUT) {
                        AboutScreen(onBack = { navController.popBackStack() })
                    }
                    composable(Routes.FAVORITES) {
                        FavoritesNotAvailableScreen(onBack = { navController.popBackStack() })
                    }
                    composable(
                        Routes.GAME,
                        enterTransition = {
                            androidx.compose.animation.scaleIn(initialScale = 0.90f) +
                                androidx.compose.animation.fadeIn()
                        },
                        exitTransition = {
                            androidx.compose.animation.scaleOut(targetScale = 1.03f) +
                                androidx.compose.animation.fadeOut()
                        },
                    ) {
                        GameScreen(
                            viewModel = viewModel,
                            onGameMode = onGameMode,
                            onExit = {
                                if (!navController.popBackStack()) {
                                    navController.navigateTop(Routes.LIBRARY)
                                }
                            },
                        )
                    }
                }
            }
        }
    }
}

private fun NavController.navigateTop(route: String) {
    navigate(route) {
        popUpTo(Routes.LIBRARY) {
            saveState = true
        }
        launchSingleTop = true
        restoreState = true
    }
}

/** Placeholder honesto para uma rota que não deve existir na navegação. */
@Composable
fun LegacyRouteNotice(onBack: () -> Unit) {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text(stringResource(R.string.app_name))
            androidx.compose.material3.Button(onClick = onBack) {
                Text(stringResource(R.string.action_back))
            }
        }
    }
}
