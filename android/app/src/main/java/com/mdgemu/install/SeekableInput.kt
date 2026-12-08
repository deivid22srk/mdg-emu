package com.mdgemu.install

import java.io.File
import java.io.RandomAccessFile

/**
 * Fonte de bytes endereçável por offset, para ler imagens de CD (.bin/.iso)
 * e CABs sem carregar o arquivo inteiro na memória.
 *
 * Implementações: arquivo real ([RandomAccessFileInput]) e memória
 * ([ByteArrayInput], para testes unitários).
 */
interface SeekableInput : AutoCloseable {
    fun size(): Long

    /**
     * Lê até [len] bytes a partir de [offset] para [buf] (a partir de [off]).
     * Devolve a quantidade lida; 0 quando [offset] está no/past o fim.
     */
    fun readAt(offset: Long, buf: ByteArray, off: Int = 0, len: Int = buf.size - off): Int

    /** Lê exatamente [len] bytes em [offset] (falha se o arquivo acabar antes). */
    fun readFully(offset: Long, buf: ByteArray, off: Int = 0, len: Int = buf.size - off) {
        var pos = off
        var remaining = len
        var at = offset
        while (remaining > 0) {
            val read = readAt(at, buf, pos, remaining)
            if (read <= 0) error("fim inesperado do arquivo em offset $at")
            pos += read
            at += read
            remaining -= read
        }
    }

    override fun close() {}
}

/** [SeekableInput] sobre um arquivo real. */
class RandomAccessFileInput(file: File) : SeekableInput {
    private val raf = RandomAccessFile(file, "r")

    override fun size(): Long = raf.length()

    override fun readAt(offset: Long, buf: ByteArray, off: Int, len: Int): Int {
        if (offset < 0 || offset >= raf.length() || len <= 0) return 0
        raf.seek(offset)
        val read = raf.read(buf, off, len)
        return if (read < 0) 0 else read
    }

    override fun close() = raf.close()
}

/** [SeekableInput] sobre um array em memória (testes). */
class ByteArrayInput(private val bytes: ByteArray) : SeekableInput {
    override fun size(): Long = bytes.size.toLong()

    override fun readAt(offset: Long, buf: ByteArray, off: Int, len: Int): Int {
        if (offset < 0 || offset >= bytes.size || len <= 0) return 0
        val n = minOf(len, bytes.size - offset.toInt())
        bytes.copyInto(buf, off, offset.toInt(), offset.toInt() + n)
        return n
    }
}

/** Leituras little-endian (o formato ISO9660 e o CAB InstallShield são LE). */
object Le {
    fun u16(b: ByteArray, off: Int): Int =
        (b[off].toInt() and 0xFF) or ((b[off + 1].toInt() and 0xFF) shl 8)

    fun i32(b: ByteArray, off: Int): Int =
        (b[off].toInt() and 0xFF) or
            ((b[off + 1].toInt() and 0xFF) shl 8) or
            ((b[off + 2].toInt() and 0xFF) shl 16) or
            ((b[off + 3].toInt() and 0xFF) shl 24)

    fun u32(b: ByteArray, off: Int): Long = i32(b, off).toLong() and 0xFFFFFFFFL

    fun u64(b: ByteArray, off: Int): Long {
        val lo = u32(b, off)
        val hi = u32(b, off + 4)
        return (hi shl 32) or lo
    }

    fun i64(b: ByteArray, off: Int): Long = u64(b, off)
}
