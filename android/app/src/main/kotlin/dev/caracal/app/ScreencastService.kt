package dev.caracal.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.util.Log
import java.util.concurrent.atomic.AtomicBoolean

class ScreencastService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        ensureNotificationChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            active.set(false)
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
        } else {
            val resultCode = intent?.getIntExtra(EXTRA_RESULT_CODE, 0) ?: 0
            if (resultCode == 0) {
                Log.w(TAG, "ScreencastService started without MediaProjection consent")
                active.set(false)
                stopSelf()
                return START_NOT_STICKY
            }
            try {
                startForeground(
                    NOTIFICATION_ID,
                    buildNotification(),
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION,
                )
                active.set(true)
                Log.i(TAG, "ScreencastService started")
            } catch (e: SecurityException) {
                Log.w(TAG, "ScreencastService foreground start denied: ${e.message}")
                active.set(false)
                stopSelf()
            }
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        active.set(false)
        Log.i(TAG, "ScreencastService stopped")
        super.onDestroy()
    }

    private fun ensureNotificationChannel() {
        val nm = getSystemService(NotificationManager::class.java)
        val channel =
            NotificationChannel(CHANNEL_ID, "Caracal Screencast", NotificationManager.IMPORTANCE_LOW).apply {
                description = "Active screen sharing session for Caracal guest apps"
            }
        nm.createNotificationChannel(channel)
    }

    private fun buildNotification(): Notification =
        Notification.Builder(this, CHANNEL_ID)
            .setContentTitle("Caracal Screencast")
            .setContentText("Screen capture bridge ready")
            .setSmallIcon(android.R.drawable.stat_notify_more)
            .setOngoing(true)
            .build()

    companion object {
        private const val TAG = "Caracal"
        private const val CHANNEL_ID = "caracal_screencast_channel"
        private const val NOTIFICATION_ID = 1002
        const val ACTION_START = "dev.caracal.app.action.SCREENCAST_START"
        const val ACTION_STOP = "dev.caracal.app.action.SCREENCAST_STOP"
        const val EXTRA_RESULT_CODE = "result_code"
        const val EXTRA_RESULT_DATA = "result_data"

        private val active = AtomicBoolean(false)

        fun start(context: Context) {
            val intent = Intent(context, ScreencastService::class.java).apply { action = ACTION_START }
            context.startForegroundService(intent)
        }

        fun startWithConsent(context: Context, resultCode: Int, data: Intent) {
            val intent =
                Intent(context, ScreencastService::class.java).apply {
                    action = ACTION_START
                    putExtra(EXTRA_RESULT_CODE, resultCode)
                    putExtra(EXTRA_RESULT_DATA, data)
                }
            context.startForegroundService(intent)
        }

        fun stop(context: Context) {
            val intent = Intent(context, ScreencastService::class.java).apply { action = ACTION_STOP }
            context.stopService(intent)
        }

        fun isActive(): Boolean = active.get()
    }
}
