package dev.caracal.app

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
import dev.caracal.protocol.CaracalHostNative
import java.io.File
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
        }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        desktopBridgeSync = DesktopBridgeSync(applicationContext, mainHandler)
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
            }
        }

        return START_STICKY
    }

    override fun onDestroy() {
        Log.i(TAG, "CaracalHostService stopping broker")
        if (::desktopBridgeSync.isInitialized) {
            desktopBridgeSync.stop()
        }
        activeWindowsMap.clear()
        destroyListeners.clear()
        if (brokerStarted.compareAndSet(true, false)) {
            CaracalHostNative.nativeStopBroker()
        }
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
            val displayId = targetDisplayId
            if (displayId != null) {
                val options = ActivityOptions.makeBasic().setLaunchDisplayId(displayId).toBundle()
                startActivity(launch, options)
            } else {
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
                    "Caracal Session Host",
                    NotificationManager.IMPORTANCE_LOW,
                )
                .apply {
                    description = "Runs the Caracal Wayland broker and audio bridge"
                }
        nm.createNotificationChannel(ch)
    }

    private fun buildNotification(): Notification =
        Notification.Builder(this, CHANNEL_ID)
            .setContentTitle("Caracal Linux Environment")
            .setContentText("Linux display and audio services are active")
            .setSmallIcon(android.R.drawable.stat_notify_more)
            .setOngoing(true)
            .build()

    companion object {
        private const val TAG = "Caracal"
        private const val HEX_RADIX = 16
        private const val CHANNEL_ID = "caracal_host_channel"
        private const val NOTIFICATION_ID = 1001
        private const val EALREADY_RC = -114

        @Volatile private var targetDisplayId: Int? = null
        @Volatile private var autoLaunchWindowActivity = true
        private val brokerStarted = AtomicBoolean(false)
        private val activeWindowsMap = ConcurrentHashMap<Long, WindowInfo>()
        private val destroyListeners = ConcurrentHashMap<Long, () -> Unit>()

        fun setTargetDisplayId(displayId: Int?) {
            targetDisplayId = displayId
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
