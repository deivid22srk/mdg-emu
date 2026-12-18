@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.mdgemu.ui

import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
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
import androidx.compose.material.icons.filled.Settings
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
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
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
import com.mdgemu.data.UpdateChecker
import com.mdgemu.data.UpdateInfo
import com.mdgemu.ui.components.AppLogo
import com.mdgemu.ui.components.UpdateDialog
import com.mdgemu.ui.components.UpdateDismissal
import com.mdgemu.ui.screens.AboutScreen
import com.mdgemu.ui.screens.ControlEditorScreen
import com.mdgemu.ui.screens.ControlElementScreen
import com.mdgemu.ui.screens.ControlProfilesScreen
import com.mdgemu.ui.screens.ControlsScreen
import com.mdgemu.ui.screens.DetailsScreen
import com.mdgemu.ui.screens.FoldersScreen
import com.mdgemu.ui.screens.GameScreen
import com.mdgemu.ui.screens.ConvertScreen
import com.mdgemu.ui.screens.GameSettingsScreen
import com.mdgemu.ui.screens.LibraryScreen
import com.mdgemu.ui.screens.OnboardingScreen
import com.mdgemu.ui.screens.PhysicalGamepadScreen
import com.mdgemu.ui.screens.SavesScreen
import com.mdgemu.ui.screens.SettingsCategory
import com.mdgemu.ui.screens.SettingsCategoryScreen
import com.mdgemu.ui.screens.SettingsScreen
import com.mdgemu.ui.screens.withDefaultElements
import com.mdgemu.ui.screens.withElement
import com.mdgemu.ui.screens.withoutElement
import com.mdgemu.ui.theme.spacing

object Routes {
    const val LIBRARY = "library"
    const val DETAILS = "details"
    const val SETTINGS = "settings"
    const val GAME_SETTINGS = "game_settings"
    const val CONVERT = "convert"
    const val CONTROLS = "controls"
    const val CONTROL_PROFILES = "controlProfiles"
    const val PHYSICAL_GAMEPAD = "physical_gamepad"
    const val FOLDERS = "folders"
    const val SAVES = "saves"
    const val ABOUT = "about"
    const val GAME = "game"
    const val CONTROL_EDITOR = "controlEditor/{profileId}"
    const val CONTROL_ELEMENT = "controlElement/{profileId}/{elementId}"

    /** Rota de uma categoria de Configurações, ex.: `settings/appearance`. */
    fun settingsCategory(segment: String) = "$SETTINGS/$segment"

    /** Rota do editor de um perfil, ex.: `controlEditor/abc`. */
    fun controlEditor(profileId: String) = "controlEditor/$profileId"

    /** Rota da tela de um controle, ex.: `controlElement/abc/el-1`. */
    fun controlElement(profileId: String, elementId: String) =
        "controlElement/$profileId/$elementId"
}

@Immutable
private data class TopDestination(
    val route: String,
    val labelRes: Int,
    val icon: androidx.compose.ui.graphics.vector.ImageVector,
)

private val topDestinations = listOf(
    TopDestination(Routes.LIBRARY, R.string.nav_library, Icons.Filled.Home),
    TopDestination(Routes.SETTINGS, R.string.nav_settings, Icons.Filled.Settings),
)

// Transições globais leves: fade curto + deslize discreto, com durações e
// easing dos tokens do Material 3 (Short3 = 200ms, Short4 = 300ms,
// easing padrão = CubicBezier(0.2, 0.0, 0.0, 1.0)).
//
// NOTA: `androidx.compose.material3.tokens.MotionTokens` é `internal` na
// material3 1.5.0 — não dá para importar do app, nem com @OptIn. Os valores
// abaixo SÃO os valores dos tokens (verificados na documentação do M3),
// então o comportamento é idêntico ao que o MotionTokens daria. As telas
// de detalhes e do jogo mantêm as transições próprias (scale/fade)
// declaradas abaixo.
//
// Regra de simetria: cada transição de volta é o espelho exato da ida.
// Rodada 5 (achado V-01 do crítico, evidência em vídeo): o crossfade de
// telas inteiras (fadeIn/fadeOut nos dois lados + deslize de width/24)
// mostrava DOIS layouts a ~50% de alpha durante toda navegação — dois
// títulos gigantes e duas setas sobrepostos, como bug na gravação. Agora a
// tela entrante é OPACA desde o primeiro frame e cobre a anterior (desliza
// da borda inteira); a antiga recua 1/4 e some rápido atrás dela. Ao
// voltar, a atual sai inteira para a direita por cima e a anterior retorna
// da esquerda — sem nenhum instante com dois layouts legíveis.

// Durações dos tokens M3 (MotionTokens.DurationShort3/Short4).
private const val DURATION_SHORT_3 = 200
private const val DURATION_SHORT_4 = 300

// Easing padrão do M3 (MotionTokens.EasingStandardCubicBezier).
private val EASING_STANDARD = androidx.compose.animation.core.CubicBezierEasing(0.2f, 0.0f, 0.0f, 1.0f)

private fun defaultEnterTransition(): EnterTransition =
    slideInHorizontally(tween(durationMillis = DURATION_SHORT_4, easing = EASING_STANDARD)) { width -> width }

private fun defaultExitTransition(): ExitTransition =
    fadeOut(tween(durationMillis = DURATION_SHORT_3, easing = EASING_STANDARD)) +
        slideOutHorizontally(tween(durationMillis = DURATION_SHORT_4, easing = EASING_STANDARD)) { width -> -width / 4 }

private fun defaultPopEnterTransition(): EnterTransition =
    slideInHorizontally(tween(durationMillis = DURATION_SHORT_4, easing = EASING_STANDARD)) { width -> -width / 4 }

private fun defaultPopExitTransition(): ExitTransition =
    slideOutHorizontally(tween(durationMillis = DURATION_SHORT_4, easing = EASING_STANDARD)) { width -> width }

@Composable
fun MdgApp(
    viewModel: AppViewModel,
    onGameMode: (Boolean) -> Unit,
    onEditorMode: (Boolean) -> Unit,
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
        MainShell(viewModel, onGameMode, onEditorMode)
    }
}

@Composable
private fun BootScreen() {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            AppLogo(contentDescription = stringResource(R.string.app_name))
            LinearWavyProgressIndicator(Modifier.width(160.dp).padding(top = MaterialTheme.spacing.xxl)) // width 160dp: largura do indicador de boot (dimensão de componente, não espaçamento).
        }
    }
}

@Composable
private fun MainShell(
    viewModel: AppViewModel,
    onGameMode: (Boolean) -> Unit,
    onEditorMode: (Boolean) -> Unit,
) {
    val navController = rememberNavController()
    val backStack by navController.currentBackStackEntryAsState()
    val route = backStack?.destination?.route ?: Routes.LIBRARY
    val isTop = topDestinations.any { it.route == route }
    // Editor de controles (editor + tela do controle, que abre por cima
    // dele): trava em paisagem enquanto a rota está no fluxo do editor e
    // volta a retrato ao sair. A rota do jogo não passa por aqui — lá quem
    // manda na orientação é o modo jogo (GameScreen via onGameMode); as
    // duas flags se somam na MainActivity, sem briga.
    val isEditorRoute = route == Routes.CONTROL_EDITOR || route == Routes.CONTROL_ELEMENT
    LaunchedEffect(isEditorRoute) { onEditorMode(isEditorRoute) }
    // Estado do rail fora do `if (expanded)`: o remember não pode sumir e
    // reaparecer quando a largura cruza 840dp (perderia o estado).
    val railState = rememberWideNavigationRailState()

    // Verificação de atualização: uma vez por abertura do app, contra as
    // releases vX.Y.Z do GitHub. Silenciosa em qualquer falha; o diálogo
    // não aparece sobre o jogo nem repete para uma versão já dispensada.
    val context = LocalContext.current
    var availableUpdate by remember { mutableStateOf<UpdateInfo?>(null) }
    LaunchedEffect(Unit) {
        val current = runCatching {
            context.packageManager.getPackageInfo(context.packageName, 0).versionName
        }.getOrNull() ?: return@LaunchedEffect
        val update = UpdateChecker.check(current) ?: return@LaunchedEffect
        if (update.version != UpdateDismissal.dismissedVersion(context)) {
            availableUpdate = update
        }
    }
    availableUpdate?.takeIf { route != Routes.GAME }?.let { update ->
        UpdateDialog(
            update = update,
            onDismiss = {
                UpdateDismissal.dismiss(context, update.version)
                availableUpdate = null
            },
        )
    }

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
                            key(destination.route) {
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
                }
            },
        ) { inner ->
            Row(Modifier.fillMaxSize().padding(inner)) {
                if (expanded && isTop) {
                    WideNavigationRail(
                        state = railState,
                        header = {
                            AppLogo(
                                modifier = Modifier.padding(MaterialTheme.spacing.md).size(56.dp), // size 56dp: logo no rail (dimensão de componente, não espaçamento).
                                contentDescription = stringResource(R.string.app_name),
                            )
                        },
                    ) {
                        topDestinations.forEach { destination ->
                            key(destination.route) {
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
                }
                val navModifier = Modifier.weight(1f).fillMaxSize()
                NavHost(
                    navController = navController,
                    startDestination = Routes.LIBRARY,
                    modifier = navModifier,
                    enterTransition = { defaultEnterTransition() },
                    exitTransition = { defaultExitTransition() },
                    popEnterTransition = { defaultPopEnterTransition() },
                    popExitTransition = { defaultPopExitTransition() },
                ) {
                    composable(Routes.LIBRARY) {
                        LibraryScreen(
                            viewModel = viewModel,
                            wide = wide,
                            onOpenGame = { game ->
                                viewModel.selectGame(game)
                                // launchSingleTop: sem ele, tocar em dois
                                // jogos empilha dois DETAILS; voltar
                                // passaria por um DETAILS velho.
                                navController.navigate(Routes.DETAILS) {
                                    launchSingleTop = true
                                }
                            },
                            onOpenSettings = { navController.navigateTop(Routes.SETTINGS) },
                            onOpenFolders = { navController.navigateTop(Routes.FOLDERS) },
                            onOpenControls = { navController.navigateTop(Routes.CONTROLS) },
                            onConvert = { item ->
                                viewModel.requestConvert(item)
                                navController.navigate(Routes.CONVERT) {
                                    launchSingleTop = true
                                }
                            },
                        )
                    }
                    composable(
                        Routes.DETAILS,
                        enterTransition = {
                            scaleIn(initialScale = 0.94f) + fadeIn()
                        },
                        exitTransition = {
                            scaleOut(targetScale = 1.02f) + fadeOut()
                        },
                        popEnterTransition = {
                            scaleIn(initialScale = 1.02f) + fadeIn()
                        },
                        popExitTransition = {
                            scaleOut(targetScale = 0.94f) + fadeOut()
                        },
                    ) {
                        DetailsScreen(
                            viewModel = viewModel,
                            wide = wide,
                            onBack = { navController.popBackStack() },
                            onPlay = { game ->
                                viewModel.prepareGame(game)
                                navController.navigate(Routes.GAME) {
                                    launchSingleTop = true
                                }
                            },
                            onOpenGameSettings = {
                                navController.navigate(Routes.GAME_SETTINGS) {
                                    launchSingleTop = true
                                }
                            },
                            onOpenControls = {
                                navController.navigate(Routes.CONTROLS) {
                                    launchSingleTop = true
                                }
                            },
                            onOpenSaves = {
                                navController.navigate(Routes.SAVES) {
                                    launchSingleTop = true
                                }
                            },
                            onOpenFolders = { navController.navigateTop(Routes.FOLDERS) },
                        )
                    }
                    composable(Routes.GAME_SETTINGS) {
                        GameSettingsScreen(
                            viewModel = viewModel,
                            onBack = { navController.popBackStack() },
                        )
                    }
                    composable(Routes.CONVERT) {
                        ConvertScreen(
                            viewModel = viewModel,
                            onBack = { navController.popBackStack() },
                        )
                    }
                    composable(Routes.SETTINGS) {
                        SettingsScreen(
                            onOpenCategory = { category ->
                                navController.navigate(Routes.settingsCategory(category.segment)) {
                                    launchSingleTop = true
                                }
                            },
                        )
                    }
                    SettingsCategory.entries.forEach { category ->
                        composable(Routes.settingsCategory(category.segment)) {
                            SettingsCategoryScreen(
                                viewModel = viewModel,
                                category = category,
                                onBack = {
                                    if (!navController.popBackStack()) {
                                        navController.navigateTop(Routes.SETTINGS)
                                    }
                                },
                                onOpenAbout = {
                                    navController.navigate(Routes.ABOUT) {
                                        launchSingleTop = true
                                    }
                                },
                                onOpenFolders = {
                                    navController.navigate(Routes.FOLDERS) {
                                        launchSingleTop = true
                                    }
                                },
                                onOpenControls = {
                                    navController.navigate(Routes.CONTROLS) {
                                        launchSingleTop = true
                                    }
                                },
                            )
                        }
                    }
                    composable(Routes.CONTROLS) {
                        ControlsScreen(
                            viewModel = viewModel,
                            onBack = {
                                if (!navController.popBackStack()) {
                                    navController.navigateTop(Routes.LIBRARY)
                                }
                            },
                            onOpenControlProfiles = {
                                navController.navigate(Routes.CONTROL_PROFILES) {
                                    launchSingleTop = true
                                }
                            },
                            onOpenPhysicalGamepad = {
                                navController.navigate(Routes.PHYSICAL_GAMEPAD) {
                                    launchSingleTop = true
                                }
                            },
                        )
                    }
                    composable(Routes.PHYSICAL_GAMEPAD) {
                        PhysicalGamepadScreen(
                            viewModel = viewModel,
                            onBack = { navController.popBackStack() },
                        )
                    }
                    composable(Routes.CONTROL_PROFILES) {
                        ControlProfilesScreen(
                            viewModel = viewModel,
                            onBack = {
                                if (!navController.popBackStack()) {
                                    navController.navigateTop(Routes.LIBRARY)
                                }
                            },
                            onOpenEditor = { profileId ->
                                viewModel.controlProfiles.value
                                    .firstOrNull { it.id == profileId }
                                    ?.let { viewModel.selectControlProfile(it) }
                                navController.navigate(Routes.controlEditor(profileId)) {
                                    launchSingleTop = true
                                }
                            },
                        )
                    }
                    // Editor de perfil de controles (frente 3): o perfil vem
                    // do selecionado no ViewModel — a tela de perfis (frente
                    // 2) seleciona antes de navegar, o mesmo padrão de
                    // selectedGame + DETAILS. Cada mudança discreta (soltar
                    // o arraste, nudge, adicionar, restaurar) persiste no
                    // repositório da frente 1.
                    composable(Routes.CONTROL_EDITOR) { backStackEntry ->
                        val profileId = backStackEntry.arguments?.getString("profileId")
                        val profile = viewModel.selectedControlProfile
                        if (profile != null && profile.id == profileId) {
                            ControlEditorScreen(
                                profile = profile,
                                onProfileChange = { updated ->
                                    viewModel.selectControlProfile(updated)
                                    viewModel.saveControlProfile(updated)
                                },
                                onOpenElement = { elementId ->
                                    navController.navigate(
                                        Routes.controlElement(profile.id, elementId),
                                    ) {
                                        launchSingleTop = true
                                    }
                                },
                                onReset = {
                                    val reset = profile.withDefaultElements()
                                    viewModel.selectControlProfile(reset)
                                    viewModel.saveControlProfile(reset)
                                },
                                onBack = { navController.popBackStack() },
                            )
                        } else {
                            // Sem perfil selecionado (morte do processo ou
                            // rota aberta sem passar pela tela de perfis):
                            // volta em vez de mostrar uma tela vazia.
                            LaunchedEffect(Unit) { navController.popBackStack() }
                        }
                    }
                    composable(Routes.CONTROL_ELEMENT) { backStackEntry ->
                        val profileId = backStackEntry.arguments?.getString("profileId")
                        val elementId = backStackEntry.arguments?.getString("elementId")
                        val profile = viewModel.selectedControlProfile
                        val element = profile?.elements?.firstOrNull { it.id == elementId }
                        if (profile != null && profile.id == profileId && element != null) {
                            ControlElementScreen(
                                element = element,
                                onSave = { updated ->
                                    val next = profile.withElement(updated)
                                    viewModel.selectControlProfile(next)
                                    viewModel.saveControlProfile(next)
                                },
                                onDelete = {
                                    val next = profile.withoutElement(element.id)
                                    viewModel.selectControlProfile(next)
                                    viewModel.saveControlProfile(next)
                                },
                                onBack = { navController.popBackStack() },
                            )
                        } else {
                            LaunchedEffect(Unit) { navController.popBackStack() }
                        }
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
                        SavesScreen(
                            viewModel = viewModel,
                            onBack = { navController.popBackStack() },
                        )
                    }
                    composable(Routes.ABOUT) {
                        AboutScreen(onBack = { navController.popBackStack() })
                    }
                    composable(
                        Routes.GAME,
                        enterTransition = {
                            scaleIn(
                                initialScale = 0.72f,
                                transformOrigin = androidx.compose.ui.graphics.TransformOrigin(0.5f, 0.36f),
                            ) + fadeIn()
                        },
                        exitTransition = {
                            scaleOut(
                                targetScale = 1.06f,
                                transformOrigin = androidx.compose.ui.graphics.TransformOrigin(0.5f, 0.36f),
                            ) + fadeOut()
                        },
                        popEnterTransition = {
                            scaleIn(
                                initialScale = 1.06f,
                                transformOrigin = androidx.compose.ui.graphics.TransformOrigin(0.5f, 0.36f),
                            ) + fadeIn()
                        },
                        popExitTransition = {
                            scaleOut(
                                targetScale = 0.72f,
                                transformOrigin = androidx.compose.ui.graphics.TransformOrigin(0.5f, 0.36f),
                            ) + fadeOut()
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
                            // Perfis vivem fora do jogo: abrir a lista a
                            // partir do drawer encerra o jogo (o mesmo
                            // que Sair) e empilha os perfis sobre a
                            // biblioteca. O jogo não fica rodando sem
                            // superfície enquanto o usuário edita perfis.
                            onOpenControlProfiles = {
                                viewModel.exitGame()
                                navController.navigate(Routes.CONTROL_PROFILES) {
                                    popUpTo(Routes.LIBRARY)
                                    launchSingleTop = true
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
