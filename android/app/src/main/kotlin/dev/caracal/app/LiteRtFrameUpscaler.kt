package dev.caracal.app

import android.content.Context
import android.util.Log
import dev.caracal.protocol.CaracalHostNative
import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.tensorflow.lite.Interpreter
import org.tensorflow.lite.gpu.CompatibilityList
import org.tensorflow.lite.gpu.GpuDelegate

internal data class UpscaleFrameGeom(
    val srcWidth: Int,
    val srcHeight: Int,
    val srcStrideBytes: Int,
    val dstWidth: Int,
    val dstHeight: Int,
    val dstStrideBytes: Int,
)

internal data class TileRange(
    val tx: Int,
    val ty: Int,
    val srcX0: Int,
    val srcY0: Int,
    val srcW: Int,
    val srcH: Int,
    val dstX0: Int,
    val dstY0: Int,
    val dstW: Int,
    val dstH: Int,
)

internal object UpscaleTilePlanner {
    const val INPUT_TILE_SIZE = 128
    const val OUTPUT_SCALE = 4
    const val OUTPUT_TILE_SIZE = INPUT_TILE_SIZE * OUTPUT_SCALE
    const val RGB_CHANNELS = 3
    const val RGBA_BYTES = 4
    const val MAX_CACHE_TILES = 128

    fun planTiles(srcWidth: Int, srcHeight: Int, dstWidth: Int, dstHeight: Int): List<TileRange> {
        if (minOf(srcWidth, srcHeight, dstWidth, dstHeight) <= 0) {
            return emptyList()
        }
        val cols = (srcWidth + INPUT_TILE_SIZE - 1) / INPUT_TILE_SIZE
        val rows = (srcHeight + INPUT_TILE_SIZE - 1) / INPUT_TILE_SIZE
        val tiles = ArrayList<TileRange>(cols * rows)
        for (ty in 0 until rows) {
            val srcY0 = ty * INPUT_TILE_SIZE
            val srcH = (srcHeight - srcY0).coerceAtMost(INPUT_TILE_SIZE)
            val dstY0 = mapCoord(srcY0, srcHeight, dstHeight)
            val dstY1 = mapCoord(srcY0 + srcH, srcHeight, dstHeight)
            for (tx in 0 until cols) {
                val srcX0 = tx * INPUT_TILE_SIZE
                val srcW = (srcWidth - srcX0).coerceAtMost(INPUT_TILE_SIZE)
                val dstX0 = mapCoord(srcX0, srcWidth, dstWidth)
                val dstX1 = mapCoord(srcX0 + srcW, srcWidth, dstWidth)
                if (dstX1 > dstX0 && dstY1 > dstY0) {
                    tiles.add(
                        TileRange(
                            tx = tx,
                            ty = ty,
                            srcX0 = srcX0,
                            srcY0 = srcY0,
                            srcW = srcW,
                            srcH = srcH,
                            dstX0 = dstX0,
                            dstY0 = dstY0,
                            dstW = dstX1 - dstX0,
                            dstH = dstY1 - dstY0,
                        ),
                    )
                }
            }
        }
        return tiles
    }

    fun tileKey(tx: Int, ty: Int): Int = (ty shl TILE_KEY_SHIFT) or (tx and TILE_KEY_MASK)

    fun mapCoord(pos: Int, srcSize: Int, dstSize: Int): Int =
        ((pos.toLong() * dstSize.toLong()) / srcSize.toLong()).toInt().coerceIn(0, dstSize)

    private const val TILE_KEY_SHIFT = 16
    private const val TILE_KEY_MASK = 0xFFFF
}

internal class LiteRtFrameUpscaler(
    private val context: Context,
) : CaracalHostNative.FrameUpscaler, AutoCloseable {
    private class CachedTile(
        val hash: Long,
        val rgba: ByteArray,
    )

    private val lock = Any()
    private var interpreter: Interpreter? = null
    private var gpuDelegate: GpuDelegate? = null
    private var inputFloats =
        FloatArray(
            UpscaleTilePlanner.INPUT_TILE_SIZE *
                UpscaleTilePlanner.INPUT_TILE_SIZE *
                UpscaleTilePlanner.RGB_CHANNELS,
        )
    private var outputFloats =
        FloatArray(
            UpscaleTilePlanner.OUTPUT_TILE_SIZE *
                UpscaleTilePlanner.OUTPUT_TILE_SIZE *
                UpscaleTilePlanner.RGB_CHANNELS,
        )
    private val inputByteBuf: ByteBuffer =
        ByteBuffer.allocateDirect(inputFloats.size * FLOAT_BYTES).order(ByteOrder.nativeOrder())
    private val outputByteBuf: ByteBuffer =
        ByteBuffer.allocateDirect(outputFloats.size * FLOAT_BYTES).order(ByteOrder.nativeOrder())
    private val rowScratch = ByteArray(UpscaleTilePlanner.INPUT_TILE_SIZE * RGBA_BYTES)
    private var initFailed = false
    private var activeAcceleratorName = "none"
    private var cachedGeom: UpscaleFrameGeom? = null
    private val tileCache = HashMap<Int, CachedTile>()

    @Suppress("LongParameterList")
    override fun upscaleRgba(
        src: ByteBuffer,
        srcWidth: Int,
        srcHeight: Int,
        srcStrideBytes: Int,
        dst: ByteBuffer,
        dstWidth: Int,
        dstHeight: Int,
        dstStrideBytes: Int,
    ): Boolean =
        synchronized(lock) {
            if (!ensureModelLocked()) return false
            val geom =
                UpscaleFrameGeom(
                    srcWidth = srcWidth,
                    srcHeight = srcHeight,
                    srcStrideBytes = srcStrideBytes,
                    dstWidth = dstWidth,
                    dstHeight = dstHeight,
                    dstStrideBytes = dstStrideBytes,
                )
            if (!validateBuffers(src, dst, geom)) return false
            syncCacheGeometry(geom)
            val tiles = UpscaleTilePlanner.planTiles(srcWidth, srcHeight, dstWidth, dstHeight)
            val activeInterpreter = interpreter
            var ok = tiles.isNotEmpty() && activeInterpreter != null
            if (ok && activeInterpreter != null) {
                for (tile in tiles) {
                    if (!processTile(activeInterpreter, src, dst, geom, tile)) {
                        ok = false
                        break
                    }
                }
            }
            ok
        }

    override fun close() {
        synchronized(lock) {
            runCatching { interpreter?.close() }
            interpreter = null
            runCatching { gpuDelegate?.close() }
            gpuDelegate = null
            tileCache.clear()
            cachedGeom = null
            activeAcceleratorName = "none"
        }
    }

    internal fun acceleratorLabel(): String = synchronized(lock) { activeAcceleratorName }

    @Suppress("TooGenericExceptionCaught")
    private fun ensureModelLocked(): Boolean {
        var ready = interpreter != null
        if (!ready && !initFailed) {
            try {
                val modelBuf = loadModelAsset(context, MODEL_ASSET_PATH)
                ready = tryInitGpu(modelBuf) || tryInitCpu(modelBuf)
            } catch (err: Throwable) {
                Log.w(TAG, "LiteRT model asset load failed: ${err.message}")
            }
            if (!ready) {
                initFailed = true
                Log.w(TAG, "LiteRT unavailable; falling back to native CAS upscaler")
            }
        }
        return ready
    }

    @Suppress("TooGenericExceptionCaught")
    private fun tryInitGpu(modelBuf: ByteBuffer): Boolean {
        var delegate: GpuDelegate? = null
        return try {
            val compat = CompatibilityList()
            if (!compat.isDelegateSupportedOnThisDevice) {
                false
            } else {
                delegate = GpuDelegate()
                val options = Interpreter.Options().addDelegate(delegate).setNumThreads(NUM_THREADS)
                modelBuf.rewind()
                interpreter = Interpreter(modelBuf, options)
                gpuDelegate = delegate
                activeAcceleratorName = "GPU"
                Log.i(TAG, "LiteRtFrameUpscaler ready (model=$MODEL_ASSET_PATH, accel=GPU)")
                true
            }
        } catch (err: Throwable) {
            runCatching { delegate?.close() }
            Log.w(TAG, "LiteRT GPU delegate unavailable: ${err.message}")
            false
        }
    }

    @Suppress("TooGenericExceptionCaught")
    private fun tryInitCpu(modelBuf: ByteBuffer): Boolean =
        try {
            val options = Interpreter.Options().setNumThreads(NUM_THREADS)
            modelBuf.rewind()
            interpreter = Interpreter(modelBuf, options)
            activeAcceleratorName = "CPU"
            Log.i(TAG, "LiteRtFrameUpscaler ready (model=$MODEL_ASSET_PATH, accel=CPU)")
            true
        } catch (err: Throwable) {
            Log.w(TAG, "LiteRT CPU init unavailable: ${err.message}")
            false
        }

    private fun syncCacheGeometry(geom: UpscaleFrameGeom) {
        if (cachedGeom != geom) {
            tileCache.clear()
            cachedGeom = geom
        } else if (tileCache.size > UpscaleTilePlanner.MAX_CACHE_TILES) {
            tileCache.clear()
        }
    }

    @Suppress("TooGenericExceptionCaught")
    private fun processTile(
        activeInterpreter: Interpreter,
        src: ByteBuffer,
        dst: ByteBuffer,
        geom: UpscaleFrameGeom,
        tile: TileRange,
    ): Boolean {
        val key = UpscaleTilePlanner.tileKey(tile.tx, tile.ty)
        val hash = hashSourceTileBulk(src, geom, tile, rowScratch)
        val cached = tileCache[key]
        if (cached != null && cached.hash == hash && cached.rgba.size == tile.dstW * tile.dstH * RGBA_BYTES) {
            blitCachedTileBulk(cached.rgba, dst, geom, tile)
            return true
        }
        return try {
            packInputTile(src, geom, tile)
            inputByteBuf.rewind()
            inputByteBuf.asFloatBuffer().put(inputFloats)
            outputByteBuf.rewind()
            activeInterpreter.run(inputByteBuf, outputByteBuf)
            outputByteBuf.rewind()
            outputByteBuf.asFloatBuffer().get(outputFloats)
            val tileRgba = resampleOutputTile(outputFloats, src, geom, tile)
            tileCache[key] = CachedTile(hash, tileRgba)
            blitCachedTileBulk(tileRgba, dst, geom, tile)
            true
        } catch (err: Throwable) {
            Log.w(TAG, "LiteRT upscale tile failed; falling back to CAS: ${err.message}")
            false
        }
    }

    private fun packInputTile(src: ByteBuffer, geom: UpscaleFrameGeom, tile: TileRange) {
        val tileSize = UpscaleTilePlanner.INPUT_TILE_SIZE
        val maxY = (tile.srcH - 1).coerceAtLeast(0)
        val maxX = (tile.srcW - 1).coerceAtLeast(0)
        val rowBytes = tile.srcW * RGBA_BYTES
        val srcView = src.duplicate()
        var outIdx = 0
        for (y in 0 until tileSize) {
            val sy = tile.srcY0 + y.coerceAtMost(maxY)
            val rowOff = sy * geom.srcStrideBytes + tile.srcX0 * RGBA_BYTES
            srcView.position(rowOff)
            srcView.get(rowScratch, 0, rowBytes)
            for (x in 0 until tileSize) {
                val p = x.coerceAtMost(maxX) * RGBA_BYTES
                inputFloats[outIdx] = (rowScratch[p].toInt() and INT_BYTE_MASK) * INV_255
                inputFloats[outIdx + 1] = (rowScratch[p + 1].toInt() and INT_BYTE_MASK) * INV_255
                inputFloats[outIdx + 2] = (rowScratch[p + 2].toInt() and INT_BYTE_MASK) * INV_255
                outIdx += RGB_CHANNELS
            }
        }
    }

    private fun resampleOutputTile(
        outFloats: FloatArray,
        src: ByteBuffer,
        geom: UpscaleFrameGeom,
        tile: TileRange,
    ): ByteArray {
        val outSize = UpscaleTilePlanner.OUTPUT_TILE_SIZE
        val outTile = ByteArray(tile.dstW * tile.dstH * RGBA_BYTES)
        val srW = tile.srcW * UpscaleTilePlanner.OUTPUT_SCALE
        val srH = tile.srcH * UpscaleTilePlanner.OUTPUT_SCALE
        var dstIdx = 0
        for (dy in 0 until tile.dstH) {
            val oy = ((dy.toLong() * srH) / tile.dstH).toInt().coerceIn(0, outSize - 1)
            val sy = tile.srcY0 + ((dy.toLong() * tile.srcH) / tile.dstH).toInt().coerceIn(0, tile.srcH - 1)
            val srRow = oy * outSize
            val srcRow = sy * geom.srcStrideBytes
            for (dx in 0 until tile.dstW) {
                val ox = ((dx.toLong() * srW) / tile.dstW).toInt().coerceIn(0, outSize - 1)
                val sx =
                    tile.srcX0 + ((dx.toLong() * tile.srcW) / tile.dstW).toInt().coerceIn(0, tile.srcW - 1)
                val fIdx = (srRow + ox) * RGB_CHANNELS
                outTile[dstIdx] = floatToByte(outFloats[fIdx])
                outTile[dstIdx + 1] = floatToByte(outFloats[fIdx + 1])
                outTile[dstIdx + 2] = floatToByte(outFloats[fIdx + 2])
                outTile[dstIdx + ALPHA_OFFSET] = src.get(srcRow + sx * RGBA_BYTES + ALPHA_OFFSET)
                dstIdx += RGBA_BYTES
            }
        }
        return outTile
    }

    companion object {
        private const val TAG = "Caracal"
        private const val MODEL_ASSET_PATH = "models/quicksrnetsmall.tflite"
        private const val RGB_CHANNELS = 3
        private const val RGBA_BYTES = 4
        private const val ALPHA_OFFSET = 3
        private const val FLOAT_BYTES = 4
        private const val NUM_THREADS = 2
        private const val INT_BYTE_MASK = 0xFF
        private const val INV_255 = 1f / 255f
    }
}

private const val TILE_BYTE_MASK = 0xFFL
private const val TILE_BYTE_MAX = 255
private const val TILE_BYTE_MAX_FLOAT = 255f
private const val TILE_RGBA_BYTES = 4
private const val FNV_OFFSET_BASIS = -3750763034362895579L
private const val FNV_PRIME = 1099511628211L

private fun loadModelAsset(context: Context, assetPath: String): ByteBuffer {
    val bytes = context.assets.open(assetPath).use { it.readBytes() }
    val buffer = ByteBuffer.allocateDirect(bytes.size).order(ByteOrder.nativeOrder())
    buffer.put(bytes)
    buffer.rewind()
    return buffer
}

internal fun hashSourceTileBulk(
    src: ByteBuffer,
    geom: UpscaleFrameGeom,
    tile: TileRange,
    rowScratch: ByteArray,
): Long {
    var hash = FNV_OFFSET_BASIS
    val rowBytes = tile.srcW * TILE_RGBA_BYTES
    val srcView = src.duplicate()
    for (y in 0 until tile.srcH) {
        val rowOff = (tile.srcY0 + y) * geom.srcStrideBytes + tile.srcX0 * TILE_RGBA_BYTES
        srcView.position(rowOff)
        srcView.get(rowScratch, 0, rowBytes)
        for (x in 0 until rowBytes) {
            hash = (hash xor (rowScratch[x].toLong() and TILE_BYTE_MASK)) * FNV_PRIME
        }
    }
    return hash
}

private fun validateBuffers(src: ByteBuffer, dst: ByteBuffer, geom: UpscaleFrameGeom): Boolean {
    val srcNeeded = geom.srcStrideBytes.toLong() * geom.srcHeight.toLong()
    val dstNeeded = geom.dstStrideBytes.toLong() * geom.dstHeight.toLong()
    return minOf(geom.srcWidth, geom.srcHeight, geom.dstWidth, geom.dstHeight) > 0 &&
        src.capacity().toLong() >= srcNeeded &&
        dst.capacity().toLong() >= dstNeeded
}

internal fun blitCachedTileBulk(
    rgba: ByteArray,
    dst: ByteBuffer,
    geom: UpscaleFrameGeom,
    tile: TileRange,
) {
    val rowBytes = tile.dstW * TILE_RGBA_BYTES
    val dstView = dst.duplicate()
    for (dy in 0 until tile.dstH) {
        val dstOff = (tile.dstY0 + dy) * geom.dstStrideBytes + tile.dstX0 * TILE_RGBA_BYTES
        dstView.position(dstOff)
        dstView.put(rgba, dy * rowBytes, rowBytes)
    }
}

private fun floatToByte(value: Float): Byte =
    (value * TILE_BYTE_MAX_FLOAT).toInt().coerceIn(0, TILE_BYTE_MAX).toByte()
