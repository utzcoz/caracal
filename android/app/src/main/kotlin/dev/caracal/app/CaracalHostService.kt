package dev.caracal.app

import android.app.Activity
import android.app.ActivityOptions
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import android.view.Display
import dev.caracal.protocol.CaracalBridgesNative
import dev.caracal.protocol.CaracalHostNative
import java.io.File
import java.lang.ref.WeakReference
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean

class CaracalHostService : Service() {
    data class WindowInfo(
        val token: Long,
        val width: Int,
        val height: Int,
        val title: String,
    )

    private val mainHandler = Handler(Looper.getMainLooper())
    private lateinit var desktopBridgeSync: DesktopBridgeSync
    private lateinit var bridgeManager: CaracalBridgeManager
    private lateinit var procTelemetry: ProcTelemetryUpdater
    private var frameUpscaler: LiteRtFrameUpscaler? = null

    private val windowCallback =
        object : CaracalHostNative.WindowCallback {
            override fun onWindowCreated(token: Long, width: Int, height: Int, title: String) {
                Log.i(
                    TAG,
                    "onWindowCreated token=0x${token.toULong().toString(HEX_RADIX)} " +
                        "${width}x$height title='$title'",
                )
                activeWindowsMap[token] = WindowInfo(token, width, height, title)
                mainHandler.post {
                    launchWindowActivity(token, width, height, title)
                }
            }

            override fun onWindowDestroyed(token: Long) {
                Log.i(TAG, "onWindowDestroyed token=0x${token.toULong().toString(HEX_RADIX)}")
                activeWindowsMap.remove(token)
                val listener = destroyListeners.remove(token)
                if (listener != null) {
                    mainHandler.post { listener() }
                }
            }

            override fun onClipboardChanged(mime: String, data: ByteArray) {
                desktopBridgeSync.applyGuestClipboard(mime, data)
            }

            override fun onCursorShapeChanged(token: Long, shape: Int) {
                mainHandler.post {
                    CaracalWindowActivity.trackedActivities[token]?.get()?.let {
                        applyWindowCursorShape(it, shape)
                    }
                }
            }

            override fun onPointerLockChanged(token: Long, mode: Int) {
                mainHandler.post {
                    CaracalWindowActivity.trackedActivities[token]?.get()?.let {
                        applyWindowPointerLock(it, mode)
                    }
                }
            }

            override fun onWindowIconChanged(
                token: Long,
                width: Int,
                height: Int,
                rgba: ByteArray?,
                iconName: String?,
            ) {
                mainHandler.post {
                    CaracalWindowActivity.trackedActivities[token]?.get()?.let {
                        applyWindowTaskIcon(it, width, height, rgba, iconName)
                    }
                }
            }

            override fun onDragOutRequested(token: Long, mime: String, data: ByteArray) {
                mainHandler.post {
                    CaracalWindowActivity.trackedActivities[token]?.get()?.let {
                        startAndroidDragOut(it, mime, data)
                    }
                }
            }
        }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        activeInstance = this
        desktopBridgeSync = DesktopBridgeSync(applicationContext, mainHandler)
        bridgeManager = CaracalBridgeManager(applicationContext)
        procTelemetry = ProcTelemetryUpdater(File(filesDir, "run/proc"))
        val upscaler = LiteRtFrameUpscaler(applicationContext)
        frameUpscaler = upscaler
        try {
            CaracalHostNative.nativeSetFrameUpscaler(upscaler)
            CaracalHostNative.nativeSetUpscaleEnabled(CaracalPreferences.isUpscaleEnabled(applicationContext))
        } catch (err: UnsatisfiedLinkError) {
            Log.w(TAG, "Upscaler native registration skipped: ${err.message}")
        }
        ensureNotificationChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val notification = buildNotification()
        startForeground(
            NOTIFICATION_ID,
            notification,
            ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE,
        )

        if (brokerStarted.compareAndSet(false, true)) {
            val sessDir = sessionDir(applicationContext).apply { mkdirs() }
            xdgDir(applicationContext).mkdirs()
            val rc = CaracalHostNative.nativeStartBroker(sessDir.absolutePath, windowCallback)
            if (rc != 0 && rc != EALREADY_RC) {
                brokerStarted.set(false)
                Log.e(TAG, "nativeStartBroker failed rc=$rc dir=${sessDir.absolutePath}")
            } else {
                Log.i(TAG, "Host broker running at ${sessDir.absolutePath} (rc=$rc)")
                desktopBridgeSync.start()
                val capsDir = File(filesDir, "run/caps").apply { mkdirs() }
                val bRc = CaracalBridgesNative.nativeStartBridges(capsDir.absolutePath, bridgeManager)
                if (bRc == 0 || bRc == EALREADY_RC) {
                    bridgesStarted.set(bRc == 0)
                    Log.i(TAG, "Host bridges running at ${capsDir.absolutePath} (rc=$bRc)")
                } else {
                    Log.w(TAG, "nativeStartBridges failed rc=$bRc")
                }
                procTelemetry.start()
            }
        }

        return START_STICKY
    }

    internal fun requestDisplayMetricsSync(displayId: Int) {
        if (::desktopBridgeSync.isInitialized) {
            mainHandler.post { desktopBridgeSync.pushDisplayMetrics(displayId) }
        }
    }

    override fun onDestroy() {
        Log.i(TAG, "CaracalHostService stopping broker")
        activeInstance = null
        if (::desktopBridgeSync.isInitialized) {
            desktopBridgeSync.stop()
        }
        activeWindowsMap.clear()
        destroyListeners.clear()
        if (::procTelemetry.isInitialized) {
            procTelemetry.stop()
        }
        if (::bridgeManager.isInitialized) {
            bridgeManager.closeAll()
        }
        if (bridgesStarted.compareAndSet(true, false)) {
            CaracalBridgesNative.nativeStopBridges()
        }
        if (brokerStarted.compareAndSet(true, false)) {
            CaracalHostNative.nativeStopBroker()
        }
        AppStoreManager.stopCompositor(applicationContext)
        try {
            CaracalHostNative.nativeSetFrameUpscaler(null)
        } catch (_: UnsatisfiedLinkError) {
            // Native host library may not be loaded in unit/service teardown tests.
        }
        frameUpscaler?.close()
        frameUpscaler = null
        super.onDestroy()
    }

    private fun launchWindowActivity(token: Long, width: Int, height: Int, title: String) {
        if (!autoLaunchWindowActivity) return
        try {
            val launch =
                Intent(this, CaracalWindowActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_MULTIPLE_TASK)
                    putExtra(CaracalWindowActivity.EXTRA_WINDOW_TOKEN, token)
                    putExtra(CaracalWindowActivity.EXTRA_WINDOW_WIDTH, width)
                    putExtra(CaracalWindowActivity.EXTRA_WINDOW_HEIGHT, height)
                    putExtra(CaracalWindowActivity.EXTRA_WINDOW_TITLE, title)
                }
            val displayId = DisplayPreferenceStore.resolveForLaunch(this, title, activeTargetDisplayId)
            val optionsBuilder = ActivityOptions.makeBasic().setLaunchDisplayId(displayId)
            WindowBoundsStore.buildLaunchBounds(this, title)?.let { bounds ->
                optionsBuilder.setLaunchBounds(bounds)
            }
            val options = optionsBuilder.toBundle()
            try {
                startActivity(launch, options)
            } catch (e: SecurityException) {
                Log.w(TAG, "Launch on display $displayId denied (${e.message}); retrying default")
                startActivity(launch)
            } catch (e: IllegalStateException) {
                Log.w(TAG, "Launch on display $displayId failed (${e.message}); retrying default")
                startActivity(launch)
            }
        } catch (e: ActivityNotFoundException) {
            Log.w(TAG, "Failed to launch CaracalWindowActivity: ${e.message}")
        } catch (e: SecurityException) {
            Log.w(TAG, "Failed to launch CaracalWindowActivity: ${e.message}")
        } catch (e: IllegalStateException) {
            Log.w(TAG, "Failed to launch CaracalWindowActivity: ${e.message}")
        }
    }

    private fun ensureNotificationChannel() {
        val nm = getSystemService(NotificationManager::class.java)
        val ch =
            NotificationChannel(
                    CHANNEL_ID,
                    getString(R.string.notif_channel_name),
                    NotificationManager.IMPORTANCE_LOW,
                )
                .apply {
                    description = getString(R.string.notif_channel_desc)
                }
        nm.createNotificationChannel(ch)
    }

    private fun buildNotification(): Notification =
        Notification.Builder(this, CHANNEL_ID)
            .setContentTitle(getString(R.string.notif_title))
            .setContentText(getString(R.string.notif_text))
            .setSmallIcon(android.R.drawable.stat_notify_more)
            .setOngoing(true)
            .build()

    companion object {
        private const val TAG = "Caracal"
        private const val HEX_RADIX = 16
        private const val CHANNEL_ID = "caracal_host_channel"
        private const val NOTIFICATION_ID = 1001
        private const val EALREADY_RC = -114

        @Volatile internal var activeTargetDisplayId: Int? = null
        @Volatile private var autoLaunchWindowActivity = true
        @Volatile internal var activeInstance: CaracalHostService? = null
        private val brokerStarted = AtomicBoolean(false)
        private val bridgesStarted = AtomicBoolean(false)
        private val activeWindowsMap = ConcurrentHashMap<Long, WindowInfo>()
        private val destroyListeners = ConcurrentHashMap<Long, () -> Unit>()

        fun setTargetDisplayId(displayId: Int?) {
            activeTargetDisplayId = displayId
        }

        fun setAutoLaunchWindowActivity(enabled: Boolean) {
            autoLaunchWindowActivity = enabled
        }

        fun sessionDir(context: Context): File = File(context.filesDir, "run/session")

        fun xdgDir(context: Context): File = File(context.filesDir, "run/xdg")

        fun start(context: Context) {
            val intent = Intent(context, CaracalHostService::class.java)
            context.startForegroundService(intent)
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, CaracalHostService::class.java))
        }

        fun isRunning(): Boolean = brokerStarted.get()

        fun activeWindows(): List<WindowInfo> = activeWindowsMap.values.toList()

        fun firstWindowToken(): Long? = activeWindowsMap.keys.firstOrNull()

        fun registerDestroyListener(token: Long, listener: () -> Unit) {
            destroyListeners[token] = listener
        }

        fun unregisterDestroyListener(token: Long) {
            destroyListeners.remove(token)
        }
    }
}

internal object ForegroundActivityTracker {
    @Volatile private var ref: WeakReference<Activity>? = null

    fun set(activity: Activity?) {
        ref = activity?.let { WeakReference(it) }
    }

    fun get(): Activity? = ref?.get()?.takeIf { !it.isDestroyed }
}

internal fun resolveLaunchDisplayId(
    explicitDisplayId: Int? = CaracalHostService.activeTargetDisplayId,
): Int = explicitDisplayId ?: Display.DEFAULT_DISPLAY

internal fun Activity.safeDisplayId(): Int =
    try {
        display?.displayId ?: Display.DEFAULT_DISPLAY
    } catch (_: UnsupportedOperationException) {
        Display.DEFAULT_DISPLAY
    }

internal fun syncHostDisplayMetrics(displayId: Int = resolveLaunchDisplayId()) {
    CaracalHostService.activeInstance?.requestDisplayMetricsSync(displayId)
}
