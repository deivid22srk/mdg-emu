// Dimensões de componente do MDG Emu — literais .dp de componente moram
// AQUI (diretório de tema, isento da regra detektDesign), nunca nos
// call sites. Espaçamentos/paddings continuam vindo de
// MaterialTheme.spacing (Spacing.kt); isto é só geometria de componente
// com valor fixo (breakpoints, tetos, reservas calculadas).

package com.mdgemu.ui.theme

import androidx.compose.ui.unit.dp

/** Geometria da folha de papel da pausa (GamePauseOverlay). */
object PauseSheetDimens {
    /** Largura mínima p/ o modo de duas colunas da pausa. */
    val wideBreakpoint = 720.dp
    /** Altura mínima p/ as settings em duas colunas (não em pílulas). */
    val settingsWideMinHeight = 360.dp
    /** Abaixo desta altura a folha usa padding compacto. */
    val compactHeightMax = 420.dp
    /** Tetos da folha (a altura quase não é capada). */
    val sheetMaxWidth = 920.dp
    val sheetMaxHeight = 960.dp

    /** Reservas de sombra à direita/embaixo do corpo. */
    val shadowEnd = 16.dp
    val shadowBottom = 28.dp
    /** Respiro interno do bitmap da sombra distante (cabe o blur). */
    val shadowPad = 26.dp
    /** Deslocamentos das camadas de sombra (distante/próxima). */
    val farShadowShiftX = 3.dp
    val farShadowShiftY = 10.dp
    val nearShadowShiftX = 2.dp
    val nearShadowShiftY = 6.dp

    /** Raio do canto do corpo (extraLarge) usado no arco da dobra. */
    val cornerRadius = 32.dp
    /** Tamanho da aba dobrada do canto inferior direito. */
    val foldSize = 28.dp
    /** Deslocamento da sombra da aba (x e y). */
    val foldShadowOffset = (-2).dp
    /** Espessura da aresta (corda) da dobra. */
    val foldEdgeWidth = 1.2.dp

    /** Fitas adesivas dos cantos superiores. */
    val tapeWidth = 44.dp
    val tapeHeight = 24.dp
    val tapeInsetX = 4.dp
    val tapeLiftY = (-16).dp
    /** Espessura dos filetes longitudinais da fita. */
    val tapeStripeWidth = 1.dp
}
