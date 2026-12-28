package dev.caracal.app

import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import dev.caracal.protocol.CaracalHostNative
import dev.caracal.protocol.CaracalProto
import kotlin.math.cos
import kotlin.math.roundToInt
import kotlin.math.sin

internal data class PointerButtonChange(
    val evdevButton: Int,
    val pressed: Boolean,
)

internal data class EncodedScroll(
    val valueXFixed256: Int,
    val valueYFixed256: Int,
    val discreteX: Int,
    val discreteY: Int,
)

internal class MouseButtonTracker {
    private var pressedMask: Int = 0

    fun update(buttonState: Int): List<PointerButtonChange> {
        val masked = buttonState and SUPPORTED_BUTTON_MASK
        val changes = mutableListOf<PointerButtonChange>()
        for ((androidBtn, evdevBtn) in BUTTON_MAPPINGS) {
            val wasPressed = (pressedMask and androidBtn) != 0
            val isPressed = (masked and androidBtn) != 0
            if (wasPressed != isPressed) {
                changes.add(PointerButtonChange(evdevBtn, isPressed))
            }
        }
        pressedMask = masked
        return changes
    }

    fun releaseAll(): List<PointerButtonChange> {
        val prev = pressedMask
        pressedMask = 0
        if (prev == 0) return emptyList()
        val changes = mutableListOf<PointerButtonChange>()
        for ((androidBtn, evdevBtn) in BUTTON_MAPPINGS) {
            if ((prev and androidBtn) != 0) {
                changes.add(PointerButtonChange(evdevBtn, false))
            }
        }
        return changes
    }

    companion object {
        const val BTN_LEFT = 0x110
        const val BTN_RIGHT = 0x111
        const val BTN_MIDDLE = 0x112
        const val BTN_SIDE = 0x113
        const val BTN_EXTRA = 0x114

        private val BUTTON_MAPPINGS: List<Pair<Int, Int>> =
            listOf(
                MotionEvent.BUTTON_PRIMARY to BTN_LEFT,
                MotionEvent.BUTTON_SECONDARY to BTN_RIGHT,
                MotionEvent.BUTTON_TERTIARY to BTN_MIDDLE,
                MotionEvent.BUTTON_BACK to BTN_SIDE,
                MotionEvent.BUTTON_FORWARD to BTN_EXTRA,
            )

        private val SUPPORTED_BUTTON_MASK: Int = BUTTON_MAPPINGS.fold(0) { acc, pair -> acc or pair.first }
    }
}

internal object InputEventMapper {
    private const val SCROLL_FIXED_SCALE = 15f * 256f

    private val SYSTEM_PASSTHROUGH_KEYS: Set<Int> =
        setOf(
            KeyEvent.KEYCODE_VOLUME_UP,
            KeyEvent.KEYCODE_VOLUME_DOWN,
            KeyEvent.KEYCODE_VOLUME_MUTE,
            KeyEvent.KEYCODE_POWER,
            KeyEvent.KEYCODE_BRIGHTNESS_DOWN,
            KeyEvent.KEYCODE_BRIGHTNESS_UP,
        )

    private val KEY_TO_EVDEV: Map<Int, Int> =
        mapOf(
            KeyEvent.KEYCODE_ESCAPE to 1,
            KeyEvent.KEYCODE_1 to 2,
            KeyEvent.KEYCODE_2 to 3,
            KeyEvent.KEYCODE_3 to 4,
            KeyEvent.KEYCODE_4 to 5,
            KeyEvent.KEYCODE_5 to 6,
            KeyEvent.KEYCODE_6 to 7,
            KeyEvent.KEYCODE_7 to 8,
            KeyEvent.KEYCODE_8 to 9,
            KeyEvent.KEYCODE_9 to 10,
            KeyEvent.KEYCODE_0 to 11,
            KeyEvent.KEYCODE_MINUS to 12,
            KeyEvent.KEYCODE_EQUALS to 13,
            KeyEvent.KEYCODE_DEL to 14,
            KeyEvent.KEYCODE_TAB to 15,
            KeyEvent.KEYCODE_Q to 16,
            KeyEvent.KEYCODE_W to 17,
            KeyEvent.KEYCODE_E to 18,
            KeyEvent.KEYCODE_R to 19,
            KeyEvent.KEYCODE_T to 20,
            KeyEvent.KEYCODE_Y to 21,
            KeyEvent.KEYCODE_U to 22,
            KeyEvent.KEYCODE_I to 23,
            KeyEvent.KEYCODE_O to 24,
            KeyEvent.KEYCODE_P to 25,
            KeyEvent.KEYCODE_LEFT_BRACKET to 26,
            KeyEvent.KEYCODE_RIGHT_BRACKET to 27,
            KeyEvent.KEYCODE_ENTER to 28,
            KeyEvent.KEYCODE_CTRL_LEFT to 29,
            KeyEvent.KEYCODE_A to 30,
            KeyEvent.KEYCODE_S to 31,
            KeyEvent.KEYCODE_D to 32,
            KeyEvent.KEYCODE_F to 33,
            KeyEvent.KEYCODE_G to 34,
            KeyEvent.KEYCODE_H to 35,
            KeyEvent.KEYCODE_J to 36,
            KeyEvent.KEYCODE_K to 37,
            KeyEvent.KEYCODE_L to 38,
            KeyEvent.KEYCODE_SEMICOLON to 39,
            KeyEvent.KEYCODE_APOSTROPHE to 40,
            KeyEvent.KEYCODE_GRAVE to 41,
            KeyEvent.KEYCODE_SHIFT_LEFT to 42,
            KeyEvent.KEYCODE_BACKSLASH to 43,
            KeyEvent.KEYCODE_Z to 44,
            KeyEvent.KEYCODE_X to 45,
            KeyEvent.KEYCODE_C to 46,
            KeyEvent.KEYCODE_V to 47,
            KeyEvent.KEYCODE_B to 48,
            KeyEvent.KEYCODE_N to 49,
            KeyEvent.KEYCODE_M to 50,
            KeyEvent.KEYCODE_COMMA to 51,
            KeyEvent.KEYCODE_PERIOD to 52,
            KeyEvent.KEYCODE_SLASH to 53,
            KeyEvent.KEYCODE_SHIFT_RIGHT to 54,
            KeyEvent.KEYCODE_NUMPAD_MULTIPLY to 55,
            KeyEvent.KEYCODE_ALT_LEFT to 56,
            KeyEvent.KEYCODE_SPACE to 57,
            KeyEvent.KEYCODE_CAPS_LOCK to 58,
            KeyEvent.KEYCODE_F1 to 59,
            KeyEvent.KEYCODE_F2 to 60,
            KeyEvent.KEYCODE_F3 to 61,
            KeyEvent.KEYCODE_F4 to 62,
            KeyEvent.KEYCODE_F5 to 63,
            KeyEvent.KEYCODE_F6 to 64,
            KeyEvent.KEYCODE_F7 to 65,
            KeyEvent.KEYCODE_F8 to 66,
            KeyEvent.KEYCODE_F9 to 67,
            KeyEvent.KEYCODE_F10 to 68,
            KeyEvent.KEYCODE_NUM_LOCK to 69,
            KeyEvent.KEYCODE_SCROLL_LOCK to 70,
            KeyEvent.KEYCODE_NUMPAD_7 to 71,
            KeyEvent.KEYCODE_NUMPAD_8 to 72,
            KeyEvent.KEYCODE_NUMPAD_9 to 73,
            KeyEvent.KEYCODE_NUMPAD_SUBTRACT to 74,
            KeyEvent.KEYCODE_NUMPAD_4 to 75,
            KeyEvent.KEYCODE_NUMPAD_5 to 76,
            KeyEvent.KEYCODE_NUMPAD_6 to 77,
            KeyEvent.KEYCODE_NUMPAD_ADD to 78,
            KeyEvent.KEYCODE_NUMPAD_1 to 79,
            KeyEvent.KEYCODE_NUMPAD_2 to 80,
            KeyEvent.KEYCODE_NUMPAD_3 to 81,
            KeyEvent.KEYCODE_NUMPAD_0 to 82,
            KeyEvent.KEYCODE_NUMPAD_DOT to 83,
            KeyEvent.KEYCODE_F11 to 87,
            KeyEvent.KEYCODE_F12 to 88,
            KeyEvent.KEYCODE_NUMPAD_ENTER to 96,
            KeyEvent.KEYCODE_CTRL_RIGHT to 97,
            KeyEvent.KEYCODE_NUMPAD_DIVIDE to 98,
            KeyEvent.KEYCODE_SYSRQ to 99,
            KeyEvent.KEYCODE_ALT_RIGHT to 100,
            KeyEvent.KEYCODE_MOVE_HOME to 102,
            KeyEvent.KEYCODE_DPAD_UP to 103,
            KeyEvent.KEYCODE_PAGE_UP to 104,
            KeyEvent.KEYCODE_DPAD_LEFT to 105,
            KeyEvent.KEYCODE_DPAD_RIGHT to 106,
            KeyEvent.KEYCODE_MOVE_END to 107,
            KeyEvent.KEYCODE_DPAD_DOWN to 108,
            KeyEvent.KEYCODE_PAGE_DOWN to 109,
            KeyEvent.KEYCODE_INSERT to 110,
            KeyEvent.KEYCODE_FORWARD_DEL to 111,
            KeyEvent.KEYCODE_NUMPAD_EQUALS to 117,
            KeyEvent.KEYCODE_BREAK to 119,
            KeyEvent.KEYCODE_NUMPAD_COMMA to 121,
            KeyEvent.KEYCODE_META_LEFT to 125,
            KeyEvent.KEYCODE_META_RIGHT to 126,
            KeyEvent.KEYCODE_MENU to 139,
        )

    fun androidKeyToEvdev(keyCode: Int): Int = KEY_TO_EVDEV[keyCode] ?: 0

    fun isSystemPassThroughKey(keyCode: Int): Boolean = keyCode in SYSTEM_PASSTHROUGH_KEYS

    fun androidMetaStateToXkbMods(metaState: Int): Int {
        var mods = 0
        if ((metaState and KeyEvent.META_SHIFT_ON) != 0) mods = mods or CaracalProto.INPUT_KEY_MOD_SHIFT
        if ((metaState and KeyEvent.META_CAPS_LOCK_ON) != 0) mods = mods or CaracalProto.INPUT_KEY_MOD_LOCK
        if ((metaState and KeyEvent.META_CTRL_ON) != 0) mods = mods or CaracalProto.INPUT_KEY_MOD_CTRL
        if ((metaState and KeyEvent.META_ALT_ON) != 0) mods = mods or CaracalProto.INPUT_KEY_MOD_ALT
        if ((metaState and KeyEvent.META_NUM_LOCK_ON) != 0) mods = mods or CaracalProto.INPUT_KEY_MOD_NUM
        if ((metaState and KeyEvent.META_META_ON) != 0) mods = mods or CaracalProto.INPUT_KEY_MOD_SUPER
        return mods
    }

    fun encodeScrollAxes(vScroll: Float, hScroll: Float): EncodedScroll? {
        if (vScroll == 0f && hScroll == 0f) return null
        val vx = (hScroll * SCROLL_FIXED_SCALE).roundToInt()
        val vy = (-vScroll * SCROLL_FIXED_SCALE).roundToInt()
        val dx = discreteStep(hScroll)
        val dy = discreteStep(-vScroll)
        return EncodedScroll(vx, vy, dx, dy)
    }

    fun encodeStylusPressure(pressure: Float): Int = StylusEventSupport.encodePressure(pressure)

    fun encodeStylusTilt(tiltRad: Float, orientationRad: Float): Int =
        StylusEventSupport.encodeTilt(tiltRad, orientationRad)

    fun scaleToSurface(
        x: Float,
        y: Float,
        viewW: Int,
        viewH: Int,
        surfW: Int,
        surfH: Int,
    ): Pair<Int, Int> {
        val targetW = if (surfW > 0) surfW else viewW
        val targetH = if (surfH > 0) surfH else viewH
        val sx =
            if (viewW > 0 && targetW > 0) {
                (x * targetW.toFloat() / viewW.toFloat()).roundToInt().coerceIn(0, targetW - 1)
            } else {
                x.roundToInt().coerceAtLeast(0)
            }
        val sy =
            if (viewH > 0 && targetH > 0) {
                (y * targetH.toFloat() / viewH.toFloat()).roundToInt().coerceIn(0, targetH - 1)
            } else {
                y.roundToInt().coerceAtLeast(0)
            }
        return sx to sy
    }

    @Suppress("LongParameterList")
    fun scaleToContainSurface(
        x: Float,
        y: Float,
        viewW: Int,
        viewH: Int,
        contentW: Int,
        contentH: Int,
        logicalW: Int,
        logicalH: Int,
    ): Pair<Int, Int> {
        if (minOf(viewW, viewH, contentW, contentH) <= 0) {
            return scaleToSurface(x, y, viewW, viewH, logicalW, logicalH)
        }
        val lhs = contentW.toLong() * viewH.toLong()
        val rhs = viewW.toLong() * contentH.toLong()
        val fitW: Int
        val fitH: Int
        if (lhs >= rhs) {
            fitW = viewW
            fitH = ((viewW.toLong() * contentH.toLong()) / contentW.toLong()).toInt().coerceIn(1, viewH)
        } else {
            fitW = ((viewH.toLong() * contentW.toLong()) / contentH.toLong()).toInt().coerceIn(1, viewW)
            fitH = viewH
        }
        val offX = (viewW - fitW) / 2
        val offY = (viewH - fitH) / 2
        val relX = (x - offX.toFloat()).coerceIn(0f, fitW.toFloat())
        val relY = (y - offY.toFloat()).coerceIn(0f, fitH.toFloat())
        val targetW = if (logicalW > 0) logicalW else contentW
        val targetH = if (logicalH > 0) logicalH else contentH
        val sx = (relX * targetW.toFloat() / fitW.toFloat()).roundToInt().coerceIn(0, targetW - 1)
        val sy = (relY * targetH.toFloat() / fitH.toFloat()).roundToInt().coerceIn(0, targetH - 1)
        return sx to sy
    }

    fun dispatchKeyEvent(event: KeyEvent, pressed: Boolean): Boolean {
        val evdev = androidKeyToEvdev(event.keyCode)
        if (evdev == 0) return false
        if (!(pressed && event.repeatCount > 0)) {
            val mods = androidMetaStateToXkbMods(event.metaState)
            CaracalHostNative.nativeSendInput(
                CaracalWindowActivity.INPUT_KEY,
                evdev,
                if (pressed) 1 else 0,
                0,
                CaracalProto.INPUT_KEY_HAS_MODS,
                mods,
                0,
            )
        }
        return true
    }

    fun isMouseEvent(event: MotionEvent): Boolean {
        val tool = if (event.pointerCount > 0) event.getToolType(0) else MotionEvent.TOOL_TYPE_UNKNOWN
        return tool == MotionEvent.TOOL_TYPE_MOUSE ||
            event.isFromSource(InputDevice.SOURCE_MOUSE) ||
            event.isFromSource(InputDevice.SOURCE_MOUSE_RELATIVE)
    }

    private fun discreteStep(value: Float): Int =
        when {
            value == 0f -> 0
            value.roundToInt() != 0 -> value.roundToInt()
            value > 0f -> 1
            else -> -1
        }
}

internal class CaracalInputDispatcher(
    private val windowToken: Long,
    private val viewSizeProvider: () -> Pair<Int, Int>,
) : CaracalSurfaceView.InputListener {
    private var surfaceWidth: Int = 0
    private var surfaceHeight: Int = 0
    private var contentScaleFixed16: Int = DisplayScalePolicy.SCALE_1X_FIXED16
    private val mouseButtons = MouseButtonTracker()
    @Volatile
    var rightClickArmed: Boolean = false
        private set

    private var activeTouchButton: Int = MouseButtonTracker.BTN_LEFT
    var onRightClickStateChanged: ((Boolean) -> Unit)? = null

    fun setSurfaceSize(
        width: Int,
        height: Int,
        contentScale: Int = 1,
        scaleFixed16: Int = DisplayScalePolicy.scaleFixed16(contentScale),
    ) {
        surfaceWidth = width
        surfaceHeight = height
        contentScaleFixed16 = scaleFixed16.coerceAtLeast(DisplayScalePolicy.SCALE_1X_FIXED16)
    }

    fun toggleRightClickArmed(): Boolean {
        val next = !rightClickArmed
        rightClickArmed = next
        onRightClickStateChanged?.invoke(next)
        return next
    }

    fun activateWindow() {
        if (windowToken != 0L) {
            CaracalHostNative.nativeSendActivate(windowToken)
        }
    }

    fun releaseHeldMouseButtons() {
        for (change in mouseButtons.releaseAll()) {
            CaracalHostNative.nativeSendInput(
                CaracalWindowActivity.INPUT_PTR_BUTTON,
                change.evdevButton,
                0,
                0,
                0,
                0,
                0,
            )
        }
    }

    fun forwardKeyMultiple(event: KeyEvent): Boolean {
        val chars = event.characters
        if (chars.isNullOrEmpty()) return false
        CaracalHostNative.nativeSendImeCommit(chars)
        return true
    }

    override fun onSurfaceKeyEvent(event: KeyEvent): Boolean {
        if (InputEventMapper.isSystemPassThroughKey(event.keyCode)) return false
        return when (event.action) {
            KeyEvent.ACTION_DOWN -> InputEventMapper.dispatchKeyEvent(event, pressed = true)
            KeyEvent.ACTION_UP -> InputEventMapper.dispatchKeyEvent(event, pressed = false)
            KeyEvent.ACTION_MULTIPLE -> forwardKeyMultiple(event)
            else -> false
        }
    }

    override fun onSurfaceTouchEvent(event: MotionEvent): Boolean =
        when {
            StylusEventSupport.isStylusEvent(event) -> stylusDispatcher.handle(event)
            InputEventMapper.isMouseEvent(event) -> handleMouseEvent(event)
            else -> handleTouchEvent(event)
        }

    override fun onSurfaceGenericMotionEvent(event: MotionEvent): Boolean {
        if (StylusEventSupport.isStylusEvent(event)) {
            return stylusDispatcher.handle(event)
        }
        val (sx, sy) =
            mapPointerCoords(
                event,
                PointerViewport.of(viewSizeProvider(), surfaceWidth, surfaceHeight, contentScaleFixed16),
                windowToken,
            )
        return when (event.actionMasked) {
            MotionEvent.ACTION_HOVER_ENTER,
            MotionEvent.ACTION_HOVER_MOVE,
            MotionEvent.ACTION_BUTTON_PRESS,
            MotionEvent.ACTION_BUTTON_RELEASE -> {
                activateWindow()
                CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_PTR_MOTION, 0, sx, sy, 0, 0, 0)
                syncMouseButtonsFor(mouseButtons, event.buttonState)
                true
            }
            MotionEvent.ACTION_HOVER_EXIT -> {
                CaracalHostNative.nativeSendInput(CaracalProto.INPUT_PTR_LEAVE, 0, 0, 0, 0, 0, 0)
                true
            }
            MotionEvent.ACTION_SCROLL -> {
                CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_PTR_MOTION, 0, sx, sy, 0, 0, 0)
                val encoded =
                    InputEventMapper.encodeScrollAxes(
                        event.getAxisValue(MotionEvent.AXIS_VSCROLL),
                        event.getAxisValue(MotionEvent.AXIS_HSCROLL),
                    )
                if (encoded != null) {
                    CaracalHostNative.nativeSendInput(
                        CaracalWindowActivity.INPUT_PTR_AXIS,
                        0,
                        encoded.valueXFixed256,
                        encoded.valueYFixed256,
                        CaracalProto.INPUT_AXIS_FIXED256,
                        encoded.discreteX,
                        encoded.discreteY,
                    )
                }
                true
            }
            else -> false
        }
    }

    override fun onSurfaceCapturedPointerEvent(event: MotionEvent): Boolean =
        RelativePointerInput.dispatch(event, mouseButtons) { releaseHeldMouseButtons() }

    private val stylusDispatcher =
        StylusEventDispatcher(
            activateWindow = ::activateWindow,
            coordsProvider = { event ->
                mapPointerCoords(
                    event,
                    PointerViewport.of(viewSizeProvider(), surfaceWidth, surfaceHeight, contentScaleFixed16),
                    windowToken,
                )
            },
        )

    private fun handleMouseEvent(event: MotionEvent): Boolean {
        val (sx, sy) =
            mapPointerCoords(
                event,
                PointerViewport.of(viewSizeProvider(), surfaceWidth, surfaceHeight, contentScaleFixed16),
                windowToken,
            )
        return when (event.actionMasked) {
            MotionEvent.ACTION_DOWN,
            MotionEvent.ACTION_BUTTON_PRESS -> {
                activateWindow()
                CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_PTR_MOTION, 0, sx, sy, 0, 0, 0)
                syncMouseButtonsFor(mouseButtons, event.buttonState)
                true
            }
            MotionEvent.ACTION_MOVE,
            MotionEvent.ACTION_UP,
            MotionEvent.ACTION_BUTTON_RELEASE -> {
                CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_PTR_MOTION, 0, sx, sy, 0, 0, 0)
                syncMouseButtonsFor(mouseButtons, event.buttonState)
                true
            }
            MotionEvent.ACTION_CANCEL -> {
                releaseHeldMouseButtons()
                true
            }
            else -> false
        }
    }

    private fun handleTouchEvent(event: MotionEvent): Boolean {
        val (sx, sy) =
            mapPointerCoords(
                event,
                PointerViewport.of(viewSizeProvider(), surfaceWidth, surfaceHeight, contentScaleFixed16),
                windowToken,
            )
        val isTouch = (event.source and InputDevice.SOURCE_TOUCHSCREEN) != 0
        val tapFlag = if (isTouch) CaracalProto.INPUT_BTN_TAP else 0
        return when (event.actionMasked) {
            MotionEvent.ACTION_DOWN,
            MotionEvent.ACTION_POINTER_DOWN -> {
                activateWindow()
                activeTouchButton =
                    if (rightClickArmed) MouseButtonTracker.BTN_RIGHT else MouseButtonTracker.BTN_LEFT
                CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_PTR_MOTION, 0, sx, sy, 0, 0, 0)
                CaracalHostNative.nativeSendInput(
                    CaracalWindowActivity.INPUT_PTR_BUTTON,
                    activeTouchButton,
                    1,
                    0,
                    tapFlag,
                    0,
                    0,
                )
                true
            }
            MotionEvent.ACTION_MOVE -> {
                CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_PTR_MOTION, 0, sx, sy, 0, 0, 0)
                true
            }
            MotionEvent.ACTION_UP,
            MotionEvent.ACTION_POINTER_UP,
            MotionEvent.ACTION_CANCEL -> {
                CaracalHostNative.nativeSendInput(CaracalWindowActivity.INPUT_PTR_MOTION, 0, sx, sy, 0, 0, 0)
                CaracalHostNative.nativeSendInput(
                    CaracalWindowActivity.INPUT_PTR_BUTTON,
                    activeTouchButton,
                    0,
                    0,
                    tapFlag,
                    0,
                    0,
                )
                if (activeTouchButton == MouseButtonTracker.BTN_RIGHT) {
                    activeTouchButton = MouseButtonTracker.BTN_LEFT
                    rightClickArmed = false
                    onRightClickStateChanged?.invoke(false)
                }
                true
            }
            else -> false
        }
    }
}

internal object RelativePointerInput {
    private const val REL_PTR_FIXED_SCALE = 256f
    private const val MAX_REL_FIXED_DELTA = 32767 * 256

    fun encodeDelta(dx: Float, dy: Float): Pair<Int, Int> {
        val fx =
            if (dx.isFinite()) {
                (dx * REL_PTR_FIXED_SCALE).roundToInt().coerceIn(-MAX_REL_FIXED_DELTA, MAX_REL_FIXED_DELTA)
            } else {
                0
            }
        val fy =
            if (dy.isFinite()) {
                (dy * REL_PTR_FIXED_SCALE).roundToInt().coerceIn(-MAX_REL_FIXED_DELTA, MAX_REL_FIXED_DELTA)
            } else {
                0
            }
        return fx to fy
    }

    fun dispatch(
        event: MotionEvent,
        mouseButtons: MouseButtonTracker,
        onCancel: () -> Unit,
    ): Boolean =
        when (event.actionMasked) {
            MotionEvent.ACTION_MOVE -> {
                val (fx, fy) = encodeDelta(event.x, event.y)
                if (fx != 0 || fy != 0) {
                    CaracalHostNative.nativeSendInput(CaracalProto.INPUT_PTR_REL_MOTION, 0, fx, fy, 0, 0, 0)
                }
                true
            }
            MotionEvent.ACTION_DOWN,
            MotionEvent.ACTION_UP,
            MotionEvent.ACTION_BUTTON_PRESS,
            MotionEvent.ACTION_BUTTON_RELEASE -> {
                syncMouseButtonsFor(mouseButtons, event.buttonState)
                true
            }
            MotionEvent.ACTION_SCROLL -> {
                val encoded =
                    InputEventMapper.encodeScrollAxes(
                        event.getAxisValue(MotionEvent.AXIS_VSCROLL),
                        event.getAxisValue(MotionEvent.AXIS_HSCROLL),
                    )
                if (encoded != null) {
                    CaracalHostNative.nativeSendInput(
                        CaracalWindowActivity.INPUT_PTR_AXIS,
                        0,
                        encoded.valueXFixed256,
                        encoded.valueYFixed256,
                        CaracalProto.INPUT_AXIS_FIXED256,
                        encoded.discreteX,
                        encoded.discreteY,
                    )
                }
                true
            }
            MotionEvent.ACTION_CANCEL -> {
                onCancel()
                true
            }
            else -> false
        }
}

private fun syncMouseButtonsFor(mouseButtons: MouseButtonTracker, buttonState: Int) {
    for (change in mouseButtons.update(buttonState)) {
        CaracalHostNative.nativeSendInput(
            CaracalWindowActivity.INPUT_PTR_BUTTON,
            change.evdevButton,
            if (change.pressed) 1 else 0,
            0,
            0,
            0,
            0,
        )
    }
}

private data class PointerViewport(
    val viewW: Int,
    val viewH: Int,
    val surfW: Int,
    val surfH: Int,
    val contentScaleFixed16: Int,
) {
    companion object {
        fun of(
            viewSize: Pair<Int, Int>,
            surfW: Int,
            surfH: Int,
            contentScaleFixed16: Int,
        ): PointerViewport =
            PointerViewport(viewSize.first, viewSize.second, surfW, surfH, contentScaleFixed16)
    }
}

private fun mapPointerCoords(
    event: MotionEvent,
    viewport: PointerViewport,
    windowToken: Long,
): Pair<Int, Int> {
    val packed =
        if (windowToken != 0L) {
            try {
                CaracalHostNative.nativeGetWindowContentSize(windowToken)
            } catch (_: UnsatisfiedLinkError) {
                0L
            }
        } else {
            0L
        }
    val contentW = (packed ushr CONTENT_SIZE_SHIFT).toInt()
    val contentH = (packed and CONTENT_SIZE_MASK).toInt()
    return if (contentW > 0 && contentH > 0) {
        val targetLogicalW =
            DisplayScalePolicy.logicalDimensionFixed16(contentW, viewport.contentScaleFixed16)
        val targetLogicalH =
            DisplayScalePolicy.logicalDimensionFixed16(contentH, viewport.contentScaleFixed16)
        InputEventMapper.scaleToContainSurface(
            event.x,
            event.y,
            viewport.viewW,
            viewport.viewH,
            contentW,
            contentH,
            targetLogicalW,
            targetLogicalH,
        )
    } else {
        InputEventMapper.scaleToSurface(
            event.x,
            event.y,
            viewport.viewW,
            viewport.viewH,
            viewport.surfW,
            viewport.surfH,
        )
    }
}

private const val CONTENT_SIZE_SHIFT = 32
private const val CONTENT_SIZE_MASK = 0xFFFF_FFFFL
private const val BTN_STYLUS = 0x14b
private const val BTN_STYLUS2 = 0x14c

internal object StylusEventSupport {
    private const val MAX_PRESSURE = 65_535f
    private const val TILT_SCALE = 100.0
    private const val TILT_SHIFT = 16
    private const val TILT_MASK = 0xFFFF

    fun isStylusEvent(event: MotionEvent): Boolean {
        if (event.pointerCount <= 0) return false
        val tool = event.getToolType(0)
        return tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER
    }

    fun encodePressure(pressure: Float): Int = (pressure.coerceIn(0f, 1f) * MAX_PRESSURE).roundToInt()

    fun encodeTilt(tiltRad: Float, orientationRad: Float): Int {
        val tiltDeg = Math.toDegrees(tiltRad.toDouble())
        val tx =
            (-sin(orientationRad.toDouble()) * tiltDeg * TILT_SCALE)
                .roundToInt()
                .coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
        val ty =
            (cos(orientationRad.toDouble()) * tiltDeg * TILT_SCALE)
                .roundToInt()
                .coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
        return (tx shl TILT_SHIFT) or (ty and TILT_MASK)
    }
}

private class StylusEventDispatcher(
    private val activateWindow: () -> Unit,
    private val coordsProvider: (MotionEvent) -> Pair<Int, Int>,
) {
    private var buttonsMask = 0

    fun handle(event: MotionEvent): Boolean {
        val (sx, sy) = coordsProvider(event)
        val toolType =
            if (event.getToolType(0) == MotionEvent.TOOL_TYPE_ERASER) {
                CaracalProto.TABLET_TOOL_ERASER
            } else {
                CaracalProto.TABLET_TOOL_PEN
            }
        val pressure = StylusEventSupport.encodePressure(event.pressure)
        val tilt =
            StylusEventSupport.encodeTilt(
                event.getAxisValue(MotionEvent.AXIS_TILT),
                event.getAxisValue(MotionEvent.AXIS_ORIENTATION),
            )
        return when (event.actionMasked) {
            MotionEvent.ACTION_HOVER_ENTER -> sendProximity(true, toolType, sx, sy)
            MotionEvent.ACTION_HOVER_EXIT -> sendProximity(false, toolType, 0, 0)
            MotionEvent.ACTION_DOWN ->
                sendContact(
                    CaracalProto.INPUT_TABLET_DOWN,
                    toolType,
                    sx,
                    sy,
                    pressure,
                    tilt,
                    event.buttonState,
                )
            MotionEvent.ACTION_UP,
            MotionEvent.ACTION_CANCEL -> sendContact(CaracalProto.INPUT_TABLET_UP, toolType, sx, sy, 0, 0, 0)
            MotionEvent.ACTION_MOVE,
            MotionEvent.ACTION_HOVER_MOVE ->
                sendContact(
                    CaracalProto.INPUT_TABLET_MOTION,
                    toolType,
                    sx,
                    sy,
                    pressure,
                    tilt,
                    event.buttonState,
                )
            else -> false
        }
    }

    private fun sendProximity(entering: Boolean, toolType: Int, x: Int, y: Int): Boolean {
        if (entering) activateWindow()
        val kind =
            if (entering) CaracalProto.INPUT_TABLET_PROXIMITY_IN else CaracalProto.INPUT_TABLET_PROXIMITY_OUT
        CaracalHostNative.nativeSendInput(kind, toolType, x, y, 0, 0, 0)
        return true
    }

    @Suppress("LongParameterList")
    private fun sendContact(
        kind: Int,
        toolType: Int,
        x: Int,
        y: Int,
        pressure: Int,
        tilt: Int,
        buttonState: Int,
    ): Boolean {
        if (kind == CaracalProto.INPUT_TABLET_DOWN) activateWindow()
        CaracalHostNative.nativeSendInput(kind, toolType, x, y, 0, pressure, tilt)
        syncButtons(buttonState)
        return true
    }

    private fun syncButtons(buttonState: Int) {
        val mappings =
            listOf(
                MotionEvent.BUTTON_STYLUS_PRIMARY to BTN_STYLUS,
                MotionEvent.BUTTON_STYLUS_SECONDARY to BTN_STYLUS2,
            )
        for ((androidBtn, evdevBtn) in mappings) {
            val was = (buttonsMask and androidBtn) != 0
            val now = (buttonState and androidBtn) != 0
            if (was != now) {
                CaracalHostNative.nativeSendInput(
                    CaracalProto.INPUT_TABLET_BUTTON,
                    evdevBtn,
                    0,
                    0,
                    if (now) 1 else 0,
                    0,
                    0,
                )
            }
        }
        buttonsMask =
            buttonState and (MotionEvent.BUTTON_STYLUS_PRIMARY or MotionEvent.BUTTON_STYLUS_SECONDARY)
    }
}
