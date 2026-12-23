// SPDX-License-Identifier: LicenseRef-MITNC-1.0

package io.ngjames.ferrite

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.IOException

class LocalPlaylistTest {
    @Test
    fun shortReadsPreserveTheEntirePlaylist() {
        val playlist = "#EXTM3U\n#EXTINF:-1,News\nhttps://example.com/live.ts\n"
        val stream = object : ByteArrayInputStream(playlist.toByteArray()) {
            override fun read(b: ByteArray, off: Int, len: Int) = super.read(b, off, minOf(2, len))
            override fun available() = 0
        }
        assertEquals(playlist, CatalogRepository.readLocalPlaylist(stream))
        assertNull(CatalogRepository.readLocalPlaylist("media".byteInputStream()))
        assertThrows(IOException::class.java) { CatalogRepository.readLocalPlaylist(null) }
        assertThrows(IOException::class.java) { CatalogRepository.readLocalPlaylist("".byteInputStream()) }
    }
}
