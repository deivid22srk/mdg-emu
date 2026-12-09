package com.mdgemu.ui.components

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import com.mdgemu.GameEntry
import com.mdgemu.ui.theme.spacing
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Capa do jogo com carregamento assíncrono via SAF. Sem Coil: uma capa é um
 * bitmap local pequeno e o app não precisa de outra dependência.
 *
 * Fonte da imagem, em ordem: capa encontrada ao lado do `.exe` (preenche o
 * tile) → ícone extraído do PE (quadrado grande, centralizado sobre o
 * gradiente, sem cortar) → gradiente determinístico + iniciais, que também
 * é o fallback visual.
 *
 * O ícone ocupa 88% da largura do card como um quadrado: antes ele era
 * `fillMaxSize(0.72f)` dentro de um card 3:4 — 72% da largura mas só ~54%
 * da altura — e ficava um quadradinho perdido no meio de um card vazio,
 * ainda mais borrado porque o ícone extraído era pequeno (ver PeMetadata).
 * Com o quadrado de 88% o ícone fica o maior que o card permite, sem
 * distorção (Fit preserva a proporção) e sem encostar nas bordas.
 */
@Composable
fun GameCover(
    game: GameEntry,
    modifier: Modifier = Modifier,
    aspectRatio: Float = 3f / 4f,
    cornerRadius: Int = 24,
) {
    val context = LocalContext.current
    val imageUri = game.coverUri ?: game.iconUri
    val isIcon = game.coverUri == null && game.iconUri != null
    val bitmap by produceState<ImageBitmap?>(initialValue = null, key1 = imageUri) {
        val uri = imageUri
        value = if (uri == null) {
            null
        } else {
            withContext(Dispatchers.IO) {
                runCatching {
                    context.contentResolver.openInputStream(uri)?.use { stream ->
                        BitmapFactory.decodeStream(stream)?.asImageBitmap()
                    }
                }.getOrNull()
            }
        }
    }

    // O raio vem da API do componente (Int, em dp) e é resolvido para o token
    // de forma mais próximo da escala do tema (empate para cima), em vez de
    // construir um RoundedCornerShape inline.
    val shapes = MaterialTheme.shapes
    val shape = remember(cornerRadius, shapes) {
        when {
            cornerRadius < 8 -> shapes.extraSmall
            cornerRadius < 13 -> shapes.small
            cornerRadius < 19 -> shapes.medium
            cornerRadius < 25 -> shapes.large
            cornerRadius < 30 -> shapes.largeIncreased
            cornerRadius < 35 -> shapes.extraLarge
            cornerRadius < 41 -> shapes.extraLargeIncreased
            else -> shapes.extraExtraLarge
        }
    }
    val hue = (game.name.hashCode() and 0x7fffffff) % 360
    val start = Color.hsv(hue.toFloat(), 0.42f, 0.62f)
    val end = Color.hsv(((hue + 52) % 360).toFloat(), 0.55f, 0.35f)
    // O gradiente (shader) era realocado a cada recomposição do card.
    val gradient = remember(start, end) { Brush.linearGradient(listOf(start, end)) }

    Box(
        modifier = modifier
            .aspectRatio(aspectRatio)
            .clip(shape)
            .background(gradient)
            .semantics { contentDescription = game.name },
        contentAlignment = Alignment.Center,
    ) {
        if (bitmap != null) {
            if (isIcon) {
                // Ícone: quadrado com 88% da largura do card, sem cortar.
                Image(
                    bitmap = bitmap!!,
                    contentDescription = game.name,
                    modifier = Modifier.fillMaxWidth(0.88f).aspectRatio(1f),
                    contentScale = ContentScale.Fit,
                )
            } else {
                // Capa: preenche o card (corta o que sobrar).
                Image(
                    bitmap = bitmap!!,
                    contentDescription = game.name,
                    modifier = Modifier.fillMaxSize(),
                    contentScale = ContentScale.Crop,
                )
            }
        } else {
            Text(
                text = game.initials,
                modifier = Modifier.padding(MaterialTheme.spacing.md),
                style = MaterialTheme.typography.headlineLarge,
                fontWeight = FontWeight.Black,
                color = Color.White.copy(alpha = 0.92f),
            )
        }
    }
}
