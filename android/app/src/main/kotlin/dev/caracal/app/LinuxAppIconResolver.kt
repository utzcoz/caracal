package dev.caracal.app

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.drawable.Icon
import androidx.core.graphics.createBitmap
import androidx.core.graphics.toColorInt
import java.io.File
import java.util.Locale

internal object LinuxAppIconResolver {
    private const val ADAPTIVE_CANVAS_PX = 192
    private const val ADAPTIVE_SAFE_PX = 116
    private const val CANVAS_BG_HEX = "#F4F6FA"
    private const val DESKTOP_ENTRY_HEADER = "[Desktop Entry]"
    private const val ICON_KEY = "Icon="

    private val EXCLUDED_DESKTOP_SUFFIXES = listOf("-settings.desktop", "-server.desktop", "client.desktop")

    internal fun findRasterIcon(rootfsDir: File, iconName: String): File? =
        IconFileLocator.findRasterIcon(rootfsDir, iconName)

    fun loadAdaptiveIcon(rootfsDir: File, app: CatalogManager.CatalogApp): Icon? {
        val source = resolveIconFile(rootfsDir, app)?.let { BitmapFactory.decodeFile(it.absolutePath) }
        return source?.let { bmp ->
            try {
                Icon.createWithAdaptiveBitmap(renderAdaptiveCanvas(bmp))
            } finally {
                bmp.recycle()
            }
        }
    }

    internal fun resolveIconFile(rootfsDir: File, app: CatalogManager.CatalogApp): File? {
        val stems = collectCandidateStems(app)
        val iconNames = LinkedHashSet<String>()
        for (desktopFile in findMatchingDesktopFiles(rootfsDir, stems)) {
            parseDesktopEntryIcon(desktopFile)?.let { iconNames.add(it) }
        }
        iconNames.addAll(stems)
        return iconNames.firstNotNullOfOrNull { name -> IconFileLocator.findRasterIcon(rootfsDir, name) }
    }

    internal fun parseDesktopEntryIcon(desktopFile: File): String? {
        if (!desktopFile.isFile || !desktopFile.canRead()) return null
        var inMainEntry = false
        var iconValue: String? = null
        desktopFile.useLines { lines ->
            val iter = lines.iterator()
            var done = false
            while (iter.hasNext() && !done) {
                val line = iter.next().trim()
                if (line.startsWith('[') && line.endsWith(']')) {
                    done = inMainEntry
                    inMainEntry = line == DESKTOP_ENTRY_HEADER
                } else if (inMainEntry && line.startsWith(ICON_KEY)) {
                    iconValue = line.removePrefix(ICON_KEY).trim().takeIf { it.isNotEmpty() }
                    done = true
                }
            }
        }
        return iconValue
    }

    private fun renderAdaptiveCanvas(source: Bitmap): Bitmap {
        val canvasBitmap = createBitmap(ADAPTIVE_CANVAS_PX, ADAPTIVE_CANVAS_PX)
        val canvas = Canvas(canvasBitmap)
        canvas.drawColor(CANVAS_BG_HEX.toColorInt())
        val scale =
            minOf(
                ADAPTIVE_SAFE_PX.toFloat() / source.width.coerceAtLeast(1).toFloat(),
                ADAPTIVE_SAFE_PX.toFloat() / source.height.coerceAtLeast(1).toFloat(),
            )
        val drawW = source.width * scale
        val drawH = source.height * scale
        val left = (ADAPTIVE_CANVAS_PX - drawW) / 2f
        val top = (ADAPTIVE_CANVAS_PX - drawH) / 2f
        val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        canvas.drawBitmap(source, null, RectF(left, top, left + drawW, top + drawH), paint)
        return canvasBitmap
    }

    private fun collectCandidateStems(app: CatalogManager.CatalogApp): List<String> {
        val stems = LinkedHashSet<String>()
        stems.add(app.id.lowercase(Locale.ROOT))
        val execToken = app.exec.trim().split(Regex("\\s+")).firstOrNull().orEmpty()
        val execBase = File(execToken).name.lowercase(Locale.ROOT)
        if (execBase.isNotEmpty()) stems.add(execBase)
        for (pkg in app.packages) {
            val clean = pkg.trim().lowercase(Locale.ROOT)
            if (clean.isNotEmpty()) stems.add(clean)
        }
        return stems.toList()
    }

    private fun findMatchingDesktopFiles(rootfsDir: File, stems: List<String>): List<File> {
        val dirs =
            listOf(
                File(rootfsDir, "usr/share/applications"),
                File(rootfsDir, "usr/local/share/applications"),
            )
        val allDesktop = dirs.flatMap { dir ->
            dir.listFiles { f -> f.isFile && f.name.endsWith(".desktop") }.orEmpty().toList()
        }
        val ranked = ArrayList<Pair<Int, File>>()
        for (file in allDesktop) {
            val priority = desktopMatchPriority(file.name.lowercase(Locale.ROOT), stems)
            if (priority < Int.MAX_VALUE) {
                ranked.add(priority to file)
            }
        }
        return ranked
            .sortedWith(compareBy<Pair<Int, File>> { it.first }.thenBy { it.second.name.length })
            .map { it.second }
    }

    private fun desktopMatchPriority(fileName: String, stems: List<String>): Int {
        if (EXCLUDED_DESKTOP_SUFFIXES.any { fileName.endsWith(it) }) return Int.MAX_VALUE
        var best = Int.MAX_VALUE
        for (stem in stems) {
            val score =
                when {
                    fileName == "$stem.desktop" -> 0
                    fileName.endsWith(".$stem.desktop") -> 1
                    fileName == "$stem-startcenter.desktop" -> 2
                    fileName.startsWith("$stem-") -> 3
                    else -> Int.MAX_VALUE
                }
            if (score < best) best = score
        }
        return best
    }
}

private object IconFileLocator {
    private val PREFERRED_THEMES =
        listOf("hicolor", "oxygen", "breeze", "breeze-dark", "Adwaita", "Papirus", "gnome")
    private val ICON_SIZES =
        listOf("512x512", "256x256", "192x192", "128x128", "96x96", "64x64", "48x48", "32x32")
    private val ICON_CATEGORIES = listOf("apps", "categories", "places", "devices")
    private val RASTER_EXTENSIONS = listOf(".png", ".webp", ".jpg", ".jpeg")

    fun findRasterIcon(rootfsDir: File, iconName: String): File? {
        if (iconName.startsWith('/')) {
            return File(rootfsDir, iconName.removePrefix("/")).takeIf(::isReadableRaster)
        }
        val themeMatch =
            orderedThemeDirs(File(rootfsDir, "usr/share/icons")).firstNotNullOfOrNull { themeDir ->
                findInThemeDir(themeDir, iconName)
            }
        return themeMatch ?: findInPixmaps(File(rootfsDir, "usr/share/pixmaps"), iconName)
    }

    private fun orderedThemeDirs(iconsRoot: File): List<File> {
        if (!iconsRoot.isDirectory) return emptyList()
        val ordered = LinkedHashMap<String, File>()
        for (name in PREFERRED_THEMES) {
            val dir = File(iconsRoot, name)
            if (dir.isDirectory) ordered[name] = dir
        }
        iconsRoot
            .listFiles { f -> f.isDirectory }
            .orEmpty()
            .sortedBy { it.name }
            .forEach { ordered.putIfAbsent(it.name, it) }
        return ordered.values.toList()
    }

    private val ICON_SUBDIRS = listOf("", "base")

    private fun findInThemeDir(themeDir: File, iconName: String): File? =
        ICON_SUBDIRS.firstNotNullOfOrNull { sub ->
            val root = if (sub.isEmpty()) themeDir else File(themeDir, sub)
            ICON_SIZES.firstNotNullOfOrNull { size ->
                ICON_CATEGORIES.firstNotNullOfOrNull { category ->
                    val base = File(root, "$size/$category")
                    RASTER_EXTENSIONS.map { ext -> File(base, "$iconName$ext") }
                        .firstOrNull(::isReadableRaster)
                }
            }
        }

    private fun findInPixmaps(pixmapsDir: File, iconName: String): File? {
        if (!pixmapsDir.isDirectory) return null
        val candidates =
            listOf(File(pixmapsDir, iconName)) +
                RASTER_EXTENSIONS.map { ext -> File(pixmapsDir, "$iconName$ext") }
        return candidates.firstOrNull(::isReadableRaster)
    }

    private fun isReadableRaster(file: File): Boolean {
        if (!file.isFile || !file.canRead()) return false
        val lower = file.name.lowercase(Locale.ROOT)
        return RASTER_EXTENSIONS.any { lower.endsWith(it) }
    }
}
