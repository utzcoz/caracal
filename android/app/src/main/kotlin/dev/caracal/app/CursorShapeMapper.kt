package dev.caracal.app

import android.view.PointerIcon

/**
 * Maps Wayland `wp_cursor_shape_device_v1::Shape` enum values (1..=36) to Android [PointerIcon] system cursor
 * types.
 */
internal object CursorShapeMapper {
    private val SHAPE_TO_TYPE: Map<Int, Int> =
        mapOf(
            1 to PointerIcon.TYPE_ARROW, // default
            2 to PointerIcon.TYPE_CONTEXT_MENU, // context_menu
            3 to PointerIcon.TYPE_HELP, // help
            4 to PointerIcon.TYPE_HAND, // pointer
            5 to PointerIcon.TYPE_WAIT, // progress
            6 to PointerIcon.TYPE_WAIT, // wait
            7 to PointerIcon.TYPE_CELL, // cell
            8 to PointerIcon.TYPE_CROSSHAIR, // crosshair
            9 to PointerIcon.TYPE_TEXT, // text
            10 to PointerIcon.TYPE_VERTICAL_TEXT, // vertical_text
            11 to PointerIcon.TYPE_ALIAS, // alias
            12 to PointerIcon.TYPE_COPY, // copy
            13 to PointerIcon.TYPE_ALL_SCROLL, // move
            14 to PointerIcon.TYPE_NO_DROP, // no_drop
            15 to PointerIcon.TYPE_NO_DROP, // not_allowed
            16 to PointerIcon.TYPE_GRAB, // grab
            17 to PointerIcon.TYPE_GRABBING, // grabbing
            18 to PointerIcon.TYPE_HORIZONTAL_DOUBLE_ARROW, // e_resize
            19 to PointerIcon.TYPE_VERTICAL_DOUBLE_ARROW, // n_resize
            20 to PointerIcon.TYPE_TOP_RIGHT_DIAGONAL_DOUBLE_ARROW, // ne_resize
            21 to PointerIcon.TYPE_TOP_LEFT_DIAGONAL_DOUBLE_ARROW, // nw_resize
            22 to PointerIcon.TYPE_VERTICAL_DOUBLE_ARROW, // s_resize
            23 to PointerIcon.TYPE_TOP_LEFT_DIAGONAL_DOUBLE_ARROW, // se_resize
            24 to PointerIcon.TYPE_TOP_RIGHT_DIAGONAL_DOUBLE_ARROW, // sw_resize
            25 to PointerIcon.TYPE_HORIZONTAL_DOUBLE_ARROW, // w_resize
            26 to PointerIcon.TYPE_HORIZONTAL_DOUBLE_ARROW, // ew_resize
            27 to PointerIcon.TYPE_VERTICAL_DOUBLE_ARROW, // ns_resize
            28 to PointerIcon.TYPE_TOP_RIGHT_DIAGONAL_DOUBLE_ARROW, // nesw_resize
            29 to PointerIcon.TYPE_TOP_LEFT_DIAGONAL_DOUBLE_ARROW, // nwse_resize
            30 to PointerIcon.TYPE_HORIZONTAL_DOUBLE_ARROW, // col_resize
            31 to PointerIcon.TYPE_VERTICAL_DOUBLE_ARROW, // row_resize
            32 to PointerIcon.TYPE_ALL_SCROLL, // all_scroll
            33 to PointerIcon.TYPE_ZOOM_IN, // zoom_in
            34 to PointerIcon.TYPE_ZOOM_OUT, // zoom_out
            35 to PointerIcon.TYPE_ALIAS, // dnd_ask
            36 to PointerIcon.TYPE_ALL_SCROLL, // all_resize
        )

    fun toAndroidPointerType(waylandShape: Int): Int = SHAPE_TO_TYPE[waylandShape] ?: PointerIcon.TYPE_ARROW
}
