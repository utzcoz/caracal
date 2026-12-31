package dev.caracal.backend.tracebox

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RootfsStoragePreflightTest {
    @Test
    fun evaluatesFreeSpaceThresholdsAndUnknownValue() {
        val req = RootfsStoragePreflight.MIN_ROOTFS_FREE_BYTES
        assertTrue(RootfsStoragePreflight.isEnoughSpace(req, req))
        assertTrue(RootfsStoragePreflight.isEnoughSpace(req + 1L, req))
        assertTrue(RootfsStoragePreflight.isEnoughSpace(-1L, req))
        assertFalse(RootfsStoragePreflight.isEnoughSpace(req - 1L, req))
        assertFalse(RootfsStoragePreflight.isEnoughSpace(0L, req))
    }
}
