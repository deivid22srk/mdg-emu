package com.mdgemu.install

import java.io.File

/**
 * Imagem de CD (`.bin` + `.cue`, ou `.iso` solto) vista como um fluxo de
 * bytes lógicos — os 2048 bytes de dados de usuário de cada setor.
 *
 * Um setor cru de CD tem 2352 bytes (12 de sync + 4 de cabeçalho + dados +
 * EDC/ECC). O que o filesystem (ISO9660) e os arquivos enxergam são só os
 * dados de usuário:
 *
 * | modo         | setor cru | dados começam em | dados por setor |
 * |--------------|-----------|------------------|-----------------|
 * | MODE1/2352   | 2352      | 16               | 2048            |
 * | MODE2/2352   | 2352      | 24               | 2048 (Form 1)   |
 * | MODE1/2048   | 2048      | 0                | 2048            |
 * | MODE2/2048   | 2048      | 0                | 2048            |
 * | .iso (2048)  | 2048      | 0                | 2048            |
 *
 * No MODE2/2352 o sub-cabeçalho (8 bytes, offset 16..23) diz a forma do
 * setor (Form 1 = 2048 bytes de dados, Form 2 = 2324). O filesystem e os
 * arquivos ISO9660 vivem em setores Form 1; ler 2048 bytes a partir do
 * offset 24 é correto para eles (e inofensivo para Form 2, cujos primeiros
 * 2048 bytes também são dados).
 *
 * A trilha de dados pode não começar no setor 0 do `.bin` (CDs multi-trilha);
 * [startSector] é o setor onde ela começa (INDEX 01 do .cue, em frames).
 */
class CdImage(
    private val raw: SeekableInput,
    /** Tamanho do setor cru (2352 ou 2048). */
    val sectorSize: Int,
    /** Offset dos dados de usuário dentro do setor cru. */
    val dataOffset: Int,
    /** Setor cru onde a trilha de dados começa (INDEX 01 do .cue). */
    val startSector: Long = 0,
) : SeekableInput {

    companion object {
        /** Tamanho dos dados de usuário por setor (sempre 2048 no ISO9660). */
        const val USER_DATA_SIZE = 2048

        /** Cria a imagem a partir de um `.cue` + `.bin` (trilha de dados). */
        fun fromCue(binFile: File, cue: CueSheet): CdImage {
            val track = cue.dataTrack
                ?: error("o .cue não tem trilha de dados (MODE1/MODE2)")
            val (sectorSize, dataOffset) = when (track.mode.uppercase()) {
                "MODE1/2352" -> 2352 to 16
                "MODE2/2352" -> 2352 to 24
                "MODE1/2048", "MODE2/2048" -> 2048 to 0
                else -> error("modo de trilha não suportado: ${track.mode}")
            }
            return CdImage(
                raw = RandomAccessFileInput(binFile),
                sectorSize = sectorSize,
                dataOffset = dataOffset,
                startSector = track.startFrames,
            )
        }

        /** Cria a imagem a partir de um `.iso` solto (setores de 2048). */
        fun fromIso(isoFile: File): CdImage =
            CdImage(
                raw = RandomAccessFileInput(isoFile),
                sectorSize = 2048,
                dataOffset = 0,
            )
    }

    /** Quantidade de setores lógicos (de dados) na trilha. */
    val sectorCount: Long
        get() {
            val rawSectors = raw.size() / sectorSize
            return (rawSectors - startSector).coerceAtLeast(0)
        }

    override fun size(): Long = sectorCount * USER_DATA_SIZE

    override fun readAt(offset: Long, buf: ByteArray, off: Int, len: Int): Int {
        if (offset < 0 || offset >= size() || len <= 0) return 0
        var total = 0
        var at = offset
        var dst = off
        var remaining = minOf(len, (size() - offset).toInt())
        val sectorBuf = ByteArray(USER_DATA_SIZE)
        while (remaining > 0) {
            val sector = at / USER_DATA_SIZE
            val within = (at % USER_DATA_SIZE).toInt()
            val rawOff = (startSector + sector) * sectorSize + dataOffset + within
            val want = minOf(remaining, USER_DATA_SIZE - within)
            // Lê o setor cru inteiro de uma vez se for o caso comum (setor
            // inteiro a partir do início); senão, lê só o trecho.
            val got = if (within == 0 && want == USER_DATA_SIZE) {
                raw.readAt(rawOff, sectorBuf, 0, USER_DATA_SIZE).also {
                    sectorBuf.copyInto(buf, dst, 0, it)
                }
            } else {
                raw.readAt(rawOff, buf, dst, want)
            }
            if (got <= 0) break
            total += got
            at += got
            dst += got
            remaining -= got
        }
        return total
    }

    override fun close() = raw.close()
}
