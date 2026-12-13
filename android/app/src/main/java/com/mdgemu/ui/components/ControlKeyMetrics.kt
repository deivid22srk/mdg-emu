package com.mdgemu.ui.components

import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.mdgemu.data.LAYOUT_REFERENCE_HEIGHT_DP
import com.mdgemu.data.LAYOUT_REFERENCE_WIDTH_DP

/**
 * Tamanho dos botões posicionáveis (teclas do teclado virtual e botões
 * extras do gamepad) — UM só lugar para mudar o tamanho.
 *
 * O segredo que este módulo esconde é "quanto mede uma tecla": antes, a
 * mesma decisão vivia em 3 lugares com 2 fórmulas diferentes — o overlay
 * do teclado media por fração da tela (`maxWidth/14`, `maxHeight/4`, o
 * que fazia teclas de ~77dp de altura numa tela 800×360dp e ~116dp numa
 * 960×540dp), o overlay do gamepad usava 54dp fixos, e a prévia do editor
 * repetia a grade 14×4. Agora o tamanho é fixo em dp, igual ao do
 * gamepad, e a prévia do editor usa a mesma base em proporção ao canvas.
 *
 * Limites conhecidos: tecla fixa em dp com posições em fração assume
 * tela de ao menos 360dp de altura (o piso do desenho dos clusters);
 * abaixo disso — ou com a escala do touch acima de 1,0 — as teclas podem
 * se encostar. O padrão é escala 1,0 e o editor permite mover as teclas.
 */
object ControlKeyMetrics {
    /** Lado da tecla do teclado virtual, em dp, antes da escala do touch. */
    val keyboardKeySize: Dp = 48.dp

    /** Lado do botão extra do gamepad — o mesmo do overlay do gamepad. */
    val gamepadExtraSize: Dp = 54.dp

    /**
     * Largura da pílula (SELECT/START) em múltiplos da altura — o mesmo
     * fator do overlay (HoldControl, em GamepadOverlay.kt) e da prévia do
     * editor, para a pílula caber o rótulo sem truncar ("SELECT").
     */
    const val gamepadPillWidthFactor: Float = 1.55f

    /** Escala do touch com os limites do slider do app (0,75..1,5). */
    fun clampTouchScale(touchScale: Float): Float = touchScale.coerceIn(0.75f, 1.5f)

    /**
     * Lado da prévia de um botão no canvas do editor: a mesma base em dp,
     * em proporção ao canvas, com UM só fator — o menor dos dois eixos —
     * para a tecla continuar quadrada na prévia. O canvas é 16:9 e a tela
     * de referência é 800×360dp, então os dois fatores diferem; usar um
     * por eixo esticaria a tecla, e usar o maior faria as teclas se
     * sobreporem na prévia. A prévia continua aproximada, mas usa a mesma
     * base do overlay — não mais a grade 14×4.
     */
    fun previewKeySize(canvasWidth: Dp, canvasHeight: Dp, base: Dp): Dp =
        minOf(
            canvasWidth * (base.value / LAYOUT_REFERENCE_WIDTH_DP),
            canvasHeight * (base.value / LAYOUT_REFERENCE_HEIGHT_DP),
        )
}
