package com.mdgemu

/**
 * Estimador de FPS por janela deslizante sobre o contador total de
 * quadros (Presents) do núcleo.
 *
 * Por que não contar quadros por janela fixa de 500ms (o que o
 * [GameSession] fazia antes): a 5 fps, uma janela de 500ms contém só
 * 2–3 quadros, e os tempos de quadro do emulador são muito irregulares
 * (um único quadro pode levar 600ms–1s: compilação JIT, draw grande,
 * upload de textura). Qualquer janela sem um Present completo media
 * exatamente 0 por divisão inteira — e esse 0 ficava na tela pelos
 * próximos 500ms, mesmo com o jogo rodando a ~5 fps de média. O usuário
 * via "5 fps, mas o contador cai para 0".
 *
 * Aqui a taxa é calculada sobre os últimos 2 segundos de amostras
 * (uma amostra por poll de `refreshStats()`, ~500ms): a 5 fps são ~10
 * quadros por janela, e um stall de até ~1s remove no máximo ~5 deles —
 * o número cai para 2–3, nunca para 0 de forma espúria. Só vira 0 de
 * verdade se nenhum quadro for apresentado durante a janela inteira
 * (jogo pausado, congelado ou em carga longa), que é o comportamento
 * correto. A troca é um atraso de ~2s para refletir mudanças reais de
 * taxa — aceitável para um contador de HUD.
 *
 * A classe é pura (sem dependências Android) para ser testada na JVM.
 * Tempo em milissegundos de [android.os.SystemClock.elapsedRealtime].
 */
class FpsEstimator(
    /** Tamanho da janela deslizante. 2s equilibra suavidade e resposta. */
    private val windowMs: Long = 2000L,
) {
    /** Amostras (tempo, quadros totais), em ordem crescente de tempo. */
    private val samples = ArrayDeque<Pair<Long, Long>>()
    private var currentFps = 0

    /**
     * Registra uma amostra e devolve o FPS estimado no momento.
     *
     * - Contador zerado (novo jogo / reinício): o total de quadros cai,
     *   então o histórico é descartado e a estimativa recomeça.
     * - Amostras fora da janela são descartadas, mantendo sempre ao
     *   menos 2 (a mais antiga é a referência do cálculo).
     * - Com menos de 2 amostras, ou janela menor que 250ms, mantém o
     *   valor anterior (evita divisão por janela minúscula e o 0 do
     *   arranque).
     */
    fun sample(nowMs: Long, totalFrames: Long): Int {
        if (samples.isNotEmpty() && totalFrames < samples.last().second) {
            samples.clear()
            currentFps = 0
        }
        samples.addLast(nowMs to totalFrames)
        while (samples.size > 2 && nowMs - samples.first().first > windowMs) {
            samples.removeFirst()
        }
        val (oldestTime, oldestFrames) = samples.first()
        val elapsed = nowMs - oldestTime
        if (samples.size >= 2 && elapsed >= 250) {
            val deltaFrames = totalFrames - oldestFrames
            // Arredondamento (não truncamento): a 5 fps o truncamento
            // inteiro já derrubava 1 fps do valor exibido.
            currentFps = ((deltaFrames * 1000 + elapsed / 2) / elapsed)
                .toInt()
                .coerceAtLeast(0)
        }
        return currentFps
    }

    /** Descarta o histórico e volta a 0 (fim de sessão / novo jogo). */
    fun reset() {
        samples.clear()
        currentFps = 0
    }
}
