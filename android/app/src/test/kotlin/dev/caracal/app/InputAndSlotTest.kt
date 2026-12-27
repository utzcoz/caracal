package dev.caracal.app

import android.content.Context
import android.os.Parcel
import android.view.inputmethod.EditorInfo
import androidx.test.core.app.ApplicationProvider
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class InputAndSlotTest {
    @Test
    fun surfaceViewForwardsCjkPreeditCommitClearAndDeleteSurrounding() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val view = CaracalSurfaceView(context)
        val preedits = mutableListOf<Triple<String, Int, Int>>()
        val commits = mutableListOf<String>()
        val deletes = mutableListOf<Pair<Int, Int>>()

        view.imePreeditHandler = { text, begin, end -> preedits.add(Triple(text, begin, end)) }
        view.imeCommitHandler = { commits.add(it) }
        view.imeDeleteSurroundingHandler = { before, after -> deletes.add(before to after) }

        val ic = view.onCreateInputConnection(EditorInfo())
        ic.setComposingText("中文", 1)
        assertEquals(listOf(Triple("中文", 6, 6)), preedits)

        ic.setComposingText("中文", 0)
        assertEquals(Triple("中文", 0, 0), preedits.last())

        ic.commitText("你好", 1)
        assertEquals(listOf("你好"), commits)

        ic.setComposingText("拼", 1)
        ic.commitText("", 1)
        assertEquals(Triple("", 0, 0), preedits.last())

        ic.deleteSurroundingText(2, 1)
        assertEquals(listOf(2 to 1), deletes)
    }

    @Test
    fun slotManagerAllocatesFirstSlotAndSlotServiceHandlesLaunchLifecycle() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val manager = SlotManager(context)
        assertEquals(0, manager.allocateSlot())

        val service = CaracalSlot0Service()
        val binder = service.onBind(null)

        fun queryInt(code: Int): Int {
            val data = Parcel.obtain()
            val reply = Parcel.obtain()
            return try {
                data.writeInterfaceToken(CaracalSlotService.INTERFACE_DESCRIPTOR)
                binder.transact(code, data, reply, 0)
                reply.readException()
                reply.readInt()
            } finally {
                reply.recycle()
                data.recycle()
            }
        }

        assertEquals(0, queryInt(CaracalSlotService.TRANSACT_GET_SLOT_ID))
        assertEquals(0, queryInt(CaracalSlotService.TRANSACT_IS_RUNNING))

        val launchData = Parcel.obtain()
        val launchReply = Parcel.obtain()
        try {
            launchData.writeInterfaceToken(CaracalSlotService.INTERFACE_DESCRIPTOR)
            launchData.writeStringArray(arrayOf("/bin/sh", "-c", "sleep 2"))
            launchData.writeStringArray(arrayOf("CARACAL_SLOT_TEST"))
            launchData.writeStringArray(arrayOf("ok"))
            launchData.writeString(File(context.cacheDir, ".").absolutePath)
            launchData.writeString("slot_test")
            binder.transact(CaracalSlotService.TRANSACT_LAUNCH_PROCESS, launchData, launchReply, 0)
            launchReply.readException()
            assertEquals(1, launchReply.readInt())
        } finally {
            launchReply.recycle()
            launchData.recycle()
        }

        assertEquals(1, queryInt(CaracalSlotService.TRANSACT_IS_RUNNING))
        assertEquals(1, queryInt(CaracalSlotService.TRANSACT_STOP_PROCESS))
        assertEquals(0, queryInt(CaracalSlotService.TRANSACT_IS_RUNNING))
        assertFalse(manager.isSlotRunning(0))
        assertTrue(manager.getSlotCrashCount(0) == 0)
    }
}
