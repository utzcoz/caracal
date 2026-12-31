package dev.caracal.app

import android.app.Activity
import android.app.ActivityManager
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.view.DragEvent
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.PointerIcon
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.graphics.createBitmap
import androidx.core.graphics.toColorInt
import dev.caracal.protocol.CaracalHostNative
import dev.caracal.protocol.CaracalProto
import java.io.File
import java.lang.ref.WeakReference
import java.nio.ByteBuffer
import java.util.concurrent.ConcurrentHashMap

class CaracalWindowActivity : Activity(), SurfaceHolder.Callback {
    private var windowToken: Long = 0L
    internal var windowTitle: String = ""
    internal lateinit var surfaceView: CaracalSurfaceView
    internal lateinit var overlayHud: WindowOverlayHud
    private lateinit var inputDispatcher: CaracalInputDispatcher
    private lateinit var phoneChrome: WindowChromeViews
    private lateinit var phoneTopBar: LinearLayout

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        windowToken = intent.getLongExtra(EXTRA_WINDOW_TOKEN, 0L)
        val width = intent.getIntExtra(EXTRA_WINDOW_WIDTH, DEFAULT_WIDTH)
        val height = intent.getIntExtra(EXTRA_WINDOW_HEIGHT, DEFAULT_HEIGHT)
        val title =
            intent.getStringExtra(EXTRA_WINDOW_TITLE)?.takeIf { it.isNotBlank() }
                ?: getString(R.string.window_default_title)
        windowTitle = title
        if (windowToken != 0L) {
            trackedTitles[windowToken] = title
        }

        setTaskDescription(
            ActivityManager.TaskDescription.Builder().setLabel(title).build(),
        )

        inputDispatcher = CaracalInputDispatcher(windowToken) { surfaceView.width to surfaceView.height }
        surfaceView = buildWindowSurfaceView(this, windowToken, inputDispatcher)
        overlayHud = WindowOverlayHud(this)
        activeSurfaceView = WeakReference(surfaceView)
        if (windowToken != 0L) {
            trackedSurfaceViews[windowToken] = WeakReference(surfaceView)
            trackedActivities[windowToken] = WeakReference(this)
        }
        val chrome =
            PhoneWindowChrome.build(
                activity = this,
                title = title,
                surfaceView = surfaceView,
                overlayHud = overlayHud,
                inputDispatcher = inputDispatcher,
            )
        phoneChrome = chrome
        phoneTopBar = chrome.topBar
        PhoneWindowChrome.syncCompactVisibility(this, chrome)
        setContentView(chrome.root)
        PhoneWindowChrome.applySystemBarAppearance(this, isDarkThemeActive(this))
        surfaceView.requestFocus()
        syncHostDisplayMetrics(safeDisplayId())

        if (windowToken != 0L) {
            CaracalHostService.registerDestroyListener(windowToken) {
                Log.i(
                    TAG,
                    "Closing CaracalWindowActivity for token=0x${windowToken.toULong().toString(HEX_RADIX)}",
                )
                finish()
            }
        }

        Log.i(
            TAG,
            "CaracalWindowActivity created token=0x${windowToken.toULong().toString(HEX_RADIX)} " +
                "${width}x$height title='$title'",
        )
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (::phoneChrome.isInitialized) {
            PhoneWindowChrome.syncCompactVisibility(this, phoneChrome)
            PhoneWindowChrome.applyTheme(this, phoneChrome)
        }
        syncHostDisplayMetrics(safeDisplayId())
    }

    override fun onMultiWindowModeChanged(isInMultiWindowMode: Boolean, newConfig: Configuration) {
        super.onMultiWindowModeChanged(isInMultiWindowMode, newConfig)
        if (::phoneChrome.isInitialized) {
            PhoneWindowChrome.syncCompactVisibility(this, phoneChrome)
        }
    }

    override fun onDestroy() {
        inputDispatcher.releaseHeldMouseButtons()
        inputDispatcher.quickKeys.releaseAll()
        runCatching { surfaceView.releasePointerCapture() }
        if (windowToken != 0L) {
            trackedSurfaceViews.remove(windowToken)
            trackedActivities.remove(windowToken)
            CaracalHostService.unregisterDestroyListener(windowToken)
            CaracalHostNative.nativeSetWindowSurface(windowToken, null)
        }
        super.onDestroy()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) {
            lastResumedTitle = windowTitle
            ForegroundActivityTracker.set(this)
            inputDispatcher.activateWindow()
            syncHostDisplayMetrics(safeDisplayId())
        } else {
            if (ForegroundActivityTracker.get() === this) {
                ForegroundActivityTracker.set(null)
            }
            runCatching { surfaceView.releasePointerCapture() }
            inputDispatcher.releaseHeldMouseButtons()
        }
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        if (windowToken != 0L) {
            CaracalHostNative.nativeSetWindowSurface(windowToken, holder.surface)
        }
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        lastSurfaceSize = width to height
        if (windowToken != 0L) {
            trackedSurfaces[windowToken] = width to height
        }
        if (isInMultiWindowMode) {
            window.decorView.post {
                val outerW = window.decorView.width
                val outerH = window.decorView.height
                if (outerW >= WindowBoundsStore.MIN_WIDTH && outerH >= WindowBoundsStore.MIN_HEIGHT) {
                    WindowBoundsStore.save(this, windowTitle, outerW, outerH)
                }
            }
        }
        val scaleFixed16 = DisplayScalePolicy.computeFractionalScaleFixed16(resources.displayMetrics.density)
        val logicalW = DisplayScalePolicy.logicalDimensionFixed16(width, scaleFixed16)
        val logicalH = DisplayScalePolicy.logicalDimensionFixed16(height, scaleFixed16)
        val upscaleActive = CaracalPreferences.isUpscaleEnabled(this) && scaleFixed16 > SCALE_1X_FIXED16
        val activeScale = if (upscaleActive) SCALE_1X_FIXED16 else scaleFixed16
        inputDispatcher.setSurfaceSize(logicalW, logicalH, scaleFixed16 = activeScale)
        if (windowToken != 0L) {
            CaracalHostNative.nativeSetWindowSurface(windowToken, holder.surface)
            try {
                CaracalHostNative.nativeSetWindowOutputSize(windowToken, width, height)
            } catch (_: UnsatisfiedLinkError) {
                // Native host library may not be loaded yet.
            }
            if (logicalW > 0 && logicalH > 0) {
                CaracalHostNative.nativeSendResize(windowToken, logicalW, logicalH, activeScale)
            }
        }
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        inputDispatcher.setSurfaceSize(0, 0)
        inputDispatcher.releaseHeldMouseButtons()
        if (windowToken != 0L) {
            CaracalHostNative.nativeSetWindowSurface(windowToken, null)
        }
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean =
        when {
            WindowTilingHelper.handleDesktopShortcut(this, windowToken, event) -> true
            inputDispatcher.onSurfaceKeyEvent(event) -> true
            else -> super.dispatchKeyEvent(event)
        }

    override fun onTouchEvent(event: MotionEvent): Boolean =
        if (inputDispatcher.onSurfaceTouchEvent(event)) true else super.onTouchEvent(event)

    override fun onGenericMotionEvent(event: MotionEvent): Boolean =
        if (inputDispatcher.onSurfaceGenericMotionEvent(event)) true else super.onGenericMotionEvent(event)

    companion object {
        private const val TAG = "Caracal"
        private const val HEX_RADIX = 16
        private const val DEFAULT_WIDTH = 960
        private const val DEFAULT_HEIGHT = 640

        const val EXTRA_WINDOW_TOKEN = "caracal.window_token"
        const val EXTRA_WINDOW_WIDTH = "caracal.window_width"
        const val EXTRA_WINDOW_HEIGHT = "caracal.window_height"
        const val EXTRA_WINDOW_TITLE = "caracal.window_title"

        const val INPUT_KEY = 1
        const val INPUT_PTR_MOTION = 2
        const val INPUT_PTR_BUTTON = 3
        const val INPUT_PTR_AXIS = 4

        const val BTN_LEFT = MouseButtonTracker.BTN_LEFT
        const val BTN_RIGHT = MouseButtonTracker.BTN_RIGHT
        const val BTN_MIDDLE = MouseButtonTracker.BTN_MIDDLE
        const val SCALE_1X_FIXED16 = DisplayScalePolicy.SCALE_1X_FIXED16

        @Volatile internal var lastResumedTitle: String? = null
        @Volatile internal var lastSurfaceSize: Pair<Int, Int>? = null
        @Volatile internal var activeSurfaceView: WeakReference<SurfaceView>? = null
        internal val trackedTitles = ConcurrentHashMap<Long, String>()
        internal val trackedSurfaces = ConcurrentHashMap<Long, Pair<Int, Int>>()
        internal val trackedSurfaceViews = ConcurrentHashMap<Long, WeakReference<SurfaceView>>()
        internal val trackedActivities = ConcurrentHashMap<Long, WeakReference<CaracalWindowActivity>>()

        internal fun resetTrackedState() {
            lastResumedTitle = null
            lastSurfaceSize = null
            activeSurfaceView = null
            trackedTitles.clear()
            trackedSurfaces.clear()
            trackedSurfaceViews.clear()
            trackedActivities.clear()
        }

        internal fun finishAllTracked() {
            val snapshot = trackedActivities.values.toList()
            trackedActivities.clear()
            for (ref in snapshot) {
                val activity = ref.get() ?: continue
                activity.runOnUiThread {
                    if (!activity.isFinishing) activity.finish()
                }
            }
        }

        fun androidKeyToEvdev(keyCode: Int): Int = InputEventMapper.androidKeyToEvdev(keyCode)
    }
}

internal data class ChromePalette(
    val bg: String,
    val bar: String,
    val button: String,
    val accent: String,
    val text: String,
    val onAccent: String,
)

internal data class WindowChromeViews(
    val root: LinearLayout,
    val topBar: LinearLayout,
    val titleView: TextView,
    val actionButtons: List<Button>,
    val rightClickButton: Button,
    val isRightClickArmed: () -> Boolean,
    val quickKeysViews: QuickKeysViews,
    val isCtrlSticky: () -> Boolean,
    val isAltSticky: () -> Boolean,
)

internal object PhoneWindowChrome {
    const val PHONE_BAR_TAG = "caracal_phone_top_bar"
    private const val COMPACT_WIDTH_LIMIT_DP = 600
    private val DARK_PALETTE =
        ChromePalette(
            bg = "#141A24",
            bar = "#18202D",
            button = "#253044",
            accent = "#E87435",
            text = "#F3F6FA",
            onAccent = "#1F0E05",
        )
    private val LIGHT_PALETTE =
        ChromePalette(
            bg = "#F8F9FC",
            bar = "#ECEFF6",
            button = "#DDE3EE",
            accent = "#C85A1E",
            text = "#141A24",
            onAccent = "#FFFFFF",
        )

    fun paletteFor(darkTheme: Boolean): ChromePalette = if (darkTheme) DARK_PALETTE else LIGHT_PALETTE

    fun shouldShowCompactBar(activity: Activity): Boolean =
        !activity.isInMultiWindowMode &&
            activity.resources.configuration.smallestScreenWidthDp < COMPACT_WIDTH_LIMIT_DP

    fun applySystemBarAppearance(activity: Activity, darkTheme: Boolean) {
        val controller = activity.window.insetsController ?: return
        val mask =
            WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
                WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
        controller.setSystemBarsAppearance(if (darkTheme) 0 else mask, mask)
    }

    fun applyTheme(activity: Activity, chrome: WindowChromeViews) {
        val darkTheme = isDarkThemeActive(activity)
        val palette = paletteFor(darkTheme)
        val density = activity.resources.displayMetrics.density
        chrome.root.setBackgroundColor(palette.bg.toColorInt())
        chrome.topBar.setBackgroundColor(palette.bar.toColorInt())
        chrome.titleView.setTextColor(palette.text.toColorInt())
        chrome.actionButtons.forEach { button ->
            val active = button === chrome.rightClickButton && chrome.isRightClickArmed()
            styleActionButton(button, density, palette, active)
        }
        WindowQuickKeysBar.applyTheme(
            activity,
            chrome.quickKeysViews,
            chrome.isCtrlSticky(),
            chrome.isAltSticky(),
        )
        applySystemBarAppearance(activity, darkTheme)
    }

    fun syncCompactVisibility(activity: Activity, chrome: WindowChromeViews) {
        val show = shouldShowCompactBar(activity)
        chrome.topBar.visibility = if (show) View.VISIBLE else View.GONE
        WindowQuickKeysBar.setVisibility(chrome.quickKeysViews, show)
    }

    fun build(
        activity: Activity,
        title: String,
        surfaceView: CaracalSurfaceView,
        overlayHud: WindowOverlayHud,
        inputDispatcher: CaracalInputDispatcher,
    ): WindowChromeViews {
        val palette = paletteFor(isDarkThemeActive(activity))
        val density = activity.resources.displayMetrics.density
        var rightClickArmed = false
        val titleView = buildWindowTitleView(activity, title, density, palette)
        val keysButton =
            buildActionButton(activity, activity.getString(R.string.window_btn_keys), density, palette) {
                toggleSoftKeyboard(activity, surfaceView)
            }
        val rightClickButton =
            buildActionButton(activity, activity.getString(R.string.window_btn_rclick), density, palette) {
                inputDispatcher.toggleRightClickArmed()
            }
        inputDispatcher.onRightClickStateChanged = { armed ->
            rightClickArmed = armed
            styleActionButton(rightClickButton, density, paletteFor(isDarkThemeActive(activity)), armed)
        }
        val closeButton =
            buildActionButton(activity, activity.getString(R.string.window_btn_close), density, palette) {
                activity.finish()
            }
        val topBar =
            buildTopBarContainer(activity, density, palette).apply {
                addView(titleView)
                addView(keysButton, chromeButtonLp(density))
                addView(rightClickButton, chromeButtonLp(density))
                addView(closeButton, chromeButtonLp(density))
            }
        val quickKeysViews = WindowQuickKeysBar.build(activity, inputDispatcher.quickKeys, palette)
        val root =
            buildWindowRootContainer(
                activity,
                topBar,
                quickKeysViews.container,
                surfaceView,
                overlayHud,
                palette,
            )
        return WindowChromeViews(
            root = root,
            topBar = topBar,
            titleView = titleView,
            actionButtons = listOf(keysButton, rightClickButton, closeButton),
            rightClickButton = rightClickButton,
            isRightClickArmed = { rightClickArmed },
            quickKeysViews = quickKeysViews,
            isCtrlSticky = { inputDispatcher.quickKeys.stickyCtrl },
            isAltSticky = { inputDispatcher.quickKeys.stickyAlt },
        )
    }

    private fun toggleSoftKeyboard(activity: Activity, surfaceView: CaracalSurfaceView) {
        val imm = activity.getSystemService(InputMethodManager::class.java) ?: return
        surfaceView.requestFocus()
        if (imm.isActive(surfaceView)) {
            imm.hideSoftInputFromWindow(surfaceView.windowToken, 0)
        } else {
            imm.showSoftInput(surfaceView, 0)
        }
    }
}

private fun buildWindowRootContainer(
    activity: Activity,
    topBar: LinearLayout,
    quickKeysView: View,
    surfaceView: CaracalSurfaceView,
    overlayHud: WindowOverlayHud,
    palette: ChromePalette,
): LinearLayout {
    val contentLp = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f)
    val surfaceFrame =
        FrameLayout(activity).apply {
            val fill =
                FrameLayout.LayoutParams(
                    FrameLayout.LayoutParams.MATCH_PARENT,
                    FrameLayout.LayoutParams.MATCH_PARENT,
                )
            addView(surfaceView, fill)
            addView(overlayHud, fill)
        }
    return LinearLayout(activity).apply {
        orientation = LinearLayout.VERTICAL
        setBackgroundColor(palette.bg.toColorInt())
        setOnApplyWindowInsetsListener { view, insets ->
            val safe =
                insets.getInsets(
                    WindowInsets.Type.statusBars() or
                        WindowInsets.Type.navigationBars() or
                        WindowInsets.Type.displayCutout() or
                        WindowInsets.Type.ime(),
                )
            view.setPadding(safe.left, safe.top, safe.right, safe.bottom)
            insets
        }
        addView(topBar)
        addView(quickKeysView)
        addView(surfaceFrame, contentLp)
    }
}

private const val RGBA_BYTES_PER_PIXEL = 4

internal fun startAndroidDragOut(
    activity: CaracalWindowActivity,
    mime: String,
    data: ByteArray,
): Boolean {
    val (clip, flags) =
        DragOutClipBuilder.buildAndroidDragClipData(
            context = activity,
            rootfsDir = File(activity.filesDir, "rootfs"),
            mime = mime,
            data = data,
        ) ?: return false
    return runCatching {
            val shadow = View.DragShadowBuilder(activity.surfaceView)
            activity.surfaceView.startDragAndDrop(clip, shadow, null, flags)
        }
        .getOrDefault(false)
}

internal fun applyWindowCursorShape(activity: CaracalWindowActivity, waylandShape: Int) {
    val ptrType = CursorShapeMapper.toAndroidPointerType(waylandShape)
    runCatching { activity.surfaceView.pointerIcon = PointerIcon.getSystemIcon(activity, ptrType) }
}

internal fun applyWindowPointerLock(activity: CaracalWindowActivity, mode: Int) {
    runCatching {
        if (mode == CaracalProto.POINTER_LOCK_LOCKED && activity.hasWindowFocus()) {
            activity.surfaceView.requestFocus()
            activity.surfaceView.requestPointerCapture()
        } else if (mode == CaracalProto.POINTER_LOCK_UNLOCKED) {
            activity.surfaceView.releasePointerCapture()
        }
    }
}

internal fun applyWindowTaskIcon(
    activity: CaracalWindowActivity,
    width: Int,
    height: Int,
    rgba: ByteArray?,
    iconName: String?,
) {
    val bmp =
        decodeWindowIconBitmap(File(activity.filesDir, "rootfs"), width, height, rgba, iconName) ?: return
    val description =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.CINNAMON_BUN) {
            ActivityManager.TaskDescription.Builder()
                .setLabel(activity.windowTitle)
                .setIcon(Icon.createWithBitmap(bmp))
                .build()
        } else {
            @Suppress("DEPRECATION") ActivityManager.TaskDescription(activity.windowTitle, bmp)
        }
    activity.setTaskDescription(description)
}

private fun buildWindowSurfaceView(
    activity: CaracalWindowActivity,
    token: Long,
    inputDispatcher: CaracalInputDispatcher,
): CaracalSurfaceView =
    CaracalSurfaceView(activity).apply {
        isFocusable = true
        isFocusableInTouchMode = true
        inputListener = inputDispatcher
        dropHandler = { event -> handleSurfaceDrag(activity, token, event) }
        holder.addCallback(activity)
    }

private fun handleSurfaceDrag(activity: Activity, windowToken: Long, event: DragEvent): Boolean =
    when (event.action) {
        DragEvent.ACTION_DRAG_STARTED,
        DragEvent.ACTION_DRAG_ENTERED,
        DragEvent.ACTION_DRAG_LOCATION,
        DragEvent.ACTION_DRAG_EXITED,
        DragEvent.ACTION_DRAG_ENDED -> true
        DragEvent.ACTION_DROP -> dispatchDropEvent(activity, windowToken, event)
        else -> false
    }

private fun dispatchDropEvent(activity: Activity, windowToken: Long, event: DragEvent): Boolean {
    val clip = if (windowToken != 0L) event.clipData else null
    val dropPayload = clip?.let {
        DropStagingHelper.extractDropPayload(activity, File(activity.filesDir, "rootfs"), it)
    }
    return if (dropPayload == null) {
        false
    } else {
        val dropX = event.x.toInt().coerceAtLeast(0)
        val dropY = event.y.toInt().coerceAtLeast(0)
        try {
            CaracalHostNative.nativeSendDndDrop(
                windowToken,
                dropX,
                dropY,
                dropPayload.first,
                dropPayload.second,
            ) == 0
        } catch (e: LinkageError) {
            Log.w("Caracal", "nativeSendDndDrop unavailable: ${e.message}")
            false
        }
    }
}

private fun decodeWindowIconBitmap(
    rootfsDir: File,
    width: Int,
    height: Int,
    rgba: ByteArray?,
    iconName: String?,
): Bitmap? {
    val maxDim = CaracalProto.CTRL_MAX_ICON_DIM
    val dimsValid = width in 1..maxDim && height in 1..maxDim
    val byteCount = width * height * RGBA_BYTES_PER_PIXEL
    val fromRgba =
        if (rgba != null && dimsValid && rgba.size >= byteCount) {
            runCatching {
                val bmp = createBitmap(width, height)
                bmp.copyPixelsFromBuffer(ByteBuffer.wrap(rgba, 0, byteCount))
                bmp
            }
                .getOrNull()
        } else {
            null
        }
    return fromRgba
        ?: iconName
            ?.takeIf { it.isNotBlank() }
            ?.let { LinuxAppIconResolver.findRasterIcon(rootfsDir, it) }
            ?.let { file -> runCatching { BitmapFactory.decodeFile(file.absolutePath) }.getOrNull() }
}
