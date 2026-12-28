package dev.caracal.app

import android.content.Context
import android.content.SharedPreferences
import android.graphics.Rect

internal data class SavedWindowSize(
    val width: Int,
    val height: Int,
)

internal object WindowBoundsStore {
    const val MIN_WIDTH = 320
    const val MAX_WIDTH = 7680
    const val MIN_HEIGHT = 240
    const val MAX_HEIGHT = 4320
    const val MAX_ENTRIES = 64
    private const val MAX_KEY_LEN = 64
    private const val DEFAULT_ORIGIN_X = 64
    private const val DEFAULT_ORIGIN_Y = 64
    private const val PREFS_NAME = "caracal_window_bounds"
    private const val ORDER_KEY = "__order__"
    private val TITLE_SEPARATORS = listOf(" — ", " - ", " | ")
    private val INVALID_KEY_CHARS = Regex("[^a-z0-9._-]+")

    fun normalizeKey(title: String): String {
        val trimmed = title.trim()
        val base =
            TITLE_SEPARATORS.mapNotNull { sep ->
                    val idx = trimmed.indexOf(sep)
                    if (idx > 0) trimmed.substring(idx + sep.length) else null
                }
                .firstOrNull() ?: trimmed
        val normalized = base.lowercase().replace(INVALID_KEY_CHARS, "_").trim('_')
        return if (normalized.length > MAX_KEY_LEN) normalized.take(MAX_KEY_LEN) else normalized
    }

    fun load(context: Context, title: String): SavedWindowSize? {
        val key = normalizeKey(title)
        val raw = if (key.isEmpty()) null else prefs(context).getString(key, null)
        return raw?.let { parseSize(it) }
    }

    fun save(context: Context, title: String, width: Int, height: Int) {
        val key = normalizeKey(title)
        if (key.isEmpty() || !isValidSize(width, height)) return
        val store = prefs(context)
        val order = readOrder(store)
        order.remove(key)
        order.add(key)
        val editor = store.edit().putString(key, "${width}x$height")
        while (order.size > MAX_ENTRIES) {
            val evicted = order.removeAt(0)
            editor.remove(evicted)
        }
        editor.putString(ORDER_KEY, order.joinToString(",")).apply()
    }

    fun buildLaunchBounds(context: Context, title: String): Rect? {
        val saved = load(context, title) ?: return null
        return Rect(
            DEFAULT_ORIGIN_X,
            DEFAULT_ORIGIN_Y,
            DEFAULT_ORIGIN_X + saved.width,
            DEFAULT_ORIGIN_Y + saved.height,
        )
    }

    fun count(context: Context): Int = readOrder(prefs(context)).size

    fun clearAll(context: Context): Int {
        val store = prefs(context)
        val previous = readOrder(store).size
        store.edit().clear().apply()
        return previous
    }

    private fun parseSize(raw: String): SavedWindowSize? {
        val parts = raw.split('x')
        val width = if (parts.size == 2) parts[0].toIntOrNull() else null
        val height = if (parts.size == 2) parts[1].toIntOrNull() else null
        return if (width != null && height != null && isValidSize(width, height)) {
            SavedWindowSize(width, height)
        } else {
            null
        }
    }

    private fun isValidSize(width: Int, height: Int): Boolean =
        width in MIN_WIDTH..MAX_WIDTH && height in MIN_HEIGHT..MAX_HEIGHT

    private fun readOrder(store: SharedPreferences): MutableList<String> {
        val raw = store.getString(ORDER_KEY, null).orEmpty()
        if (raw.isEmpty()) return mutableListOf()
        return raw.split(',').filter { it.isNotEmpty() }.toMutableList()
    }

    private fun prefs(context: Context): SharedPreferences =
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
}
