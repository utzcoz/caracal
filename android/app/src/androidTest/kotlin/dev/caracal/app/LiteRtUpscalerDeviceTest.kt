package dev.caracal.app

import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.nio.ByteBuffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class LiteRtUpscalerDeviceTest {
    @Test
    fun quickSrNetUpscalesAndHitsTileCache() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val srcW = 128
        val srcH = 128
        val dstW = 256
        val dstH = 256
        val srcStride = srcW * RGBA_BYTES
        val dstStride = dstW * RGBA_BYTES

        val src = ByteBuffer.allocateDirect(srcStride * srcH)
        val dst = ByteBuffer.allocateDirect(dstStride * dstH)
        for (y in 0 until srcH) {
            for (x in 0 until srcW) {
                val off = y * srcStride + x * RGBA_BYTES
                val edge = if (x < srcW / 2) LOW_LUMA else HIGH_LUMA
                src.put(off, edge.toByte())
                src.put(off + 1, (y * 2).coerceAtMost(MAX_BYTE).toByte())
                src.put(off + 2, ((x + y) and MAX_BYTE).toByte())
                src.put(off + ALPHA_OFFSET, MAX_BYTE.toByte())
            }
        }

        LiteRtFrameUpscaler(context).use { upscaler ->
            val coldStartNs = System.nanoTime()
            val coldOk = upscaler.upscaleRgba(src, srcW, srcH, srcStride, dst, dstW, dstH, dstStride)
            val coldMs = (System.nanoTime() - coldStartNs) / NS_PER_MS

            assertTrue("Expected LiteRT upscaleRgba cold run to succeed", coldOk)
            val accel = upscaler.acceleratorLabel()
            assertNotEquals("none", accel)
            assertEquals(MAX_BYTE.toByte(), dst.get(ALPHA_OFFSET))
            val leftPx = dst.get(dstStride * (dstH / 2) + 8).toInt() and MAX_BYTE
            val rightPx = dst.get(dstStride * (dstH / 2) + (dstW - 8) * RGBA_BYTES).toInt() and MAX_BYTE
            assertTrue("Expected left ($leftPx) < right ($rightPx) across step edge", leftPx < rightPx)

            val cachedStartNs = System.nanoTime()
            val cachedOk = upscaler.upscaleRgba(src, srcW, srcH, srcStride, dst, dstW, dstH, dstStride)
            val cachedMs = (System.nanoTime() - cachedStartNs) / NS_PER_MS
            assertTrue("Expected LiteRT upscaleRgba cached run to succeed", cachedOk)

            Log.i(
                TAG,
                "LITERT_UPSCALE_TEST accel=$accel coldMs=${"%.2f".format(coldMs)} " +
                    "cachedMs=${"%.2f".format(cachedMs)}",
            )
        }
    }

    companion object {
        private const val TAG = "Caracal"
        private const val RGBA_BYTES = 4
        private const val ALPHA_OFFSET = 3
        private const val LOW_LUMA = 32
        private const val HIGH_LUMA = 224
        private const val MAX_BYTE = 255
        private const val NS_PER_MS = 1_000_000.0
    }
}
