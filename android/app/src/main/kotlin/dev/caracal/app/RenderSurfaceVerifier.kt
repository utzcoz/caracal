package dev.caracal.app

import android.graphics.Bitmap
import kotlin.math.abs

internal data class RenderMetrics(
    val width: Int,
    val height: Int,
    val sampleCount: Int,
    val visibleSamples: Int,
    val uniqueColors: Int,
    val maxChannelSpread: Int,
    val nonBackgroundSamples: Int,
    val dominantColor: Int,
) {
    fun isValidRender(): Boolean =
        width > 0 &&
            height > 0 &&
            visibleSamples > 0 &&
            uniqueColors >= MIN_UNIQUE_COLORS &&
            maxChannelSpread >= MIN_CHANNEL_SPREAD &&
            nonBackgroundSamples >= MIN_NON_BG_SAMPLES

    companion object {
        const val MIN_UNIQUE_COLORS = 3
        const val MIN_CHANNEL_SPREAD = 12
        const val MIN_NON_BG_SAMPLES = 4
    }
}

internal object RenderSurfaceVerifier {
    private const val DEFAULT_GRID_SIZE = 96
    private const val TOP_LEFT_SCAN_W = 320
    private const val TOP_LEFT_SCAN_H = 120
    private const val TOP_LEFT_STRIDE = 4
    private const val RGB_DIFF_THRESHOLD = 16
    private const val ALPHA_SHIFT = 24
    private const val RED_SHIFT = 16
    private const val GREEN_SHIFT = 8
    private const val BYTE_MASK = 0xFF
    private const val MAX_CHANNEL = 255

    private class SampleStats {
        val counts = HashMap<Int, Int>()
        var sampleCount = 0
        var visibleSamples = 0
        var rMin = MAX_CHANNEL
        var rMax = 0
        var gMin = MAX_CHANNEL
        var gMax = 0
        var bMin = MAX_CHANNEL
        var bMax = 0

        fun record(argb: Int) {
            sampleCount += 1
            val alpha = (argb ushr ALPHA_SHIFT) and BYTE_MASK
            if (alpha == 0) return
            visibleSamples += 1
            counts[argb] = (counts[argb] ?: 0) + 1
            val r = (argb ushr RED_SHIFT) and BYTE_MASK
            val g = (argb ushr GREEN_SHIFT) and BYTE_MASK
            val b = argb and BYTE_MASK
            if (r < rMin) rMin = r
            if (r > rMax) rMax = r
            if (g < gMin) gMin = g
            if (g > gMax) gMax = g
            if (b < bMin) bMin = b
            if (b > bMax) bMax = b
        }

        fun toMetrics(width: Int, height: Int): RenderMetrics {
            val dominant = counts.maxByOrNull { it.value }?.key ?: 0
            val spread =
                if (visibleSamples > 0) {
                    maxOf(rMax - rMin, gMax - gMin, bMax - bMin)
                } else {
                    0
                }
            val nonBg = countNonBackground(counts, dominant)
            return RenderMetrics(
                width = width,
                height = height,
                sampleCount = sampleCount,
                visibleSamples = visibleSamples,
                uniqueColors = counts.size,
                maxChannelSpread = spread,
                nonBackgroundSamples = nonBg,
                dominantColor = dominant,
            )
        }
    }

    fun analyzeBitmap(bitmap: Bitmap): RenderMetrics {
        val width = bitmap.width
        val height = bitmap.height
        if (width <= 0 || height <= 0) {
            return emptyMetrics(width, height)
        }
        val pixels = IntArray(width * height)
        bitmap.getPixels(pixels, 0, width, 0, 0, width, height)
        return analyzePixels(pixels, width, height)
    }

    fun analyzePixels(
        pixels: IntArray,
        width: Int,
        height: Int,
        gridSize: Int = DEFAULT_GRID_SIZE,
    ): RenderMetrics {
        if (width <= 0 || height <= 0 || pixels.size < width * height) {
            return emptyMetrics(width, height)
        }
        val stats = SampleStats()
        val seen = HashSet<Int>()
        sampleGlobalGrid(pixels, width, height, gridSize.coerceAtLeast(1), seen, stats)
        sampleTopLeft(pixels, width, height, seen, stats)
        return stats.toMetrics(width, height)
    }

    private fun sampleGlobalGrid(
        pixels: IntArray,
        width: Int,
        height: Int,
        gridSize: Int,
        seen: HashSet<Int>,
        stats: SampleStats,
    ) {
        val stepX = (width / gridSize).coerceAtLeast(1)
        val stepY = (height / gridSize).coerceAtLeast(1)
        var y = 0
        while (y < height) {
            val rowOff = y * width
            var x = 0
            while (x < width) {
                val idx = rowOff + x
                if (seen.add(idx)) stats.record(pixels[idx])
                x += stepX
            }
            y += stepY
        }
    }

    private fun sampleTopLeft(
        pixels: IntArray,
        width: Int,
        height: Int,
        seen: HashSet<Int>,
        stats: SampleStats,
    ) {
        val scanW = minOf(width, TOP_LEFT_SCAN_W)
        val scanH = minOf(height, TOP_LEFT_SCAN_H)
        var y = 0
        while (y < scanH) {
            val rowOff = y * width
            var x = 0
            while (x < scanW) {
                val idx = rowOff + x
                if (seen.add(idx)) stats.record(pixels[idx])
                x += TOP_LEFT_STRIDE
            }
            y += TOP_LEFT_STRIDE
        }
    }

    private fun countNonBackground(counts: Map<Int, Int>, dominant: Int): Int {
        val dr = (dominant ushr RED_SHIFT) and BYTE_MASK
        val dg = (dominant ushr GREEN_SHIFT) and BYTE_MASK
        val db = dominant and BYTE_MASK
        var total = 0
        for ((color, freq) in counts) {
            val r = (color ushr RED_SHIFT) and BYTE_MASK
            val g = (color ushr GREEN_SHIFT) and BYTE_MASK
            val b = color and BYTE_MASK
            if (maxOf(abs(r - dr), abs(g - dg), abs(b - db)) >= RGB_DIFF_THRESHOLD) {
                total += freq
            }
        }
        return total
    }

    private fun emptyMetrics(width: Int, height: Int): RenderMetrics =
        RenderMetrics(
            width = width,
            height = height,
            sampleCount = 0,
            visibleSamples = 0,
            uniqueColors = 0,
            maxChannelSpread = 0,
            nonBackgroundSamples = 0,
            dominantColor = 0,
        )
}
