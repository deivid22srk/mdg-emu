package com.mdgemu.install

import java.io.File
import java.io.OutputStream

/**
 * Leitor do filesystem ISO9660 (o filesystem dos CDs de jogos).
 *
 * Layout: o Primary Volume Descriptor (PVD) está no setor lógico 16. Ele
 * traz o registro do diretório raiz (LBA + tamanho). Cada diretório é uma
 * sequência de registros de 34+ bytes: tamanho do registro, LBA do arquivo,
 * tamanho, flags (0x02 = diretório), tamanho do nome e o nome (8.3
 * maiúsculo, com sufixo de versão ";1" nos arquivos).
 *
 * Validado contra o BIN real do Antz (MODE2/2352): o PVD está no setor 16,
 * volume "ANTZEXTREMERAC", raiz LBA 23, 35 arquivos (SETUP.EXE, DATA1.CAB,
 * DATA2.CAB, ...). Os nomes 8.3 maiúsculos são os do instalador; os nomes
 * reais do jogo vêm do CAB InstallShield ([InstallShieldCab]).
 *
 * Os setores lógicos têm 2048 bytes; [input] já é o fluxo de dados de
 * usuário (ver [CdImage]).
 */
class Iso9660Reader(private val input: SeekableInput) {

    companion object {
        const val SECTOR_SIZE = 2048
        const val PVD_SECTOR = 16L
    }

    data class IsoFile(
        /** Caminho relativo, com '/' (ex.: "DIRECTX/DSETUP.DLL"). */
        val path: String,
        val size: Long,
        /** LBA (setor lógico) onde os dados começam. */
        val lba: Long,
    )

    private val rootLba: Long
    private val rootSize: Long

    init {
        val pvd = ByteArray(SECTOR_SIZE)
        input.readFully(PVD_SECTOR * SECTOR_SIZE, pvd)
        if (pvd[0].toInt() != 1) error("o setor 16 não é um Primary Volume Descriptor")
        if (String(pvd, 1, 5, Charsets.US_ASCII) != "CD001") {
            error("assinatura ISO9660 (CD001) ausente no setor 16")
        }
        if (pvd[6].toInt() != 1) error("versão do PVD diferente de 1")
        // Registro do diretório raiz: offset 156 dentro do PVD (34 bytes).
        rootLba = Le.u32(pvd, 156 + 2)
        rootSize = Le.u32(pvd, 156 + 10)
        if (rootSize <= 0 || rootSize > input.size()) {
            error("diretório raiz inválido (LBA=$rootLba, tamanho=$rootSize)")
        }
    }

    /** Rótulo do volume (ex.: "ANTZEXTREMERAC"), ou "" se vazio. */
    fun volumeLabel(): String {
        val pvd = ByteArray(SECTOR_SIZE)
        input.readFully(PVD_SECTOR * SECTOR_SIZE, pvd)
        return String(pvd, 40, 32, Charsets.US_ASCII).trim()
    }

    /** Lista todos os arquivos (recursivo), ordenados por caminho. */
    fun listFiles(): List<IsoFile> {
        val out = ArrayList<IsoFile>()
        val rootData = readSectors(rootLba, rootSize)
        walkDir(rootData, "", out)
        return out.sortedBy { it.path.lowercase() }
    }

    /** Soma dos tamanhos de todos os arquivos (para o cálculo de espaço). */
    fun totalFileBytes(): Long = listFiles().sumOf { it.size }

    /**
     * Extrai [file] para [out], com progresso em bytes escritos.
     * [onProgress] recebe os bytes já escritos (0..size); [isCancelled]
     * aborta a extração.
     */
    fun extractFile(
        file: IsoFile,
        out: OutputStream,
        onProgress: (Long) -> Unit = {},
        isCancelled: () -> Boolean = { false },
    ) {
        var remaining = file.size
        var sector = file.lba
        val buf = ByteArray(SECTOR_SIZE)
        var written = 0L
        while (remaining > 0) {
            if (isCancelled()) error("instalação cancelada")
            val want = minOf(remaining, SECTOR_SIZE.toLong()).toInt()
            input.readFully(sector * SECTOR_SIZE, buf, 0, want)
            out.write(buf, 0, want)
            written += want
            remaining -= want
            sector++
            onProgress(written)
        }
    }

    /** Lê [size] bytes a partir do setor [lba] (atravessa setores). */
    private fun readSectors(lba: Long, size: Long): ByteArray {
        val out = ByteArray(size.toInt())
        input.readFully(lba * SECTOR_SIZE, out)
        return out
    }

    /** Caminha um diretório (dados já lidos) e coleta os arquivos. */
    private fun walkDir(data: ByteArray, prefix: String, out: MutableList<IsoFile>) {
        var pos = 0
        while (pos < data.size) {
            val recLen = data[pos].toInt() and 0xFF
            if (recLen == 0) {
                // Fim dos registros neste setor: pula para o próximo.
                pos = ((pos / SECTOR_SIZE) + 1) * SECTOR_SIZE
                continue
            }
            if (pos + recLen > data.size) break
            val lba = Le.u32(data, pos + 2)
            val size = Le.u32(data, pos + 10)
            val flags = data[pos + 25].toInt() and 0xFF
            val nameLen = data[pos + 32].toInt() and 0xFF
            val rawName = data.copyOfRange(pos + 33, pos + 33 + nameLen)
            val isDir = (flags and 0x02) != 0
            if (rawName.size == 1 && (rawName[0] == 0.toByte() || rawName[0] == 1.toByte())) {
                // "." e ".." — ignora.
            } else {
                val name = String(rawName, Charsets.US_ASCII).substringBefore(';')
                val path = if (prefix.isEmpty()) name else "$prefix/$name"
                if (isDir) {
                    walkDir(readSectors(lba, size), path, out)
                } else {
                    out.add(IsoFile(path, size, lba))
                }
            }
            pos += recLen
        }
    }
}

/** Abre um `.iso` ou um `.bin`+`.cue` como [Iso9660Reader]. */
object IsoImage {
    fun openIso(isoFile: File): Iso9660Reader =
        Iso9660Reader(CdImage.fromIso(isoFile))

    fun openBinCue(binFile: File, cueFile: File): Iso9660Reader {
        val cue = CueFile.parse(cueFile.readText(Charsets.UTF_8))
        return Iso9660Reader(CdImage.fromCue(binFile, cue))
    }
}
