package com.mdgemu

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Testes do [FpsEstimator]. Os cenários alimentam o estimador com as
 * mesmas amostras que o `refreshStats()` do [GameSession] veria (um poll
 * a cada ~500ms com o contador total de Presents do núcleo).
 */
class FpsEstimatorTest {

    /** 5 fps estáveis (um quadro a cada 200ms), polls a cada 500ms. */
    @Test
    fun `5 fps estavel mostra 5 sem cair para 0`() {
        val est = FpsEstimator()
        val values = (0L..5000L step 500L).map { t -> est.sample(t, t / 200) }
        // O 1º poll é o arranque (0); do 2º em diante tem que ser ~5.
        assertEquals(0, values[0])
        for (i in 1 until values.size) {
            assertTrue("poll $i marcou ${values[i]}, esperado 4..6", values[i] in 4..6)
        }
    }

    /**
     * O caso do usuário: 5 fps com um stall de 700ms sem nenhum Present.
     * A fórmula antiga marcava 0 no poll do fim do stall; a nova não.
     */
    @Test
    fun `5 fps com stall de 700ms nao cai para 0`() {
        val est = FpsEstimator()
        // Quadros a cada 200ms até 1400ms, stall 1500–2200ms, volta a 200ms.
        val frameTimes = (200L..1400L step 200L).toList() +
            (2400L..4000L step 200L).toList()
        val values = (0L..4000L step 500L).map { t ->
            est.sample(t, frameTimes.count { it <= t }.toLong())
        }
        // No poll de t=2000 (fim do stall) a taxa real dos últimos 2s é
        // ~3.5 fps; a fórmula antiga marcava 0 aqui.
        assertEquals(4, values[4])
        for (i in 1 until values.size) {
            assertTrue("poll $i marcou ${values[i]}, esperado >= 2", values[i] >= 2)
        }
    }

    /** A fórmula antiga, no mesmo cenário do teste anterior, marcava 0. */
    @Test
    fun `formula antiga marcava 0 no stall (reproducao do bug)`() {
        val frameTimes = (200L..1400L step 200L).toList() +
            (2400L..4000L step 200L).toList()
        var lastFpsAt = 0L
        var lastFrames = 0L
        var currentFps = 0
        val shown = (0L..4000L step 500L).map { now ->
            val frames = frameTimes.count { it <= now }.toLong()
            if (lastFpsAt == 0L) {
                lastFpsAt = now
                lastFrames = frames
            } else if (now - lastFpsAt >= 500) {
                currentFps = (((frames - lastFrames) * 1000) / (now - lastFpsAt))
                    .toInt()
                    .coerceAtLeast(0)
                lastFrames = frames
                lastFpsAt = now
            }
            currentFps
        }
        // t=2000: 0 quadros na janela de 500ms -> 0, com o jogo a ~4 fps.
        assertEquals(0, shown[4])
    }

    /** Sem quadros por mais de 2s, o contador vai a 0 — e é verdade. */
    @Test
    fun `sem quadros por 3s vira 0`() {
        val est = FpsEstimator()
        val values = (0L..5000L step 500L).map { t ->
            // 5 fps até 2000ms, depois o contador congela em 10.
            est.sample(t, minOf(t / 200, 10L))
        }
        assertEquals(0, values[8]) // t=4000: 2s sem quadro
        assertEquals(0, values[10]) // t=5000: 3s sem quadro
        assertTrue(values.all { it >= 0 })
    }

    /** Mudança de 5 para 30 fps converge em ~2s. */
    @Test
    fun `mudanca de 5 para 30 fps converge`() {
        val est = FpsEstimator()
        val values = (0L..5000L step 500L).map { t ->
            val frames = if (t <= 2000) t / 200 else 10 + (t - 2000) / 33
            est.sample(t, frames)
        }
        assertEquals(18, values[6]) // t=3000: já subiu
        assertEquals(30, values[8]) // t=4000: convergiu
        assertEquals(30, values[10])
    }

    /** Contador zerado (novo jogo) re-semeia sem valores absurdos. */
    @Test
    fun `contador zerado re-semeia`() {
        val est = FpsEstimator()
        val values = (0L..2000L step 500L).map { t -> est.sample(t, t / 200) }
        assertEquals(5, values[4])
        // Novo jogo: o total volta a 0 e recomeça a 5 fps.
        val afterReset = listOf(
            est.sample(2500, 0),
            est.sample(3000, 2),
            est.sample(3500, 5),
        )
        assertEquals(0, afterReset[0])
        assertEquals(4, afterReset[1])
        assertEquals(5, afterReset[2])
        assertTrue(afterReset.all { it in 0..6 })
    }

    /** Dois polls quase juntos logo após o reset não explodem a conta. */
    @Test
    fun `polls quase juntos apos reset nao explodem a conta`() {
        val est = FpsEstimator()
        assertEquals(0, est.sample(0, 0))
        // 10ms depois, com +1 quadro: janela < 250ms, mantém 0 (não 100 fps).
        assertEquals(0, est.sample(10, 1))
        assertEquals(4, est.sample(500, 2))
        assertEquals(5, est.sample(1000, 5))
    }
}
