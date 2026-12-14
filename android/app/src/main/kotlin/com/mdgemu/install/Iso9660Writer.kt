package com.mdgemu.install

import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Escritor ISO9660 (+ Joliet) — gera uma imagem de CD válida a partir de
 * uma lista de arquivos, em streaming (nunca segura a imagem inteira na
 * memória; cada arquivo é lido da fonte só na hora de escrever seus dados).
 *
 * Layout gerado:
 * - setores 0..15: área de sistema (zeros).
 * - setor 16: Primary Volume Descriptor (PVD), nomes 8.3 maiúsculos.
 * - setor 17: Supplementary Volume Descriptor (SVD) Joliet (escape `%E`,
 *   nomes longos em UCS-2BE, até 64 caracteres).
 * - setor 18: terminador do conjunto de descritores.
 * - setores 19+: tabelas de caminhos (L e M, do PVD e do Joliet), diretórios
 *   (PVD e Joliet — os dois apontam para os MESMOS dados de arquivo) e os
 *   dados dos arquivos.
 *
 * Os dois diretórios (PVD e Joliet) descrevem os mesmos arquivos e
 * diretórios; só os nomes mudam. O PVD usa nomes 8.3 com `~N` para
 * desambiguar (como no `BATMAN.ISO`: `BATMAN~1.PDF`); o Joliet usa o nome
 * real. Leitores que entendem Joliet (o [Iso9660Reader] e o leitor Rust
 * `emu-vfs`) veem os nomes longos; os demais veem os 8.3.
 *
 * Os arquivos de metadados do MDG Emu (`MDG-EMU.JSON` + `COVER.JPG`) são
 * arquivos comuns na raiz — entram na lista como qualquer outro (ver
 * [IsoMetadata]). No PVD o JSON vira `MDG-EMU.JSO` (extensão truncada
 * para 3 letras); no Joliet é `MDG-EMU.JSON`. O leitor procura os dois.
 *
 * Datas: fixas (2026-01-01 00:00:00 GMT) para a imagem ser determinística.
 */
object Iso9660Writer {

    /** Um arquivo a escrever no ISO: caminho, tamanho e fonte dos bytes. */
    data class SourceFile(
        /** Caminho dentro do ISO, com '/' (ex.: "Audio/sfx/pc/collide_1.wav"). */
        val path: String,
        /** Tamanho exato em bytes (o [writeTo] tem que escrever isso). */
        val size: Long,
        /** Escreve exatamente [size] bytes em [out]. */
        val writeTo: (OutputStream) -> Unit,
    )

    const val SECTOR_SIZE = 2048

    /** Escreve a imagem em [out]; devolve o tamanho total em bytes. */
    fun write(
        volumeLabel: String,
        files: List<SourceFile>,
        out: OutputStream,
        onProgress: (Long) -> Unit = {},
    ): Long {
        val tree = DirTree.build(files)
        val layout = LayoutFactory.plan(volumeLabel, tree)
        val writer = ImageWriter(layout, out, onProgress)
        writer.writeAll()
        return layout.totalBytes
    }

    // ------------------------------------------------------------------
    // Árvore de diretórios
    // ------------------------------------------------------------------

    /** Um arquivo dentro de um diretório, com seu nome 8.3 do PVD. */
    class FileEntry(
        val source: SourceFile,
        /** Nome do arquivo (último componente do caminho). */
        val name: String,
        /** Nome 8.3 único no PVD (sem ";1"). */
        var name83: String = "",
    ) {
        val size: Long get() = source.size
    }

    /** Nó de diretório (raiz = nome ""). */
    class DirNode(
        val name: String,
        val parent: DirNode?,
    ) {
        val subdirs = LinkedHashMap<String, DirNode>()
        val files = ArrayList<FileEntry>()
        /** Número no path table (1 = raiz). */
        var number: Int = 0
        /** Nome 8.3 no PVD (único entre os irmãos). */
        var name83: String = ""
        /** LBA do diretório no PVD / no Joliet. */
        var pvdLba: Long = 0
        var jolietLba: Long = 0
        /** Tamanho do diretório no PVD / no Joliet (bytes, múltiplo de 2048). */
        var pvdSize: Long = 0
        var jolietSize: Long = 0
    }

    /** Monta a árvore a partir dos caminhos (normaliza '\' para '/'). */
    object DirTree {
        fun build(files: List<SourceFile>): DirNode {
            val root = DirNode("", null)
            for (file in files) {
                val parts = file.path.replace('\\', '/').split('/').filter { it.isNotEmpty() }
                require(parts.isNotEmpty()) { "caminho vazio: ${file.path}" }
                var node = root
                for (dir in parts.dropLast(1)) {
                    node = node.subdirs.getOrPut(dir) { DirNode(dir, node) }
                }
                node.files.add(FileEntry(file, parts.last()))
            }
            // Numera os diretórios na ordem do path table (raiz = 1; os
            // demais por (pai, nome)) e gera os nomes 8.3 únicos.
            val all = ArrayList<DirNode>()
            fun collect(n: DirNode) {
                all.add(n)
                n.subdirs.values.sortedBy { it.name.lowercase() }.forEach(::collect)
            }
            collect(root)
            val ordered = all.sortedWith(
                compareBy<DirNode> { it.parent?.number ?: 0 }
                    .thenBy { it.name.lowercase() },
            )
            ordered.forEachIndexed { i, n -> n.number = i + 1 }
            root.name83 = "\u0000"
            // Nomes 8.3 únicos: arquivos e subdiretórios compartilham o
            // namespace de um diretório, então desambigua todos juntos.
            for (node in all) assign83(node)
            return root
        }

        /** Atribui o 8.3 a todos os filhos de [dir] (subdirs + arquivos). */
        private fun assign83(dir: DirNode) {
            val siblings = dir.subdirs.values.map { it.name to true } +
                dir.files.map { it.name to false }
            for (sub in dir.subdirs.values) {
                sub.name83 = disambiguate(siblings, sub.name, isDir = true)
            }
            for (entry in dir.files) {
                entry.name83 = disambiguate(siblings, entry.name, isDir = false)
            }
        }

        /**
         * Nome 8.3 único para [name] entre os [siblings] (nome, isDir).
         * Base: 8.3 maiúsculo, caracteres fora de [A-Z0-9_] viram '_'.
         * Colisão (por truncamento): o 2º vira `BASE~1`, o 3º `BASE~2`, ...
         * (base encurtada para caber em 8). Diretórios não têm extensão.
         */
        private fun disambiguate(
            siblings: List<Pair<String, Boolean>>,
            name: String,
            isDir: Boolean,
        ): String {
            val base83 = siblings.associateWith { (n, d) -> mangle83(n, d) }
            val mine = mangle83(name, isDir)
            // Quantos irmãos (antes de mim, por nome) têm o mesmo 8.3?
            var rank = 0
            for ((siblingName, siblingIsDir) in siblings) {
                if (siblingName == name && siblingIsDir == isDir) break
                if (base83[siblingName to siblingIsDir] == mine) rank++
            }
            if (rank == 0) return mine
            val dot = mine.lastIndexOf('.')
            return if (dot > 0) {
                val base = mine.substring(0, dot)
                val ext = mine.substring(dot + 1)
                "${base.take(6)}~$rank.$ext".take(8 + 1 + ext.length)
            } else {
                "${mine.take(6)}~$rank".take(8)
            }
        }

        /** 8.3 maiúsculo (sem desambiguar): base ≤8 + "." + ext ≤3. */
        fun mangle83(name: String, isDir: Boolean): String {
            val upper = name.uppercase()
            val dot = upper.lastIndexOf('.')
            val rawBase: String
            val rawExt: String
            if (!isDir && dot > 0) {
                rawBase = upper.substring(0, dot)
                rawExt = upper.substring(dot + 1)
            } else {
                rawBase = upper
                rawExt = ""
            }
            fun clean(s: String): String =
                s.map { c -> if (c in 'A'..'Z' || c in '0'..'9' || c == '_') c else '_' }
                    .joinToString("")
            val base = clean(rawBase).ifEmpty { "_" }.take(8)
            val ext = clean(rawExt).take(3)
            return if (isDir || ext.isEmpty()) base else "$base.$ext"
        }
    }

    // ------------------------------------------------------------------
    // Layout (LBAs)
    // ------------------------------------------------------------------

    private class Layout(
        val volumeLabel: String,
        val root: DirNode,
        val allDirs: List<DirNode>,
        val files: List<FileEntry>,
        val pvdPathTableLba: Long,
        val pvdPathTableSize: Int,
        val jolietPathTableLba: Long,
        val jolietPathTableSize: Int,
        val fileLbas: Map<FileEntry, Long>,
        val totalSectors: Long,
    ) {
        val totalBytes: Long get() = totalSectors * SECTOR_SIZE
    }

    private object LayoutFactory {
        fun plan(volumeLabel: String, root: DirNode): Layout {
            val allDirs = ArrayList<DirNode>()
            fun collect(n: DirNode) {
                allDirs.add(n)
                n.subdirs.values.sortedBy { it.name.lowercase() }.forEach(::collect)
            }
            collect(root)
            val files = ArrayList<FileEntry>()
            fun collectFiles(n: DirNode) {
                files.addAll(n.files)
                n.subdirs.values.forEach(::collectFiles)
            }
            collectFiles(root)

            for (dir in allDirs) {
                dir.pvdSize = dirRecordsSize(dir, joliet = false).toLong()
                dir.jolietSize = dirRecordsSize(dir, joliet = true).toLong()
            }
            val pvdPathSize = pathTableSize(allDirs, joliet = false)
            val jolietPathSize = pathTableSize(allDirs, joliet = true)

            var sector = 19L
            val pvdPathLba = sector
            sector += ceilDiv(pvdPathSize, SECTOR_SIZE)
            sector += ceilDiv(pvdPathSize, SECTOR_SIZE) // M
            val jolietPathLba = sector
            sector += ceilDiv(jolietPathSize, SECTOR_SIZE)
            sector += ceilDiv(jolietPathSize, SECTOR_SIZE) // M
            for (dir in allDirs) {
                dir.pvdLba = sector
                sector += dir.pvdSize / SECTOR_SIZE
            }
            for (dir in allDirs) {
                dir.jolietLba = sector
                sector += dir.jolietSize / SECTOR_SIZE
            }
            val fileLbas = LinkedHashMap<FileEntry, Long>()
            for (file in files) {
                fileLbas[file] = sector
                sector += ceilDiv(file.size, SECTOR_SIZE.toLong())
            }
            return Layout(
                volumeLabel = volumeLabel,
                root = root,
                allDirs = allDirs,
                files = files,
                pvdPathTableLba = pvdPathLba,
                pvdPathTableSize = pvdPathSize,
                jolietPathTableLba = jolietPathLba,
                jolietPathTableSize = jolietPathSize,
                fileLbas = fileLbas,
                totalSectors = sector,
            )
        }

        fun ceilDiv(a: Long, b: Long): Long = (a + b - 1) / b
        fun ceilDiv(a: Int, b: Int): Int = (a + b - 1) / b

        /** Bytes do diretório (registros + padding de setor). */
        fun dirRecordsSize(dir: DirNode, joliet: Boolean): Int {
            var pos = 0
            fun addRecord(nameLen: Int) {
                val len = 33 + nameLen + if ((33 + nameLen) % 2 == 1) 1 else 0
                if (pos % SECTOR_SIZE + len > SECTOR_SIZE) {
                    pos = ((pos / SECTOR_SIZE) + 1) * SECTOR_SIZE
                }
                pos += len
            }
            addRecord(1) // "."
            addRecord(1) // ".."
            for (sub in dir.subdirs.values.sortedBy { it.name.lowercase() }) {
                addRecord(if (joliet) sub.name.toUcs2().size else sub.name83.length)
            }
            for (f in dir.files.sortedBy { it.name.lowercase() }) {
                val nameLen = if (joliet) {
                    f.name.toUcs2().size
                } else {
                    f.name83.length + 2 // + ";1"
                }
                addRecord(nameLen)
            }
            return ceilDiv(pos, SECTOR_SIZE) * SECTOR_SIZE
        }

        /** Bytes de uma path table (L ou M — mesmo tamanho). */
        fun pathTableSize(dirs: List<DirNode>, joliet: Boolean): Int {
            var size = 0
            for (dir in dirs.sortedBy { it.number }) {
                val nameLen = if (dir.parent == null) {
                    1 // raiz: "\0"
                } else if (joliet) {
                    dir.name.toUcs2().size
                } else {
                    dir.name83.length
                }
                size += 8 + nameLen + if (nameLen % 2 == 1) 1 else 0
            }
            return size
        }
    }

    /** String em UCS-2BE (Joliet). */
    private fun String.toUcs2(): ByteArray {
        val out = ByteArray(length * 2)
        forEachIndexed { i, c ->
            out[i * 2] = (c.code ushr 8).toByte()
            out[i * 2 + 1] = (c.code and 0xFF).toByte()
        }
        return out
    }

    // ------------------------------------------------------------------
    // Escrita da imagem
    // ------------------------------------------------------------------

    private class ImageWriter(
        private val layout: Layout,
        private val out: OutputStream,
        private val onProgress: (Long) -> Unit,
    ) {
        private var written = 0L
        private val buf = ByteArray(SECTOR_SIZE)
        private val root: DirNode get() = layout.root

        fun writeAll() {
            repeat(16) { writeSector(ByteArray(SECTOR_SIZE)) }
            writeSector(buildVolumeDescriptor(joliet = false))
            writeSector(buildVolumeDescriptor(joliet = true))
            writeSector(buildTerminator())
            writeBytesPadded(buildPathTable(joliet = false, littleEndian = true))
            writeBytesPadded(buildPathTable(joliet = false, littleEndian = false))
            writeBytesPadded(buildPathTable(joliet = true, littleEndian = true))
            writeBytesPadded(buildPathTable(joliet = true, littleEndian = false))
            for (dir in layout.allDirs) writeDir(dir, joliet = false)
            for (dir in layout.allDirs) writeDir(dir, joliet = true)
            for (file in layout.files) writeFileData(file)
        }

        private fun writeSector(bytes: ByteArray) {
            require(bytes.size == SECTOR_SIZE)
            out.write(bytes)
            written += SECTOR_SIZE
            onProgress(written)
        }

        private fun writeBytesPadded(bytes: ByteArray) {
            var pos = 0
            while (pos < bytes.size) {
                val n = minOf(SECTOR_SIZE, bytes.size - pos)
                buf.fill(0)
                bytes.copyInto(buf, 0, pos, pos + n)
                out.write(buf)
                written += SECTOR_SIZE
                onProgress(written)
                pos += n
            }
        }

        private fun writeDir(dir: DirNode, joliet: Boolean) {
            writeBytesPadded(buildDirRecords(dir, joliet))
        }

        private fun writeFileData(file: FileEntry) {
            val lba = layout.fileLbas.getValue(file)
            val start = lba * SECTOR_SIZE
            require(written == start) { "LBA fora de ordem: esperado $start, escrito $written" }
            val counting = CountingOutputStream(out) { n ->
                written += n
                onProgress(written)
            }
            file.source.writeTo(counting)
            require(counting.count == file.size) {
                "arquivo ${file.source.path} escreveu ${counting.count} bytes, esperado ${file.size}"
            }
            val pad = ((SECTOR_SIZE - (file.size % SECTOR_SIZE)) % SECTOR_SIZE).toInt()
            if (pad > 0) {
                out.write(ByteArray(pad))
                written += pad
                onProgress(written)
            }
        }

        // ---- Descritores de volume ----

        private fun buildVolumeDescriptor(joliet: Boolean): ByteArray {
            val b = ByteBuffer.allocate(SECTOR_SIZE).order(ByteOrder.LITTLE_ENDIAN)
            b.put(if (joliet) 2 else 1) // 1 = PVD, 2 = SVD
            b.put("CD001".toByteArray(Charsets.US_ASCII))
            b.put(1) // versão
            b.put(0)
            b.position(8)
            b.put(" ".repeat(32).toByteArray(Charsets.US_ASCII)) // system id
            b.position(40)
            if (joliet) {
                val label = layout.volumeLabel.take(16).toUcs2()
                b.put(label)
                repeat(32 - label.size) { b.put(0) }
            } else {
                val label = layout.volumeLabel.uppercase()
                    .map { c -> if (c in 'A'..'Z' || c in '0'..'9' || c == '_' || c == ' ') c else '_' }
                    .joinToString("").take(32).padEnd(32)
                b.put(label.toByteArray(Charsets.US_ASCII))
            }
            putBoth32(b, 80, layout.totalSectors)
            if (joliet) {
                b.position(88)
                b.put(byteArrayOf(0x25, 0x2F, 0x45)) // "%/E"
            }
            putBoth16(b, 120, 1) // volume set size
            putBoth16(b, 124, 1) // volume sequence number
            putBoth32(b, 128, SECTOR_SIZE.toLong()) // logical block size
            val pathSize = if (joliet) layout.jolietPathTableSize else layout.pvdPathTableSize
            putBoth32(b, 132, pathSize.toLong())
            val pathLba = if (joliet) layout.jolietPathTableLba else layout.pvdPathTableLba
            b.putInt(140, pathLba.toInt()) // L path table
            b.putInt(144, 0) // opcional L
            b.order(ByteOrder.BIG_ENDIAN)
            b.putInt(148, pathLba.toInt()) // M path table
            b.putInt(152, 0) // opcional M
            b.order(ByteOrder.LITTLE_ENDIAN)
            val rootLba = if (joliet) root.jolietLba else root.pvdLba
            val rootSize = if (joliet) root.jolietSize else root.pvdSize
            b.position(156)
            writeDirRecord(b, rootLba, rootSize, isDir = true, byteArrayOf(0))
            b.position(190)
            repeat(128) { b.put(' '.code.toByte()) } // volume set id
            repeat(128) { b.put(' '.code.toByte()) } // publisher id
            repeat(128) { b.put(' '.code.toByte()) } // data preparer id
            b.put("MDG-EMU".padEnd(128).toByteArray(Charsets.US_ASCII)) // application id
            repeat(37) { b.put(' '.code.toByte()) } // copyright
            repeat(37) { b.put(' '.code.toByte()) } // abstract
            repeat(37) { b.put(' '.code.toByte()) } // bibliographic
            b.put(FIXED_DATE) // criação
            b.put(FIXED_DATE) // modificação
            b.put(ByteArray(17)) // expiração: zeros = nunca
            b.put(ByteArray(17)) // efetiva: zeros
            b.put(1) // versão da estrutura de arquivos
            b.put(0) // reservado
            return b.array()
        }

        private fun buildTerminator(): ByteArray {
            val b = ByteBuffer.allocate(SECTOR_SIZE).order(ByteOrder.LITTLE_ENDIAN)
            b.put(255.toByte())
            b.put("CD001".toByteArray(Charsets.US_ASCII))
            b.put(1)
            return b.array()
        }

        // ---- Path tables ----

        private fun buildPathTable(joliet: Boolean, littleEndian: Boolean): ByteArray {
            val order = if (littleEndian) ByteOrder.LITTLE_ENDIAN else ByteOrder.BIG_ENDIAN
            val size = if (joliet) layout.jolietPathTableSize else layout.pvdPathTableSize
            val b = ByteBuffer.allocate(size).order(order)
            for (dir in layout.allDirs.sortedBy { it.number }) {
                val name: ByteArray = when {
                    dir.parent == null -> byteArrayOf(0)
                    joliet -> dir.name.toUcs2()
                    else -> dir.name83.toByteArray(Charsets.US_ASCII)
                }
                b.put(name.size.toByte())
                b.put(0) // ext attr length
                val lba = if (joliet) dir.jolietLba else dir.pvdLba
                b.putInt(lba.toInt())
                b.putShort((dir.parent?.number ?: 1).toShort())
                b.put(name)
                if (name.size % 2 == 1) b.put(0)
            }
            return b.array()
        }

        // ---- Registros de diretório ----

        private fun buildDirRecords(dir: DirNode, joliet: Boolean): ByteArray {
            val size = if (joliet) dir.jolietSize.toInt() else dir.pvdSize.toInt()
            val b = ByteBuffer.allocate(size).order(ByteOrder.LITTLE_ENDIAN)
            fun record(lba: Long, dataSize: Long, isDir: Boolean, name: ByteArray) {
                val start = b.position()
                val recLen = 33 + name.size + if ((33 + name.size) % 2 == 1) 1 else 0
                if (start % SECTOR_SIZE + recLen > SECTOR_SIZE) {
                    b.position(((start / SECTOR_SIZE) + 1) * SECTOR_SIZE)
                }
                val pos = b.position()
                writeDirRecordAt(b, pos, lba, dataSize, isDir, name)
                b.position(pos + recLen)
            }
            val selfLba = if (joliet) dir.jolietLba else dir.pvdLba
            val selfSize = if (joliet) dir.jolietSize else dir.pvdSize
            record(selfLba, selfSize, isDir = true, byteArrayOf(0))
            val parent = dir.parent ?: dir
            val parentLba = if (joliet) parent.jolietLba else parent.pvdLba
            val parentSize = if (joliet) parent.jolietSize else parent.pvdSize
            record(parentLba, parentSize, isDir = true, byteArrayOf(1))
            for (sub in dir.subdirs.values.sortedBy { it.name.lowercase() }) {
                val lba = if (joliet) sub.jolietLba else sub.pvdLba
                val sz = if (joliet) sub.jolietSize else sub.pvdSize
                val name = if (joliet) sub.name.toUcs2() else sub.name83.toByteArray(Charsets.US_ASCII)
                record(lba, sz, isDir = true, name)
            }
            for (f in dir.files.sortedBy { it.name.lowercase() }) {
                val lba = layout.fileLbas.getValue(f)
                val name = if (joliet) {
                    f.name.toUcs2()
                } else {
                    "${f.name83};1".toByteArray(Charsets.US_ASCII)
                }
                record(lba, f.size, isDir = false, name)
            }
            return b.array()
        }

        private fun writeDirRecord(
            b: ByteBuffer,
            lba: Long,
            size: Long,
            isDir: Boolean,
            name: ByteArray,
        ) {
            writeDirRecordAt(b, b.position(), lba, size, isDir, name)
        }

        private fun writeDirRecordAt(
            b: ByteBuffer,
            pos: Int,
            lba: Long,
            size: Long,
            isDir: Boolean,
            name: ByteArray,
        ) {
            val recLen = 33 + name.size + if ((33 + name.size) % 2 == 1) 1 else 0
            b.put(pos, recLen.toByte())
            b.put(pos + 1, 0) // ext attr length
            putBoth32At(b, pos + 2, lba)
            putBoth32At(b, pos + 10, size)
            b.position(pos + 18)
            b.put(FIXED_DIR_DATE)
            b.put(pos + 25, if (isDir) 0x02 else 0x00)
            b.put(pos + 26, 0) // file unit size
            b.put(pos + 27, 0) // interleave gap
            putBoth16At(b, pos + 28, 1) // volume sequence number
            b.put(pos + 32, name.size.toByte())
            b.position(pos + 33)
            b.put(name)
        }

        // ---- Utilitários LE+BE ----

        private fun putBoth16(b: ByteBuffer, off: Int, v: Int) {
            b.putShort(off, v.toShort())
            b.order(ByteOrder.BIG_ENDIAN)
            b.putShort(off + 2, v.toShort())
            b.order(ByteOrder.LITTLE_ENDIAN)
        }

        private fun putBoth16At(b: ByteBuffer, off: Int, v: Int) = putBoth16(b, off, v)

        private fun putBoth32(b: ByteBuffer, off: Int, v: Long) {
            b.putInt(off, v.toInt())
            b.order(ByteOrder.BIG_ENDIAN)
            b.putInt(off + 4, v.toInt())
            b.order(ByteOrder.LITTLE_ENDIAN)
        }

        private fun putBoth32At(b: ByteBuffer, off: Int, v: Long) = putBoth32(b, off, v)

        companion object {
            /** "2026010100000000" + timezone 0 (GMT) — 17 bytes. */
            private val FIXED_DATE =
                "2026010100000000".toByteArray(Charsets.US_ASCII) + byteArrayOf(0)

            /** Data de diretório (7 bytes): ano-1900, mês, dia, h, m, s, tz. */
            private val FIXED_DIR_DATE = byteArrayOf(126, 1, 1, 0, 0, 0, 0)
        }
    }

    /** Conta os bytes que passam (para o progresso e a validação). */
    private class CountingOutputStream(
        private val delegate: OutputStream,
        private val onWrite: (Int) -> Unit,
    ) : OutputStream() {
        var count = 0L
        override fun write(b: Int) {
            delegate.write(b)
            count++
            onWrite(1)
        }

        override fun write(b: ByteArray, off: Int, len: Int) {
            delegate.write(b, off, len)
            count += len
            onWrite(len)
        }

        override fun flush() = delegate.flush()
    }
}
