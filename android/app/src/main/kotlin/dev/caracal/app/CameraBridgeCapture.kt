package dev.caracal.app

import android.content.Context
import android.graphics.ImageFormat
import android.hardware.camera2.CameraAccessException
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.params.OutputConfiguration
import android.hardware.camera2.params.SessionConfiguration
import android.media.Image
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import android.view.Surface
import dev.caracal.protocol.CaracalBridgesNative
import dev.caracal.protocol.CaracalProto
import java.nio.ByteBuffer
import java.util.concurrent.Executor

internal class CameraBridgeCapture(
    private val context: Context,
    private val log: (String) -> Unit = { Log.i(TAG, it) },
) {
    private val lock = Any()
    private var thread: HandlerThread? = null
    private var handler: Handler? = null
    private var cameraDevice: CameraDevice? = null
    private var captureSession: CameraCaptureSession? = null
    private var imageReader: ImageReader? = null

    fun start(width: Int, height: Int, format: Int): Boolean {
        val manager =
            if (RuntimePermissionHelper.isGranted(context, RuntimePermissionHelper.PERM_CAMERA)) {
                context.getSystemService(CameraManager::class.java)
            } else {
                log("camera2: CAMERA permission not granted; keeping synthetic stream")
                null
            }
        val cameraId = manager?.let(::findFirstCameraId)
        return if (manager != null && cameraId != null) {
            beginCapture(manager, cameraId, width, height, format)
        } else {
            false
        }
    }

    private fun findFirstCameraId(manager: CameraManager): String? =
        try {
            manager.cameraIdList.firstOrNull()
        } catch (e: CameraAccessException) {
            log("camera2: camera list error: ${e.message}")
            null
        } catch (e: SecurityException) {
            log("camera2: camera list denied: ${e.message}")
            null
        }

    private fun beginCapture(
        manager: CameraManager,
        cameraId: String,
        width: Int,
        height: Int,
        format: Int,
    ): Boolean {

        stop()
        val safeW = width.coerceIn(MIN_DIM, CaracalProto.CAMERA_MAX_WIDTH)
        val safeH = height.coerceIn(MIN_DIM, CaracalProto.CAMERA_MAX_HEIGHT)
        val ht = HandlerThread("CaracalCamera2").apply { start() }
        val h = Handler(ht.looper)
        val reader = ImageReader.newInstance(safeW, safeH, ImageFormat.YUV_420_888, READER_MAX_IMAGES)
        synchronized(lock) {
            thread = ht
            handler = h
            imageReader = reader
        }
        reader.setOnImageAvailableListener(
            { r ->
                val img = r.acquireLatestImage() ?: return@setOnImageAvailableListener
                try {
                    val out = convertImageToFormat(img, safeW, safeH, format)
                    if (out != null) {
                        CaracalBridgesNative.nativePushCameraFrame(out)
                    }
                } finally {
                    img.close()
                }
            },
            h,
        )
        return openDevice(manager, cameraId, reader, h)
    }

    private fun openDevice(
        manager: CameraManager,
        cameraId: String,
        reader: ImageReader,
        h: Handler,
    ): Boolean =
        try {
            manager.openCamera(
                cameraId,
                object : CameraDevice.StateCallback() {
                    override fun onOpened(camera: CameraDevice) {
                        synchronized(lock) {
                            if (imageReader !== reader) {
                                camera.close()
                                return
                            }
                            cameraDevice = camera
                        }
                        createSession(camera, reader, h)
                    }

                    override fun onDisconnected(camera: CameraDevice) {
                        camera.close()
                        stop()
                    }

                    override fun onError(camera: CameraDevice, error: Int) {
                        log("camera2: device error=$error")
                        camera.close()
                        stop()
                    }
                },
                h,
            )
            true
        } catch (e: CameraAccessException) {
            log("camera2: openCamera failed: ${e.message}")
            stop()
            false
        } catch (e: SecurityException) {
            log("camera2: openCamera denied: ${e.message}")
            stop()
            false
        } catch (e: IllegalArgumentException) {
            log("camera2: openCamera invalid args: ${e.message}")
            stop()
            false
        }

    private fun createSession(camera: CameraDevice, reader: ImageReader, h: Handler) {
        val surface = reader.surface
        val executor = Executor { cmd -> h.post(cmd) }
        val cfg =
            SessionConfiguration(
                SessionConfiguration.SESSION_REGULAR,
                listOf(OutputConfiguration(surface)),
                executor,
                object : CameraCaptureSession.StateCallback() {
                    override fun onConfigured(session: CameraCaptureSession) {
                        synchronized(lock) {
                            if (cameraDevice !== camera) {
                                session.close()
                                return
                            }
                            captureSession = session
                        }
                        startRepeating(camera, session, surface, h)
                    }

                    override fun onConfigureFailed(session: CameraCaptureSession) {
                        log("camera2: session configure failed")
                    }
                },
            )
        try {
            camera.createCaptureSession(cfg)
        } catch (e: CameraAccessException) {
            log("camera2: createCaptureSession failed: ${e.message}")
        } catch (e: IllegalStateException) {
            log("camera2: createCaptureSession state error: ${e.message}")
        }
    }

    private fun startRepeating(
        camera: CameraDevice,
        session: CameraCaptureSession,
        surface: Surface,
        h: Handler,
    ) {
        try {
            val req = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW)
            req.addTarget(surface)
            session.setRepeatingRequest(req.build(), null, h)
        } catch (e: CameraAccessException) {
            log("camera2: setRepeatingRequest failed: ${e.message}")
        } catch (e: IllegalStateException) {
            log("camera2: setRepeatingRequest state error: ${e.message}")
        }
    }

    fun stop() {
        val session: CameraCaptureSession?
        val device: CameraDevice?
        val reader: ImageReader?
        val ht: HandlerThread?
        synchronized(lock) {
            session = captureSession
            device = cameraDevice
            reader = imageReader
            ht = thread
            captureSession = null
            cameraDevice = null
            imageReader = null
            handler = null
            thread = null
        }
        try {
            session?.close()
        } catch (_: IllegalStateException) {
            // Capture session was already closed.
        }
        device?.close()
        reader?.close()
        ht?.quitSafely()
    }

    private fun convertImageToFormat(img: Image, width: Int, height: Int, format: Int): ByteArray? {
        val planes = img.planes
        if (planes.size < PLANE_COUNT) return null
        val yBuf = planes[0].buffer
        val uBuf = planes[1].buffer
        val vBuf = planes[2].buffer
        val yBytes = ByteArray(yBuf.remaining()).also { copyBuffer(yBuf, it) }
        val uBytes = ByteArray(uBuf.remaining()).also { copyBuffer(uBuf, it) }
        val vBytes = ByteArray(vBuf.remaining()).also { copyBuffer(vBuf, it) }
        return convertYuv420Planes(
            y = yBytes,
            yRowStride = planes[0].rowStride,
            u = uBytes,
            uRowStride = planes[1].rowStride,
            uPixelStride = planes[1].pixelStride,
            v = vBytes,
            vRowStride = planes[2].rowStride,
            vPixelStride = planes[2].pixelStride,
            width = width.coerceAtMost(img.width),
            height = height.coerceAtMost(img.height),
            format = format,
        )
    }

    private fun copyBuffer(src: ByteBuffer, dst: ByteArray) {
        val dup = src.duplicate()
        dup.rewind()
        dup.get(dst, 0, dst.size.coerceAtMost(dup.remaining()))
    }

    companion object {
        private const val TAG = "CaracalCam2"
        private const val MIN_DIM = 160
        private const val READER_MAX_IMAGES = 2
        private const val PLANE_COUNT = 3
        private const val YUYV_BPP = 2

        internal fun convertYuv420Planes(
            y: ByteArray,
            yRowStride: Int,
            u: ByteArray,
            uRowStride: Int,
            uPixelStride: Int,
            v: ByteArray,
            vRowStride: Int,
            vPixelStride: Int,
            width: Int,
            height: Int,
            format: Int,
        ): ByteArray? =
            when (format) {
                CaracalProto.CAMERA_FMT_NV12 ->
                    packNv12(
                        y,
                        yRowStride,
                        u,
                        uRowStride,
                        uPixelStride,
                        v,
                        vRowStride,
                        vPixelStride,
                        width,
                        height,
                    )
                CaracalProto.CAMERA_FMT_I420 ->
                    packI420(
                        y,
                        yRowStride,
                        u,
                        uRowStride,
                        uPixelStride,
                        v,
                        vRowStride,
                        vPixelStride,
                        width,
                        height,
                    )
                CaracalProto.CAMERA_FMT_YUYV ->
                    packYuyv(
                        y,
                        yRowStride,
                        u,
                        uRowStride,
                        uPixelStride,
                        v,
                        vRowStride,
                        vPixelStride,
                        width,
                        height,
                    )
                else -> null
            }

        private fun samplePlane(buf: ByteArray, rowStride: Int, pixelStride: Int, x: Int, y: Int): Byte {
            val idx = y * rowStride + x * pixelStride
            return if (idx in buf.indices) buf[idx] else 0
        }

        private fun packNv12(
            y: ByteArray,
            yRowStride: Int,
            u: ByteArray,
            uRowStride: Int,
            uPixelStride: Int,
            v: ByteArray,
            vRowStride: Int,
            vPixelStride: Int,
            width: Int,
            height: Int,
        ): ByteArray {
            val ySize = width * height
            val out = ByteArray(ySize + ySize / 2)
            for (row in 0 until height) {
                for (col in 0 until width) {
                    out[row * width + col] = samplePlane(y, yRowStride, 1, col, row)
                }
            }
            var dst = ySize
            for (row in 0 until height / 2) {
                for (col in 0 until width / 2) {
                    out[dst++] = samplePlane(u, uRowStride, uPixelStride, col, row)
                    out[dst++] = samplePlane(v, vRowStride, vPixelStride, col, row)
                }
            }
            return out
        }

        private fun packI420(
            y: ByteArray,
            yRowStride: Int,
            u: ByteArray,
            uRowStride: Int,
            uPixelStride: Int,
            v: ByteArray,
            vRowStride: Int,
            vPixelStride: Int,
            width: Int,
            height: Int,
        ): ByteArray {
            val ySize = width * height
            val uvSize = ySize / 4
            val out = ByteArray(ySize + uvSize * 2)
            for (row in 0 until height) {
                for (col in 0 until width) {
                    out[row * width + col] = samplePlane(y, yRowStride, 1, col, row)
                }
            }
            var uDst = ySize
            var vDst = ySize + uvSize
            for (row in 0 until height / 2) {
                for (col in 0 until width / 2) {
                    out[uDst++] = samplePlane(u, uRowStride, uPixelStride, col, row)
                    out[vDst++] = samplePlane(v, vRowStride, vPixelStride, col, row)
                }
            }
            return out
        }

        private fun packYuyv(
            y: ByteArray,
            yRowStride: Int,
            u: ByteArray,
            uRowStride: Int,
            uPixelStride: Int,
            v: ByteArray,
            vRowStride: Int,
            vPixelStride: Int,
            width: Int,
            height: Int,
        ): ByteArray {
            val out = ByteArray(width * height * YUYV_BPP)
            var dst = 0
            for (row in 0 until height) {
                var col = 0
                while (col + 1 < width) {
                    val uvCol = col / 2
                    val uvRow = row / 2
                    out[dst++] = samplePlane(y, yRowStride, 1, col, row)
                    out[dst++] = samplePlane(u, uRowStride, uPixelStride, uvCol, uvRow)
                    out[dst++] = samplePlane(y, yRowStride, 1, col + 1, row)
                    out[dst++] = samplePlane(v, vRowStride, vPixelStride, uvCol, uvRow)
                    col += 2
                }
            }
            return out
        }
    }
}
