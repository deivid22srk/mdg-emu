package com.mdgemu.ui.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.changedToDown
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/**
 * Mouse por toque para menus que selecionam por mouse (o sb4.exe lê a
 * posição dos globais do `WM_MOUSEMOVE` e o clique via
 * `GetKeyState(VK_LBUTTON)`):
 *
 * - arrastar o dedo move o cursor (sem botão segurado);
 * - tocar (toque curto, sem arrasto) clica na posição do toque.
 *
 * As coordenadas enviadas são as do cliente do guest (escala
 * proporcional ao tamanho da superfície). Um anel marca a posição
 * atual do cursor. É um modo à parte (alternância no HUD da tela do
 * jogo): ligado, esconde o overlay de gamepad/teclado.
 */
@Composable
fun MouseOverlay(
    guestWidth: Int,
    guestHeight: Int,
    onMouse: (x: Int, y: Int, buttons: Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    // Posição normalizada (0..1) do cursor na tela.
    var cursor by remember { mutableStateOf(Offset(0.5f, 0.5f)) }
    val currentOnMouse by rememberUpdatedState(onMouse)

    androidx.compose.foundation.layout.Box(
        modifier
            .fillMaxSize()
            .pointerInput(guestWidth, guestHeight) {
                fun send(o: Offset, buttons: Int) {
                    val gx = if (guestWidth > 0 && size.width > 0) {
                        (o.x / size.width * guestWidth).roundToInt().coerceIn(0, guestWidth - 1)
                    } else {
                        o.x.roundToInt()
                    }
                    val gy = if (guestHeight > 0 && size.height > 0) {
                        (o.y / size.height * guestHeight).roundToInt().coerceIn(0, guestHeight - 1)
                    } else {
                        o.y.roundToInt()
                    }
                    currentOnMouse(gx, gy, buttons)
                }

                awaitPointerEventScope {
                    while (true) {
                        val down = awaitPointerEvent().changes.firstOrNull { it.changedToDown() }
                            ?: continue
                        val startPos = down.position
                        val startTime = down.uptimeMillis
                        cursor = Offset(
                            if (size.width > 0) startPos.x / size.width else 0.5f,
                            if (size.height > 0) startPos.y / size.height else 0.5f,
                        )
                        send(startPos, 0)
                        down.consume()
                        var upPos = startPos
                        var upTime = startTime
                        var cancelled = false
                        while (true) {
                            val ev = awaitPointerEvent()
                            val ch = ev.changes.firstOrNull() ?: break
                            if (ch.changedToUp()) {
                                upPos = ch.position
                                upTime = ch.uptimeMillis
                                ch.consume()
                                break
                            }
                            if (ch.pressed) {
                                cursor = Offset(
                                    if (size.width > 0) ch.position.x / size.width else cursor.x,
                                    if (size.height > 0) ch.position.y / size.height else cursor.y,
                                )
                                send(ch.position, 0)
                                ch.consume()
                            } else {
                                cancelled = true
                                break
                            }
                        }
                        if (!cancelled) {
                            val dist = (upPos - startPos).getDistance()
                            if (upTime - startTime < 300 && dist < viewConfiguration.touchSlop * 2) {
                                cursor = Offset(
                                    if (size.width > 0) upPos.x / size.width else cursor.x,
                                    if (size.height > 0) upPos.y / size.height else cursor.y,
                                )
                                send(upPos, 1)
                                send(upPos, 0)
                            }
                        }
                    }
                }
            },
    ) {
        Canvas(Modifier.fillMaxSize()) {
            val center = Offset(cursor.x * size.width, cursor.y * size.height)
            drawCircle(
                color = Color.White.copy(alpha = 0.9f),
                radius = 10.dp.toPx(),
                center = center,
                style = Stroke(width = 2.dp.toPx()),
            )
            drawCircle(
                color = Color.White.copy(alpha = 0.9f),
                radius = 3.dp.toPx(),
                center = center,
            )
        }
    }
}
