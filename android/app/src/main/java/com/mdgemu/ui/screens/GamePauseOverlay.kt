@file:OptIn(androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)

package com.mdgemu.ui.screens

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.ExitToApp
import androidx.compose.material.icons.filled.Gamepad
import androidx.compose.material.icons.filled.Movie
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.RestartAlt
import androidx.compose.material.icons.filled.Save
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.SportsEsports
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.asAndroidPath
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import com.mdgemu.AppViewModel
import com.mdgemu.GameRuntimeState
import com.mdgemu.GameSession
import com.mdgemu.R
import com.mdgemu.SAVE_SLOT_COUNT
import com.mdgemu.SaveSlotInfo
import com.mdgemu.ui.components.SavePreviewImage
import com.mdgemu.ui.theme.PaperDark
import com.mdgemu.ui.theme.PauseSheetDimens
import com.mdgemu.ui.theme.PaperLight
import com.mdgemu.ui.theme.spacing
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlin.math.PI
import kotlin.math.atan2
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sqrt
import kotlin.random.Random

/**
 * Tela de pausa: o jogo pausado fica visível atrás, escurecido (dim +
 * vinheta), e uma folha de papel flutua por cima — folha de verdade, com
 * textura procedural cacheada, sombra projetada em camadas de borda
 * irregular (deckle), fita adesiva nos cantos superiores, canto dobrado e
 * entrada com movimento físico curto (slide/tilt/scale, < 350 ms).
 *
 * Home: à esquerda os 5 save states (miniatura, data, Salvar/Carregar) e à
 * direita o menu curto (Continuar/Configurações do jogo/Reiniciar/Sair).
 * Configurações: painel de duas colunas (categorias + opções) quando a
 * folha é larga; em telas estreitas, pílulas de categoria no topo e o
 * conteúdo rolando abaixo.
 *
 * A assinatura pública é a mesma de antes e o wiring de [GameScreen] não
 * muda: esta tela só redesenha o miolo.
 */
@Composable
fun GamePauseOverlay(
    viewModel: AppViewModel,
    session: GameSession,
    state: GameRuntimeState,
    settingsPage: GameDrawerPage?,
    onPageChange: (GameDrawerPage?) -> Unit,
    onResume: () -> Unit,
    onRestart: () -> Unit,
    onExit: () -> Unit,
    onOpenControlProfiles: () -> Unit,
    resumeFocusRequester: FocusRequester?,
    modifier: Modifier = Modifier,
) {
    val dark = MaterialTheme.colorScheme.surface.luminance() < 0.5f
    val blocker = remember { MutableInteractionSource() }
    // Brush da vinheta do fundo criado uma vez por (tamanho, tema) — nunca
    // por frame de desenho. Zero/tamanho inicial gera brush degenerado,
    // ignorado até o primeiro onSizeChanged.
    var backdropSize by remember { mutableStateOf(IntSize.Zero) }
    val backdropBrush = remember(backdropSize, dark) {
        if (backdropSize == IntSize.Zero) {
            null
        } else {
            Brush.radialGradient(
                colors = listOf(
                    Color.Transparent,
                    Color.Black.copy(alpha = if (dark) 0.42f else 0.34f),
                ),
                center = Offset(backdropSize.width / 2f, backdropSize.height / 2f),
                radius = max(backdropSize.width, backdropSize.height) * 0.72f,
            )
        }
    }
    Box(
        modifier = modifier
            .fillMaxSize()
            .onSizeChanged { backdropSize = it }
            .dimmedGameBackdrop(dark, backdropBrush)
            .clickable(
                interactionSource = blocker,
                indication = null,
                onClick = {},
            ),
    ) {
        BoxWithConstraints(
            modifier = Modifier
                .fillMaxSize()
                .windowInsetsPadding(WindowInsets.displayCutout),
            contentAlignment = Alignment.Center,
        ) {
            // Folha central com margem: em paisagem ocupa quase a tela
            // (respiro para a sombra projetada e para as pontas da fita).
            // 720dp: largura mínima para as duas colunas sem truncar o
            // menu (~250dp) — abaixo disso a folha vira coluna única.
            // A altura disponível decide sozinha o modo das settings
            // (pílulas gastam ~110dp verticais): duas colunas só com
            // altura de sobra. 920dp/960dp: dimensões de componente
            // (tetos máx. da folha; a altura quase não é capada).
            val wide = maxWidth >= PauseSheetDimens.wideBreakpoint && maxWidth > maxHeight
            val settingsWide = wide && maxHeight >= PauseSheetDimens.settingsWideMinHeight
            val compactHeight = maxHeight < PauseSheetDimens.compactHeightMax
            val marginH = if (wide) MaterialTheme.spacing.xl else MaterialTheme.spacing.lg
            // Respiro vertical maior: as pontas superiores da fita vazam
            // ~20dp acima da folha e não podem encostar na borda física.
            val marginV = MaterialTheme.spacing.xxl
            val sheetWidth = minOf(maxWidth - marginH * 2, PauseSheetDimens.sheetMaxWidth)
            val sheetHeight = minOf(maxHeight - marginV * 2, PauseSheetDimens.sheetMaxHeight)
            PaperSheet(
                dark = dark,
                contentPadding = PaddingValues(
                    if (compactHeight) MaterialTheme.spacing.md else MaterialTheme.spacing.xl,
                ),
                modifier = Modifier.size(sheetWidth, sheetHeight),
            ) {
                // Cor de conteúdo explícita: o corpo da folha é um bitmap
                // de papel (não um Surface), então o tinta do texto vem
                // do tema — onSurface é tinta escura no tema claro e
                // tinta clara no escuro, AA sobre o papel nos dois casos.
                Surface(
                    color = Color.Transparent,
                    contentColor = MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.fillMaxSize(),
                ) {
                    val page = settingsPage
                    when {
                        page != null -> PauseSettingsTwoPane(
                            viewModel = viewModel,
                            page = page,
                            onPageChange = onPageChange,
                            onOpenControlProfiles = onOpenControlProfiles,
                            wide = settingsWide,
                        )
                        wide -> Row(
                            modifier = Modifier.fillMaxSize(),
                            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            PauseSaveStatesPanel(
                                session = session,
                                state = state,
                                fillHeight = true,
                                modifier = Modifier
                                    .weight(1.35f)
                                    .fillMaxHeight(),
                            )
                            VerticalDivider(
                                modifier = Modifier
                                    .fillMaxHeight()
                                    .padding(vertical = MaterialTheme.spacing.sm),
                                color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
                            )
                            PauseMenuPanel(
                                gameName = viewModel.selectedGame?.name,
                                state = state,
                                onResume = onResume,
                                onOpenSettings = { onPageChange(GameDrawerPage.Performance) },
                                onRestart = onRestart,
                                onExit = onExit,
                                resumeFocusRequester = resumeFocusRequester,
                                scrollable = true,
                                modifier = Modifier
                                    .weight(0.85f)
                                    .fillMaxHeight(),
                            )
                        }
                        else -> Column(
                            modifier = Modifier
                                .fillMaxSize()
                                .verticalScroll(rememberSaveableScrollState()),
                            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
                        ) {
                            PauseMenuPanel(
                                gameName = viewModel.selectedGame?.name,
                                state = state,
                                onResume = onResume,
                                onOpenSettings = { onPageChange(GameDrawerPage.Performance) },
                                onRestart = onRestart,
                                onExit = onExit,
                                resumeFocusRequester = resumeFocusRequester,
                                scrollable = false,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            PauseSaveStatesPanel(
                                session = session,
                                state = state,
                                fillHeight = false,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                    }
                }
            }
        }
    }
}

/**
 * Fundo sobre o jogo pausado: escurece a tela (o jogo continua visível,
 * sem dominar) e concentra uma vinheta discreta nas bordas, dando a
 * sensação de profundidade sob a folha. Blur real do frame do jogo não é
 * viável aqui — a SurfaceView do guest está fora da árvore Compose e não
 * há captura de frame para desfocar; a profundidade vem do dim + vinheta
 * + sombra projetada da folha.
 */
private fun Modifier.dimmedGameBackdrop(dark: Boolean, vignette: Brush?): Modifier = drawBehind {
    drawRect(color = Color.Black.copy(alpha = if (dark) 0.52f else 0.46f))
    if (vignette != null) {
        drawRect(brush = vignette)
    }
}

/**
 * A folha de papel: textura procedural (bitmap gerado fora da composition,
 * com teto de resolução), sombra projetada em duas camadas derivadas do
 * mesmo raio do corpo (32dp, `extraLarge`) — distante com blur, próxima
 * sólida —, fita nos cantos superiores e canto inferior direito dobrado.
 * A entrada (slide/tilt/escala) dura 300 ms e termina em repouso exato
 * (0°, escala 1); o alpha sobe em 130 ms para não deixar alvo tocável
 * invisível. A sombra acompanha porque é desenhada dentro da mesma
 * camada animada.
 *
 * Os respiros de sombra (16dp/28dp) são dimensionados para conter a
 * translação + o raio do blur da camada distante; fita (44×24dp) e dobra
 * (28dp) são dimensões de componente, daí os literais comentados.
 */
@Composable
private fun PaperSheet(
    dark: Boolean,
    contentPadding: PaddingValues,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    val density = LocalDensity.current
    val shadowEndDp = PauseSheetDimens.shadowEnd // dimensão de componente (reserva p/ a sombra)
    val shadowBottomDp = PauseSheetDimens.shadowBottom // dimensão de componente (reserva p/ a sombra)
    // Progresso da entrada. Lidos só na fase de desenho (graphicsLayer):
    // animar não recompõe o conteúdo da folha.
    val entrance = remember { Animatable(0f) }
    val entranceAlpha = remember { Animatable(0f) }
    LaunchedEffect(Unit) {
        entranceAlpha.animateTo(1f, animationSpec = tween(durationMillis = 130, easing = FastOutSlowInEasing))
    }
    LaunchedEffect(Unit) {
        entrance.animateTo(1f, animationSpec = tween(durationMillis = 300, easing = FastOutSlowInEasing))
    }
    BoxWithConstraints(modifier = modifier) {
        val bodyWidthPx = with(density) { (maxWidth - shadowEndDp).roundToPx() }
        val bodyHeightPx = with(density) { (maxHeight - shadowBottomDp).roundToPx() }
        // Textura e sombra distante nascem do tamanho do CORPO (sem as
        // reservas), em baldes de 32dp (resize de 1px não regenera), com o
        // lado maior limitado a 1024px e geração fora da composition.
        // Geração cancelada no meio recicla o bitmap parcial (sem vazar).
        val bucketBodyWidthDp = (((maxWidth - shadowEndDp).value / 32f).roundToInt().coerceAtLeast(1) * 32)
        val bucketBodyHeightDp = (((maxHeight - shadowBottomDp).value / 32f).roundToInt().coerceAtLeast(1) * 32)
        val fullWidthPx = bucketBodyWidthDp * density.density
        val fullHeightPx = bucketBodyHeightDp * density.density
        val texScale = min(1f, 1024f / max(fullWidthPx, fullHeightPx))
        val texWidthPx = (fullWidthPx * texScale).roundToInt().coerceAtLeast(1)
        val texHeightPx = (fullHeightPx * texScale).roundToInt().coerceAtLeast(1)
        val texture by produceState<ImageBitmap?>(
            initialValue = null,
            key1 = texWidthPx,
            key2 = texHeightPx,
            key3 = dark,
        ) {
            value = withContext(Dispatchers.Default) {
                var created: ImageBitmap? = null
                try {
                    created = createPaperTexture(texWidthPx, texHeightPx, dark, density.density * texScale)
                    if (isActive) {
                        created
                    } else {
                        created?.asAndroidBitmap()?.recycle()
                        null
                    }
                } catch (cancelled: CancellationException) {
                    created?.asAndroidBitmap()?.recycle()
                    throw cancelled
                }
            }
        }
        // Última textura boa exibida durante a troca de tamanho/tema (sem
        // pop-in); a anterior é reciclada só depois que a nova assume.
        var lastTexture by remember { mutableStateOf<ImageBitmap?>(null) }
        LaunchedEffect(texture) {
            val newTexture = texture
            if (newTexture != null) {
                val previous = lastTexture
                lastTexture = newTexture
                if (previous != null && previous !== newTexture) {
                    previous.asAndroidBitmap().recycle()
                }
            }
        }
        // Bitmap promovido e já supersedido antes de o LaunchedEffect
        // acima rodar viraria órfão: este dispose recicla o capturado —
        // mas só se ele NÃO é o lastTexture corrente (senão é a promoção
        // ou o dispose final quem recicla; a guarda evita duplo-recycle).
        DisposableEffect(texture) {
            val bitmap = texture
            onDispose {
                if (bitmap != null && bitmap !== lastTexture) {
                    bitmap.asAndroidBitmap().recycle()
                }
            }
        }
        DisposableEffect(Unit) {
            onDispose { lastTexture?.asAndroidBitmap()?.recycle() }
        }
        // Primeira abertura: ainda não há textura (nem cache de processo —
        // um holder global foi descartado de propósito: reciclar bitmap
        // que outra composição ainda desenha é frágil demais para ganhar
        // ~130ms; a rampa de alpha de 130ms mascara a geração assíncrona).
        val shownTexture = texture ?: lastTexture
        // Sombra distante PRÉ-RENDERIZADA em Canvas de software (onde o
        // BlurMaskFilter funciona): bitmap cacheado por tamanho/tema/régua,
        // reciclado ao trocar/sair. Ao desenhar, o bitmap é deslocado de
        // −26dp para compensar o respiro interno em volta da silhueta.
        val shadowPadPx = with(density) { PauseSheetDimens.shadowPad.roundToPx() } // dimensão de componente
        val shadowScale = min(
            1f,
            1024f / max(fullWidthPx + 2f * shadowPadPx, fullHeightPx + 2f * shadowPadPx),
        )
        val shadowWidthPx = ((fullWidthPx + 2f * shadowPadPx) * shadowScale).roundToInt().coerceAtLeast(1)
        val shadowHeightPx = ((fullHeightPx + 2f * shadowPadPx) * shadowScale).roundToInt().coerceAtLeast(1)
        val farShadow by produceState<ImageBitmap?>(
            initialValue = null,
            key1 = shadowWidthPx,
            key2 = shadowHeightPx,
            key3 = dark,
        ) {
            value = withContext(Dispatchers.Default) {
                var created: ImageBitmap? = null
                try {
                    created = createFarShadowBitmap(
                        bodyWidthDp = bucketBodyWidthDp.toFloat(),
                        bodyHeightDp = bucketBodyHeightDp.toFloat(),
                        effectiveDensity = density.density * shadowScale,
                        dark = dark,
                    )
                    if (isActive) {
                        created
                    } else {
                        created?.asAndroidBitmap()?.recycle()
                        null
                    }
                } catch (cancelled: CancellationException) {
                    created?.asAndroidBitmap()?.recycle()
                    throw cancelled
                }
            }
        }
        // Última sombra boa durante a troca de balde/tema (mesmo regime da
        // textura): sem ela, cada resize cairia para o fallback sólido.
        var lastFarShadow by remember { mutableStateOf<ImageBitmap?>(null) }
        LaunchedEffect(farShadow) {
            val newShadow = farShadow
            if (newShadow != null) {
                val previous = lastFarShadow
                lastFarShadow = newShadow
                if (previous != null && previous !== newShadow) {
                    previous.asAndroidBitmap().recycle()
                }
            }
        }
        DisposableEffect(farShadow) {
            val bitmap = farShadow
            onDispose {
                if (bitmap != null && bitmap !== lastFarShadow) {
                    bitmap.asAndroidBitmap().recycle()
                }
            }
        }
        DisposableEffect(Unit) {
            onDispose { lastFarShadow?.asAndroidBitmap()?.recycle() }
        }
        val shownFarShadow = farShadow ?: lastFarShadow
        // Silhueta da sombra próxima: mesmo raio (32dp) do corpo, jitter só
        // nos trechos retos.
        val deckle = remember(bodyWidthPx, bodyHeightPx, density.density) {
            decklePath(bodyWidthPx.toFloat(), bodyHeightPx.toFloat(), density.density)
        }
        val shadowNear = if (dark) 0.46f else 0.24f
        val shadowFarFallback = if (dark) 0.20f else 0.12f
        // Dobra montada uma vez (caixa fixa de 28dp): o path segue o ARCO
        // REAL do canto do papel (raio 32dp, mesmo centro) — a corda da
        // hipotenusa encontra o arco em dois pontos calculados, sem clip
        // truncando vértice nenhum.
        val foldSizePx = with(density) { PauseSheetDimens.foldSize.toPx() }
        val foldCornerRadiusPx = with(density) { PauseSheetDimens.cornerRadius.toPx() }
        val fold = remember(foldSizePx, foldCornerRadiusPx) {
            buildFoldGeometry(foldSizePx, foldCornerRadiusPx)
        }
        Box(
            modifier = Modifier
                .fillMaxSize()
                .paperEntrance(entrance, entranceAlpha, bodyHeightPx)
                // Durante a rampa de alpha (130ms) a folha está invisível:
                // consome os toques na pasada Initial em vez de entregá-los
                // a botões que o usuário ainda não vê. O primeiro toque
                // DEPOIS do fim do alpha atravessa intacto; fechar a pausa
                // no meio cancela este pointerInput junto com a composição.
                .pointerInput(entranceAlpha) {
                    awaitPointerEventScope {
                        while (true) {
                            val event = awaitPointerEvent(PointerEventPass.Initial)
                            if (entranceAlpha.value >= 1f) break
                            event.changes.forEach { it.consume() }
                        }
                    }
                }
                .drawBehind {
                    // toPx() precisa do DrawScope (Density) como receiver:
                    // dentro do lambda do withTransform o receiver é
                    // DrawTransform, então os deslocamentos são resolvidos
                    // aqui fora.
                    val farShiftX = PauseSheetDimens.farShadowShiftX.toPx()
                    val farShiftY = PauseSheetDimens.farShadowShiftY.toPx()
                    val nearShiftX = PauseSheetDimens.nearShadowShiftX.toPx()
                    val nearShiftY = PauseSheetDimens.nearShadowShiftY.toPx()
                    // Camada distante: bitmap pré-renderizado com blur de
                    // software, deslocado para compensar o respiro interno.
                    // Sem bitmap (gerando/OOM): sólido de alpha baixo como
                    // reserva — nunca um sólido forte deslocado.
                    val shadow = shownFarShadow
                    if (shadow != null) {
                        drawImage(
                            shadow,
                            dstOffset = IntOffset(-shadowPadPx, -shadowPadPx),
                            dstSize = IntSize(
                                bodyWidthPx + 2 * shadowPadPx,
                                bodyHeightPx + 2 * shadowPadPx,
                            ),
                        )
                    } else {
                        withTransform({ translate(farShiftX, farShiftY) }) {
                            drawPath(deckle, Color.Black.copy(alpha = shadowFarFallback))
                        }
                    }
                    // Camada próxima: contato sólido, levemente deslocada.
                    withTransform({ translate(nearShiftX, nearShiftY) }) {
                        drawPath(deckle, Color.Black.copy(alpha = shadowNear))
                    }
                },
        ) {
            // Corpo da folha: retângulo arredondado com a textura; o respiro
            // à direita/embaixo é onde a sombra projetada vaza.
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(end = shadowEndDp, bottom = shadowBottomDp)
                    .clip(MaterialTheme.shapes.extraLarge)
                    .drawBehind {
                        val bitmap = shownTexture
                        if (bitmap != null) {
                            drawImage(
                                bitmap,
                                dstSize = IntSize(size.width.roundToInt(), size.height.roundToInt()),
                            )
                        } else {
                            drawRect(color = if (dark) PaperDark else PaperLight)
                        }
                    }
                    .padding(contentPadding),
            ) {
                content()
            }
            // Fitas adesivas: filhas da mesma camada animada (herdam a
            // entrada da folha; só a rotação própria é local). Geometria
            // de componente: 44×24dp a −12°/+10°, centro ~4dp acima da
            // borda — ponta superior ~20dp (cabe no respiro vertical de
            // 24dp) e ponta inferior ~12dp (não alcança o padding interno
            // mínimo, logo não cobre o botão voltar nem o título).
            PaperTape(
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .offset(x = -PauseSheetDimens.tapeInsetX, y = PauseSheetDimens.tapeLiftY)
                    .width(PauseSheetDimens.tapeWidth)
                    .height(PauseSheetDimens.tapeHeight) // dimensão de componente (altura da tira)
                    .graphicsLayer { rotationZ = -12f },
                dark = dark,
            )
            PaperTape(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .offset(x = PauseSheetDimens.tapeInsetX, y = PauseSheetDimens.tapeLiftY)
                    .width(PauseSheetDimens.tapeWidth)
                    .height(PauseSheetDimens.tapeHeight) // dimensão de componente (altura da tira)
                    .graphicsLayer { rotationZ = 10f },
                dark = dark,
            )
            // Canto inferior direito dobrado: o path segue o arco real do
            // papel (ver buildFoldGeometry) — nada de clip truncando ponta.
            Box(
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .padding(end = shadowEndDp, bottom = shadowBottomDp)
                    .size(PauseSheetDimens.foldSize) // dimensão de componente (tamanho da dobra)
                    .drawBehind {
                        // Resolvidos no DrawScope (ver comentário na sombra).
                        val foldShiftPx = PauseSheetDimens.foldShadowOffset.toPx()
                        val foldEdgePx = PauseSheetDimens.foldEdgeWidth.toPx()
                        // Sombra suave da aba sobre o papel, deslocada.
                        withTransform({ translate(foldShiftPx, foldShiftPx) }) {
                            drawPath(fold.path, Color.Black.copy(alpha = 0.10f))
                        }
                        drawPath(
                            fold.path,
                            if (dark) Color.White.copy(alpha = 0.12f) else Color.Black.copy(alpha = 0.10f),
                        )
                        // Aresta da dobra (a corda entre os dois pontos do
                        // arco): luz num tema, sombra no outro.
                        drawLine(
                            color = if (dark) Color.Black.copy(alpha = 0.35f) else Color.White.copy(alpha = 0.55f),
                            start = fold.chordStart,
                            end = fold.chordEnd,
                            strokeWidth = foldEdgePx,
                        )
                    },
            )
        }
    }
}

/**
 * Entrada física da folha: desliza de baixo e destilta de −1,1° a 0°
 * (repouso exato, sem inclinação residual), com escala 0,96→1 e alpha em
 * rampa rápida própria. Lido na fase de desenho — não recompõe conteúdo.
 */
private fun Modifier.paperEntrance(
    entrance: Animatable<Float, AnimationVector1D>,
    entranceAlpha: Animatable<Float, AnimationVector1D>,
    sheetHeightPx: Int,
): Modifier = graphicsLayer {
    val p = entrance.value
    alpha = entranceAlpha.value
    translationY = (1f - p) * sheetHeightPx * 0.05f
    rotationZ = -1.1f * (1f - p)
    val scale = 0.96f + 0.04f * p
    scaleX = scale
    scaleY = scale
}

/** Geometria da dobra do canto: path já limitado ao arco real do papel. */
private data class FoldGeometry(
    val path: Path,
    val chordStart: Offset,
    val chordEnd: Offset,
)

/**
 * Dobra de [sizePx] sobre um canto de raio [radiusPx] (32dp do corpo):
 * a hipotenusa do triângulo encontra o arco do canto em dois pontos
 * (raiz da quadrática |P(t) − centro|² = r² ao longo da hipotenusa) e o
 * path segue do primeiro ponto pelo arco — mesmo centro e raio do corpo —
 * até o segundo. Nada de vértice vivo flutuando além do arco.
 */
private fun buildFoldGeometry(sizePx: Float, radiusPx: Float): FoldGeometry {
    val center = Offset(sizePx - radiusPx, sizePx - radiusPx)
    val offset = radiusPx - sizePx
    val discriminant = (1f - 2f * (offset * offset) / (sizePx * sizePx)).coerceAtLeast(0f)
    val root = sqrt(discriminant)
    val t1 = (1f - root) / 2f
    val t2 = (1f + root) / 2f
    fun point(t: Float) = Offset(t * sizePx, sizePx - t * sizePx)
    val chordStart = point(t1)
    val chordEnd = point(t2)
    val startAngle = atan2(chordStart.y - center.y, chordStart.x - center.x) * 180f / PI.toFloat()
    val endAngle = atan2(chordEnd.y - center.y, chordEnd.x - center.x) * 180f / PI.toFloat()
    val path = Path().apply {
        moveTo(chordStart.x, chordStart.y)
        arcTo(
            Rect(center.x - radiusPx, center.y - radiusPx, center.x + radiusPx, center.y + radiusPx),
            startAngle,
            endAngle - startAngle,
            false,
        )
        close()
    }
    return FoldGeometry(path, chordStart, chordEnd)
}

/**
 * Sombra distante pré-renderizada num Bitmap de software: só lá o
 * `BlurMaskFilter` é honrado (no canvas hardware-accelerated do Compose
 * ele é ignorado e a camada viraria um sólido duro deslocado). A
 * silhueta nasce com respiro de 26dp em volta (para o blur não encostar
 * na borda do bitmap) já transladada de (3dp, 10dp); quem desenha compensa
 * o respiro com `dstOffset` negativo. Teto de 1024px por lado aplicado
 * pelo chamador via [effectiveDensity] reduzida.
 */
private fun createFarShadowBitmap(
    bodyWidthDp: Float,
    bodyHeightDp: Float,
    effectiveDensity: Float,
    dark: Boolean,
): ImageBitmap? {
    fun dp(value: Float) = value * effectiveDensity
    val padPx = dp(26f)
    val widthPx = (bodyWidthDp * effectiveDensity + 2f * padPx).roundToInt().coerceAtLeast(1)
    val heightPx = (bodyHeightDp * effectiveDensity + 2f * padPx).roundToInt().coerceAtLeast(1)
    val bitmap = try {
        android.graphics.Bitmap.createBitmap(widthPx, heightPx, android.graphics.Bitmap.Config.ARGB_8888)
    } catch (error: OutOfMemoryError) {
        return null
    }
    val canvas = android.graphics.Canvas(bitmap)
    val silhouette = decklePath(
        bodyWidthDp * effectiveDensity,
        bodyHeightDp * effectiveDensity,
        effectiveDensity,
    ).asAndroidPath()
    val paint = android.graphics.Paint().apply {
        isAntiAlias = true
        color = Color.Black.copy(alpha = if (dark) 0.45f else 0.28f).toArgb()
        maskFilter = android.graphics.BlurMaskFilter(dp(10f), android.graphics.BlurMaskFilter.Blur.NORMAL)
    }
    canvas.save()
    canvas.translate(padPx + dp(3f), padPx + dp(10f))
    canvas.drawPath(silhouette, paint)
    canvas.restore()
    return bitmap.asImageBitmap()
}

/** Tira de fita adesiva translúcida sobre a borda da folha. */
@Composable
private fun PaperTape(modifier: Modifier = Modifier, dark: Boolean) {
    // Tom neutro do tema (quase-branco no claro, cinza quente no escuro) —
    // fita de papel crepe, não faixa colorida.
    val tapeColor = if (dark) {
        MaterialTheme.colorScheme.surfaceContainerHigh
    } else {
        MaterialTheme.colorScheme.surfaceContainerLowest
    }
    // Gradiente dos filetes criado uma vez por tema: o Brush resolve os
    // extremos contra o tamanho no desenho, então não depende da largura.
    val fade = remember(dark) {
        Brush.horizontalGradient(
            colors = listOf(
                Color.Transparent,
                if (dark) Color.White.copy(alpha = 0.16f) else Color.Black.copy(alpha = 0.09f),
                Color.Transparent,
            ),
        )
    }
    Box(
        modifier = modifier
            .clip(MaterialTheme.shapes.small)
            .background(tapeColor.copy(alpha = 0.55f))
            .drawBehind {
                // Filetes longitudinais com fade nas duas pontas (sem corte
                // duro de ponta a ponta).
                drawLine(
                    brush = fade,
                    start = Offset(0f, size.height * 0.35f),
                    end = Offset(size.width, size.height * 0.35f),
                    strokeWidth = PauseSheetDimens.tapeStripeWidth.toPx(),
                )
                drawLine(
                    brush = fade,
                    start = Offset(0f, size.height * 0.68f),
                    end = Offset(size.width, size.height * 0.68f),
                    strokeWidth = PauseSheetDimens.tapeStripeWidth.toPx(),
                )
            },
    )
}

/**
 * Silhueta da sombra projetada: retângulo com o MESMO raio do corpo
 * (`extraLarge`, 32dp — arcos exatos, sem jitter) e jitter semeado de
 * ±1,5dp só nos trechos retos entre os arcos (deckle). Assim a sombra
 * nunca vaza além do arco do corpo, em nenhum tamanho.
 * Segmentos retos de ~26dp.
 */
private fun decklePath(widthPx: Float, heightPx: Float, density: Float): Path {
    val random = Random(20261218)
    val inset = 1.5f * density
    val radius = 32f * density
    val jitter = 1.5f * density
    val step = 26f * density
    fun jittered() = (random.nextFloat() - 0.5f) * 2f * jitter
    val left = inset
    val top = inset
    val right = widthPx - inset
    val bottom = heightPx - inset
    val path = Path()
    // Topo (esquerda → direita): do fim do arco sup. esquerdo ao início
    // do arco sup. direito, com jitter nos pontos intermediários.
    path.moveTo(left + radius, top)
    var x = left + radius
    while (x < right - radius) {
        x = min(x + step, right - radius)
        path.lineTo(x, top + jittered())
    }
    // Arco sup. direito: −90° (topo) → 0° (direita), varredura de 90°.
    path.arcTo(Rect(right - 2f * radius, top, right, top + 2f * radius), -90f, 90f, false)
    // Direita (cima → baixo).
    var y = top + radius
    while (y < bottom - radius) {
        y = min(y + step, bottom - radius)
        path.lineTo(right + jittered(), y)
    }
    // Arco inf. direito: 0° → 90°.
    path.arcTo(Rect(right - 2f * radius, bottom - 2f * radius, right, bottom), 0f, 90f, false)
    // Base (direita → esquerda).
    x = right - radius
    while (x > left + radius) {
        x = max(x - step, left + radius)
        path.lineTo(x, bottom + jittered())
    }
    // Arco inf. esquerdo: 90° → 180°.
    path.arcTo(Rect(left, bottom - 2f * radius, left + 2f * radius, bottom), 90f, 90f, false)
    // Esquerda (baixo → cima).
    y = bottom - radius
    while (y > top + radius) {
        y = max(y - step, top + radius)
        path.lineTo(left + jittered(), y)
    }
    // Arco sup. esquerdo: 180° → 270° (−90°), fecha o contorno.
    path.arcTo(Rect(left, top, left + 2f * radius, top + 2f * radius), 180f, 90f, false)
    path.close()
    return path
}

/**
 * Textura do papel num bitmap único por (tamanho, tema): base quente,
 * luz vertical, manchas sépia de envelhecimento, fibras, grãos, escurecimento
 * por gradientes nas quatro bordas (sem sumir nas pontas em paisagem) e um
 * anel de café marrom bem discreto, cortado pelo canto inferior direito.
 * Semente fixa — o desenho é idêntico a cada geração e nunca é refeito
 * por recomposição (só por mudança de tamanho/tema). Falha de alocação
 * (OOM) retorna null e o corpo cai para a cor sólida do papel.
 */
private fun createPaperTexture(
    widthPx: Int,
    heightPx: Int,
    dark: Boolean,
    density: Float,
): ImageBitmap? {
    if (widthPx <= 0 || heightPx <= 0) return null
    val paperArgb = (if (dark) PaperDark else PaperLight).toArgb()
    val bitmap = try {
        android.graphics.Bitmap.createBitmap(widthPx, heightPx, android.graphics.Bitmap.Config.ARGB_8888)
    } catch (error: OutOfMemoryError) {
        return null
    }
    val canvas = android.graphics.Canvas(bitmap)
    val random = Random(20261218)
    fun dp(value: Float) = value * density
    fun withAlpha(argb: Int, alpha: Int): Int = (alpha shl 24) or (argb and 0xFFFFFF)
    val grainArgb = if (dark) 0xFFFFFFFF.toInt() else 0xFF000000.toInt()

    // Base + luz suave de cima para baixo (papel envelhecido).
    canvas.drawColor(paperArgb)
    val light = android.graphics.Paint().apply {
        shader = android.graphics.LinearGradient(
            0f, 0f, 0f, heightPx.toFloat(),
            intArrayOf(
                withAlpha(0xFFFFFFFF.toInt(), if (dark) 14 else 52),
                withAlpha(0xFFFFFFFF.toInt(), 0),
                withAlpha(0xFF000000.toInt(), if (dark) 26 else 16),
            ),
            floatArrayOf(0f, 0.45f, 1f),
            android.graphics.Shader.TileMode.CLAMP,
        )
    }
    canvas.drawRect(0f, 0f, widthPx.toFloat(), heightPx.toFloat(), light)

    // Manchas sépia de envelhecimento (radiais grandes, alpha mínimo) —
    // tom quente de verdade nos dois temas, não preto chapado.
    val sepiaArgb = android.graphics.Color.rgb(146, 110, 64)
    val blotchPaint = android.graphics.Paint().apply { isAntiAlias = true }
    repeat(5) {
        val cx = random.nextFloat() * widthPx
        val cy = random.nextFloat() * heightPx
        val radius = min(widthPx, heightPx) * (0.45f + random.nextFloat() * 0.6f)
        blotchPaint.shader = android.graphics.RadialGradient(
            cx, cy, radius,
            intArrayOf(withAlpha(sepiaArgb, 12 + random.nextInt(10)), withAlpha(sepiaArgb, 0)),
            floatArrayOf(0f, 1f),
            android.graphics.Shader.TileMode.CLAMP,
        )
        canvas.drawRect(0f, 0f, widthPx.toFloat(), heightPx.toFloat(), blotchPaint)
    }

    // Fibras: maioria horizontal, algumas diagonais/curtas verticais.
    val fiberPaint = android.graphics.Paint().apply {
        isAntiAlias = true
        strokeCap = android.graphics.Paint.Cap.ROUND
    }
    repeat(130) { i ->
        val x = random.nextFloat() * widthPx
        val y = random.nextFloat() * heightPx
        val horizontal = i % 6 != 0
        val length = dp(10f + random.nextFloat() * 46f)
        val drift = if (random.nextFloat() < 0.25f) (random.nextFloat() - 0.5f) * dp(10f) else 0f
        fiberPaint.color = withAlpha(grainArgb, 14 + random.nextInt(16))
        fiberPaint.strokeWidth = if (i % 5 == 0) dp(0.8f) else dp(0.5f)
        if (horizontal) {
            canvas.drawLine(x, y, x + length, y + drift, fiberPaint)
        } else {
            canvas.drawLine(x, y, x + drift, y + length * 0.5f, fiberPaint)
        }
    }

    // Grãos: pontos minúsculos de tom.
    val grainPaint = android.graphics.Paint().apply { isAntiAlias = true }
    repeat(320) {
        grainPaint.color = withAlpha(grainArgb, 12 + random.nextInt(18))
        canvas.drawCircle(
            random.nextFloat() * widthPx,
            random.nextFloat() * heightPx,
            dp(0.5f + random.nextFloat() * 1.1f),
            grainPaint,
        )
    }

    // Anel de café discreto cortado pelo canto inferior direito: marrom
    // translúcido único nos dois temas (nunca preto/branco), raio pequeno
    // e centro encostado na borda — só um arco vaza para a folha, fora da
    // área de leitura.
    val coffeeArgb = android.graphics.Color.rgb(110, 76, 44)
    val ringPaint = android.graphics.Paint().apply {
        isAntiAlias = true
        style = android.graphics.Paint.Style.STROKE
        color = withAlpha(coffeeArgb, 36)
        strokeWidth = dp(2f)
    }
    val ringCx = widthPx * 0.985f
    val ringCy = heightPx * 0.965f
    val ringR = dp(16f)
    val ringRect = android.graphics.RectF(ringCx - ringR, ringCy - ringR, ringCx + ringR, ringCy + ringR)
    canvas.drawArc(ringRect, 180f, 200f, false, ringPaint)
    ringPaint.color = withAlpha(coffeeArgb, 18)
    ringPaint.strokeWidth = dp(1.1f)
    val innerR = ringR * 0.76f
    canvas.drawArc(
        android.graphics.RectF(ringCx - innerR, ringCy - innerR, ringCx + innerR, ringCy + innerR),
        195f, 160f, false, ringPaint,
    )

    // Escurecimento de envelhecimento por borda: um gradiente linear saindo
    // de cada uma das quatro bordas — não some nas pontas dos lados longos
    // em paisagem como a vinheta radial.
    val edgeAlpha = if (dark) 78 else 40
    val edgePaint = android.graphics.Paint().apply { isAntiAlias = true }
    val wF = widthPx.toFloat()
    val hF = heightPx.toFloat()
    val depthY = hF * 0.16f
    val depthX = wF * 0.10f
    edgePaint.shader = android.graphics.LinearGradient(
        0f, 0f, 0f, depthY,
        withAlpha(0xFF000000.toInt(), edgeAlpha), withAlpha(0xFF000000.toInt(), 0),
        android.graphics.Shader.TileMode.CLAMP,
    )
    canvas.drawRect(0f, 0f, wF, depthY, edgePaint)
    edgePaint.shader = android.graphics.LinearGradient(
        0f, hF, 0f, hF - depthY,
        withAlpha(0xFF000000.toInt(), edgeAlpha), withAlpha(0xFF000000.toInt(), 0),
        android.graphics.Shader.TileMode.CLAMP,
    )
    canvas.drawRect(0f, hF - depthY, wF, hF, edgePaint)
    edgePaint.shader = android.graphics.LinearGradient(
        0f, 0f, depthX, 0f,
        withAlpha(0xFF000000.toInt(), edgeAlpha), withAlpha(0xFF000000.toInt(), 0),
        android.graphics.Shader.TileMode.CLAMP,
    )
    canvas.drawRect(0f, 0f, depthX, hF, edgePaint)
    edgePaint.shader = android.graphics.LinearGradient(
        wF, 0f, wF - depthX, 0f,
        withAlpha(0xFF000000.toInt(), edgeAlpha), withAlpha(0xFF000000.toInt(), 0),
        android.graphics.Shader.TileMode.CLAMP,
    )
    canvas.drawRect(wF - depthX, 0f, wF, hF, edgePaint)
    return bitmap.asImageBitmap()
}

/**
 * Rolagem dos painéis da pausa salva no registro saveable: virar a folha
 * de modo (720dp/360dp) num resize/rotação não zera mais a posição no
 * meio do gesto — o `rememberScrollState` comum descartava o estado ao
 * trocar de ramo. (A rolagem interna de GameSettingsContent, em
 * GameDrawer.kt, usa a mesma ideia com chave explícita própria.)
 */
@Composable
private fun rememberSaveableScrollState(): ScrollState =
    rememberSaveable(saver = ScrollState.Saver) { ScrollState(0) }

@Composable
private fun PauseMenuPanel(
    gameName: String?,
    state: GameRuntimeState,
    onResume: () -> Unit,
    onOpenSettings: () -> Unit,
    onRestart: () -> Unit,
    onExit: () -> Unit,
    resumeFocusRequester: FocusRequester?,
    scrollable: Boolean,
    modifier: Modifier = Modifier,
) {
    val canRestart = state is GameRuntimeState.Running ||
        state is GameRuntimeState.Paused
    // Em paisagem baixa a coluna rola em vez de cortar o último botão
    // (fonte grande do sistema); no retrato quem rola é a coluna externa.
    val panelModifier = if (scrollable) {
        modifier.verticalScroll(rememberSaveableScrollState())
    } else {
        modifier
    }
    Column(
        modifier = panelModifier,
        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
    ) {
        // Selinho "Pausado": rótulo de estado com ícone decorativo (o
        // texto já nomeia o estado para o TalkBack).
        Surface(
            shape = CircleShape,
            color = MaterialTheme.colorScheme.secondaryContainer,
            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
        ) {
            Row(
                modifier = Modifier.padding(
                    horizontal = MaterialTheme.spacing.md,
                    vertical = MaterialTheme.spacing.xs,
                ),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
            ) {
                Icon(
                    imageVector = Icons.Filled.Pause,
                    contentDescription = null,
                    modifier = Modifier.size(MaterialTheme.spacing.xl),
                )
                Text(
                    text = stringResource(R.string.game_paused),
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
        }
        Text(
            text = gameName ?: stringResource(R.string.app_name),
            style = MaterialTheme.typography.headlineSmall,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.semantics { heading() },
        )
        Spacer(Modifier.height(MaterialTheme.spacing.xs))
        val continueModifier = Modifier
            .fillMaxWidth()
            .then(
                if (resumeFocusRequester != null) {
                    Modifier.focusRequester(resumeFocusRequester)
                } else {
                    Modifier
                },
            )
        PauseActionButton(
            title = stringResource(R.string.action_continue),
            icon = Icons.Filled.PlayArrow,
            primary = true,
            onClick = onResume,
            modifier = continueModifier,
        )
        PauseActionButton(
            title = stringResource(R.string.game_settings),
            icon = Icons.Filled.Tune,
            onClick = onOpenSettings,
            modifier = Modifier.fillMaxWidth(),
        )
        PauseActionButton(
            title = stringResource(R.string.drawer_restart_game),
            icon = Icons.Filled.RestartAlt,
            enabled = canRestart,
            onClick = onRestart,
            modifier = Modifier.fillMaxWidth(),
        )
        PauseActionButton(
            title = stringResource(R.string.action_quit_game),
            icon = Icons.Filled.ExitToApp,
            onClick = onExit,
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

@Composable
private fun PauseActionButton(
    title: String,
    icon: ImageVector,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    primary: Boolean = false,
    enabled: Boolean = true,
) {
    val shape = MaterialTheme.shapes.large
    val container = if (primary) {
        MaterialTheme.colorScheme.primary
    } else {
        MaterialTheme.colorScheme.surfaceContainerLow.copy(alpha = 0.78f)
    }
    val content = if (primary) {
        MaterialTheme.colorScheme.onPrimary
    } else {
        MaterialTheme.colorScheme.onSurface
    }
    val iconContainer = if (primary) {
        MaterialTheme.colorScheme.onPrimary.copy(alpha = 0.16f)
    } else {
        MaterialTheme.colorScheme.secondaryContainer
    }
    val iconContent = if (primary) {
        MaterialTheme.colorScheme.onPrimary
    } else {
        MaterialTheme.colorScheme.onSecondaryContainer
    }
    Surface(
        modifier = modifier
            .clip(shape)
            .clickable(
                enabled = enabled,
                role = Role.Button,
                onClick = onClick,
            ),
        shape = shape,
        color = container,
        contentColor = content,
        shadowElevation = MaterialTheme.spacing.xs,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = MaterialTheme.spacing.touchTarget)
                .padding(
                    horizontal = MaterialTheme.spacing.md,
                    vertical = MaterialTheme.spacing.xs,
                ),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
        ) {
            Surface(
                shape = CircleShape,
                color = iconContainer,
                contentColor = iconContent,
            ) {
                // Ícone decorativo ao lado do rótulo: o TalkBack lê o
                // texto do botão; um contentDescription aqui duplicaria.
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    modifier = Modifier
                        .padding(MaterialTheme.spacing.sm)
                        .size(MaterialTheme.spacing.xxl),
                )
            }
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium,
                // Duas linhas: "Configurações do jogo" nunca trunca no
                // painel mais estreito — o painel rola se crescer.
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun PauseSaveStatesPanel(
    session: GameSession,
    state: GameRuntimeState,
    fillHeight: Boolean,
    modifier: Modifier = Modifier,
) {
    val slots = session.saveSlots
    val busySlot = session.saveBusySlot
    val canOperate = state is GameRuntimeState.Running ||
        state is GameRuntimeState.Paused
    val used = slots.count { it.exists }
    LaunchedEffect(Unit) { session.refreshSaveSlots() }
    Column(modifier = modifier) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(
                    start = MaterialTheme.spacing.sm,
                    end = MaterialTheme.spacing.sm,
                    bottom = MaterialTheme.spacing.sm,
                ),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.drawer_category_save_states),
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.semantics { heading() },
            )
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
            ) {
                Text(
                    text = stringResource(R.string.saves_usage, used, SAVE_SLOT_COUNT),
                    style = MaterialTheme.typography.labelMedium,
                    modifier = Modifier.padding(
                        horizontal = MaterialTheme.spacing.md,
                        vertical = MaterialTheme.spacing.xs,
                    ),
                )
            }
        }
        val listModifier = if (fillHeight) {
            Modifier
                .fillMaxWidth()
                .weight(1f)
                .verticalScroll(rememberSaveableScrollState())
        } else {
            Modifier.fillMaxWidth()
        }
        Column(
            modifier = listModifier,
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
        ) {
            slots.forEach { slot ->
                val isBusy = busySlot == slot.slot
                PauseSlotRow(
                    slot = slot,
                    enabled = canOperate && busySlot == null,
                    busyLabel = if (isBusy) {
                        stringResource(
                            if (session.saveBusyIsLoad) {
                                R.string.drawer_load_pending
                            } else {
                                R.string.drawer_save_pending
                            },
                        )
                    } else {
                        null
                    },
                    feedback = if (session.saveFeedbackSlot == slot.slot) {
                        session.saveFeedback
                    } else {
                        null
                    },
                    feedbackError = session.saveFeedbackError,
                    onSave = { session.saveState(slot.slot) },
                    onLoad = { session.loadState(slot.slot) },
                )
            }
        }
    }
}

@Composable
private fun PauseSettingsTwoPane(
    viewModel: AppViewModel,
    page: GameDrawerPage,
    onPageChange: (GameDrawerPage?) -> Unit,
    onOpenControlProfiles: () -> Unit,
    wide: Boolean,
) {
    val categories = remember {
        listOf(
            GameDrawerPage.Performance to Icons.Filled.Speed,
            GameDrawerPage.Controls to Icons.Filled.Gamepad,
            GameDrawerPage.Video to Icons.Filled.Movie,
            GameDrawerPage.Game to Icons.Filled.SportsEsports,
            GameDrawerPage.System to Icons.Filled.Build,
        )
    }
    if (!wide) {
        // Folha estreita/retrato: voltar + título, pílulas de categoria
        // roláveis na horizontal e o conteúdo ocupando o resto da folha
        // (o conteúdo já rola na vertical por conta própria).
        Column(
            modifier = Modifier.fillMaxSize(),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
            ) {
                IconButton(onClick = { onPageChange(null) }) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Filled.ArrowBack,
                        contentDescription = stringResource(R.string.action_back),
                    )
                }
                Text(
                    text = stringResource(R.string.game_settings),
                    style = MaterialTheme.typography.titleLarge,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.semantics { heading() },
                )
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberSaveableScrollState()),
                horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
            ) {
                categories.forEach { (category, icon) ->
                    PauseCategoryPill(
                        title = drawerPageTitle(category),
                        icon = icon,
                        selected = category == page,
                        onClick = { onPageChange(category) },
                    )
                }
            }
            // Título da página ativa: o ramo largo o tem acima do conteúdo;
            // sem ele, quem ouve a lista de abas não sabe onde pousou.
            Text(
                text = drawerPageTitle(page),
                style = MaterialTheme.typography.headlineSmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .padding(start = MaterialTheme.spacing.sm, top = MaterialTheme.spacing.sm)
                    .semantics { heading() },
            )
            GameSettingsContent(
                viewModel = viewModel,
                page = page,
                onPageChange = { onPageChange(it) },
                onOpenControlProfiles = onOpenControlProfiles,
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f),
            )
        }
        return
    }
    Row(
        modifier = Modifier.fillMaxSize(),
        horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.lg),
    ) {
        // Esquerda: cabeçalho com voltar + categorias.
        Column(
            modifier = Modifier
                .weight(0.34f)
                .fillMaxHeight(),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
            ) {
                IconButton(onClick = { onPageChange(null) }) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Filled.ArrowBack,
                        contentDescription = stringResource(R.string.action_back),
                    )
                }
                Text(
                    text = stringResource(R.string.game_settings),
                    style = MaterialTheme.typography.titleLarge,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.semantics { heading() },
                )
            }
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .verticalScroll(rememberSaveableScrollState()),
                verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
            ) {
                categories.forEach { (category, icon) ->
                    PauseCategoryItem(
                        title = drawerPageTitle(category),
                        icon = icon,
                        selected = category == page,
                        onClick = { onPageChange(category) },
                    )
                }
            }
        }
        VerticalDivider(
            modifier = Modifier
                .fillMaxHeight()
                .padding(vertical = MaterialTheme.spacing.sm),
            color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.55f),
        )
        // Direita: configurações da categoria selecionada.
        Column(
            modifier = Modifier
                .weight(0.66f)
                .fillMaxHeight(),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            Text(
                text = drawerPageTitle(page),
                style = MaterialTheme.typography.headlineSmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .padding(
                        start = MaterialTheme.spacing.sm,
                        top = MaterialTheme.spacing.sm,
                    )
                    .semantics { heading() },
            )
            GameSettingsContent(
                viewModel = viewModel,
                page = page,
                onPageChange = { onPageChange(it) },
                onOpenControlProfiles = onOpenControlProfiles,
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f),
            )
        }
    }
}

@Composable
private fun PauseCategoryItem(
    title: String,
    icon: ImageVector,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val shape = MaterialTheme.shapes.large
    val container = if (selected) {
        MaterialTheme.colorScheme.primaryContainer
    } else {
        MaterialTheme.colorScheme.surfaceContainerLow.copy(alpha = 0.55f)
    }
    val content = if (selected) {
        MaterialTheme.colorScheme.onPrimaryContainer
    } else {
        MaterialTheme.colorScheme.onSurface
    }
    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .selectable(selected = selected, onClick = onClick, role = Role.Tab),
        shape = shape,
        color = container,
        contentColor = content,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = MaterialTheme.spacing.touchTarget)
                .padding(
                    horizontal = MaterialTheme.spacing.sm,
                    vertical = MaterialTheme.spacing.xs,
                ),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            // Ícone decorativo: o papel de Tab anuncia a categoria.
            Icon(
                imageVector = icon,
                contentDescription = null,
                modifier = Modifier.size(MaterialTheme.spacing.xxl),
            )
            Text(
                text = title,
                style = MaterialTheme.typography.titleSmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/** Pílula de categoria para a folha estreita (mesma linguagem visual do item). */
@Composable
private fun PauseCategoryPill(
    title: String,
    icon: ImageVector,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val shape = MaterialTheme.shapes.large
    val container = if (selected) {
        MaterialTheme.colorScheme.primaryContainer
    } else {
        MaterialTheme.colorScheme.surfaceContainerLow.copy(alpha = 0.78f)
    }
    val content = if (selected) {
        MaterialTheme.colorScheme.onPrimaryContainer
    } else {
        MaterialTheme.colorScheme.onSurface
    }
    Surface(
        modifier = Modifier
            .clip(shape)
            .selectable(selected = selected, onClick = onClick, role = Role.Tab),
        shape = shape,
        color = container,
        contentColor = content,
    ) {
        Row(
            modifier = Modifier
                .heightIn(min = MaterialTheme.spacing.touchTarget)
                .padding(
                    horizontal = MaterialTheme.spacing.md,
                    vertical = MaterialTheme.spacing.xs,
                ),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                modifier = Modifier.size(MaterialTheme.spacing.xl),
            )
            Text(
                text = title,
                style = MaterialTheme.typography.titleSmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun PauseSlotRow(
    slot: SaveSlotInfo,
    enabled: Boolean,
    busyLabel: String?,
    feedback: String?,
    feedbackError: Boolean,
    onSave: () -> Unit,
    onLoad: () -> Unit,
) {
    val busy = busyLabel != null
    val actionsEnabled = enabled && !busy
    val dateFormat = remember { SimpleDateFormat("dd/MM/yyyy HH:mm", Locale.getDefault()) }
    val savedAtText = remember(slot.savedAt) {
        if (slot.exists && slot.savedAt > 0L) {
            dateFormat.format(Date(slot.savedAt))
        } else {
            ""
        }
    }
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = MaterialTheme.shapes.large,
        color = if (busy) {
            MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.78f)
        } else {
            MaterialTheme.colorScheme.surfaceContainerLow.copy(alpha = 0.78f)
        },
        shadowElevation = MaterialTheme.spacing.xs,
    ) {
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            // Abaixo de ~336dp (sectionXl × 3,5) miniatura + textos +
            // dois botões não cabem lado a lado: empilha as ações.
            val stacked = maxWidth < MaterialTheme.spacing.sectionXl * 3.5f
            if (stacked) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(MaterialTheme.spacing.md),
                    verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
                ) {
                    PauseSlotHeader(
                        slot = slot,
                        savedAtText = savedAtText,
                        busy = busy,
                        busyLabel = busyLabel,
                        feedback = feedback,
                        feedbackError = feedbackError,
                    )
                    SlotActionButtons(
                        actionsEnabled = actionsEnabled,
                        canLoad = slot.exists,
                        onSave = onSave,
                        onLoad = onLoad,
                        fill = true,
                    )
                }
            } else {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(
                            horizontal = MaterialTheme.spacing.md,
                            vertical = MaterialTheme.spacing.xs,
                        ),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
                ) {
                    PauseSlotHeader(
                        slot = slot,
                        savedAtText = savedAtText,
                        busy = busy,
                        busyLabel = busyLabel,
                        feedback = feedback,
                        feedbackError = feedbackError,
                        modifier = Modifier.weight(1f),
                    )
                    SlotActionButtons(
                        actionsEnabled = actionsEnabled,
                        canLoad = slot.exists,
                        onSave = onSave,
                        onLoad = onLoad,
                        fill = false,
                    )
                }
            }
        }
    }
}

@Composable
private fun PauseSlotHeader(
    slot: SaveSlotInfo,
    savedAtText: String,
    busy: Boolean,
    busyLabel: String?,
    feedback: String?,
    feedbackError: Boolean,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.md),
    ) {
        Box(
            modifier = Modifier
                .width(MaterialTheme.spacing.sectionLg)
                .aspectRatio(16f / 9f)
                .clip(MaterialTheme.shapes.medium)
                .background(MaterialTheme.colorScheme.surfaceContainerHighest),
            contentAlignment = Alignment.Center,
        ) {
            if (slot.exists && slot.previewFile.isFile) {
                SavePreviewImage(
                    file = slot.previewFile,
                    version = slot.savedAt,
                )
            } else {
                Icon(
                    imageVector = Icons.Filled.Save,
                    contentDescription = null,
                    modifier = Modifier.size(MaterialTheme.spacing.xxl),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Surface(
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .padding(MaterialTheme.spacing.xs),
                shape = MaterialTheme.shapes.small,
                color = MaterialTheme.colorScheme.primary,
                contentColor = MaterialTheme.colorScheme.onPrimary,
            ) {
                Text(
                    text = slot.slot.toString(),
                    modifier = Modifier.padding(
                        horizontal = MaterialTheme.spacing.sm,
                        vertical = MaterialTheme.spacing.xs,
                    ),
                    style = MaterialTheme.typography.labelSmall,
                )
            }
        }
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.xs),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
            ) {
                Text(
                    text = stringResource(R.string.saves_slot_title, slot.slot),
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (busy) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(MaterialTheme.spacing.lg),
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
            }
            val secondary = when {
                busy && busyLabel != null -> busyLabel to MaterialTheme.colorScheme.primary
                feedback != null -> feedback to if (feedbackError) {
                    MaterialTheme.colorScheme.error
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                }
                slot.exists -> savedAtText to MaterialTheme.colorScheme.onSurfaceVariant
                else -> stringResource(R.string.saves_slot_empty) to
                    MaterialTheme.colorScheme.onSurfaceVariant
            }
            Text(
                text = secondary.first,
                style = MaterialTheme.typography.bodySmall,
                color = secondary.second,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun SlotActionButtons(
    actionsEnabled: Boolean,
    canLoad: Boolean,
    onSave: () -> Unit,
    onLoad: () -> Unit,
    fill: Boolean,
) {
    Row(
        modifier = if (fill) Modifier.fillMaxWidth() else Modifier,
        horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val baseModifier = Modifier.heightIn(min = MaterialTheme.spacing.touchTarget)
        FilledTonalButton(
            onClick = onSave,
            enabled = actionsEnabled,
            modifier = if (fill) baseModifier.weight(1f) else baseModifier,
            contentPadding = PaddingValues(
                horizontal = MaterialTheme.spacing.md,
                vertical = MaterialTheme.spacing.xs,
            ),
        ) {
            Text(
                text = stringResource(R.string.action_save),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        OutlinedButton(
            onClick = onLoad,
            enabled = actionsEnabled && canLoad,
            modifier = if (fill) baseModifier.weight(1f) else baseModifier,
            contentPadding = PaddingValues(
                horizontal = MaterialTheme.spacing.md,
                vertical = MaterialTheme.spacing.xs,
            ),
        ) {
            Text(
                text = stringResource(R.string.action_load),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
