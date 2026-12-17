package com.mdgemu.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowLeft
import androidx.compose.material.icons.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import com.mdgemu.R
import com.mdgemu.ui.theme.spacing

/** Passo de cada toque nos botões de mover (2% da tela): ajuste fino sem
 * campo numérico — e o mesmo passo da grade do editor e das ações de
 * acessibilidade do canvas, então um nudge nunca sai da grade. */
const val MOVE_PAD_STEP = 0.02f

/**
 * Alternativa sem arrastar para posicionar um controle: quatro botões de
 * direção (IconButton do M3, 48dp cada) mais a posição atual em texto. O
 * TalkBack não enxerga o arraste, então o editor precisa deste caminho.
 * Cada toque move [MOVE_PAD_STEP] e o chamador persiste na hora.
 */
@Composable
fun MovePad(
    positionText: String,
    onMove: (dx: Float, dy: Float) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
    ) {
        Text(
            text = stringResource(R.string.drawer_move_label),
            style = MaterialTheme.typography.bodyMedium,
        )
        Text(
            text = positionText,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm)) {
            IconButton(onClick = { onMove(-MOVE_PAD_STEP, 0f) }) {
                Icon(
                    Icons.Filled.KeyboardArrowLeft,
                    contentDescription = stringResource(R.string.drawer_move_left),
                )
            }
            IconButton(onClick = { onMove(0f, -MOVE_PAD_STEP) }) {
                Icon(
                    Icons.Filled.KeyboardArrowUp,
                    contentDescription = stringResource(R.string.drawer_move_up),
                )
            }
            IconButton(onClick = { onMove(0f, MOVE_PAD_STEP) }) {
                Icon(
                    Icons.Filled.KeyboardArrowDown,
                    contentDescription = stringResource(R.string.drawer_move_down),
                )
            }
            IconButton(onClick = { onMove(MOVE_PAD_STEP, 0f) }) {
                Icon(
                    Icons.Filled.KeyboardArrowRight,
                    contentDescription = stringResource(R.string.drawer_move_right),
                )
            }
        }
    }
}
