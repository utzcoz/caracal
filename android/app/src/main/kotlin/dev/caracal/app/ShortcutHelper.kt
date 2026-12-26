package dev.caracal.app

import android.content.Context
import android.content.Intent
import android.content.pm.ShortcutInfo
import android.content.pm.ShortcutManager
import android.graphics.drawable.Icon

object ShortcutHelper {
    fun isPinShortcutSupported(context: Context): Boolean {
        val manager = context.getSystemService(ShortcutManager::class.java)
        return manager?.isRequestPinShortcutSupported == true
    }

    fun pinAppShortcut(
        context: Context,
        shortcutId: String,
        label: String,
        launchIntent: Intent,
        icon: Icon? = null,
    ): Boolean {
        val manager = context.getSystemService(ShortcutManager::class.java)
        return if (manager != null && manager.isRequestPinShortcutSupported) {
            val safeIntent =
                Intent(launchIntent).apply {
                    if (action == null) action = Intent.ACTION_VIEW
                }
            val info =
                ShortcutInfo.Builder(context, shortcutId)
                    .setShortLabel(label)
                    .setLongLabel(label)
                    .setIcon(icon ?: Icon.createWithResource(context, R.mipmap.ic_launcher))
                    .setIntent(safeIntent)
                    .build()
            if (manager.pinnedShortcuts.any { it.id == shortcutId }) {
                manager.updateShortcuts(listOf(info))
                true
            } else {
                manager.requestPinShortcut(info, null)
            }
        } else {
            false
        }
    }
}
