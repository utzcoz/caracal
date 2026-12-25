package dev.caracal.app

import android.app.Service
import android.content.Intent
import android.os.Binder
import android.os.IBinder
import android.os.Parcel
import android.os.Process

abstract class CaracalSlotService(
    private val slotId: Int,
) : Service() {
    private val binder =
        object : Binder() {
            override fun onTransact(code: Int, data: Parcel, reply: Parcel?, flags: Int): Boolean =
                when (code) {
                    TRANSACT_GET_PID -> {
                        data.enforceInterface(INTERFACE_DESCRIPTOR)
                        reply?.writeNoException()
                        reply?.writeInt(Process.myPid())
                        true
                    }
                    TRANSACT_GET_SLOT_ID -> {
                        data.enforceInterface(INTERFACE_DESCRIPTOR)
                        reply?.writeNoException()
                        reply?.writeInt(slotId)
                        true
                    }
                    else -> super.onTransact(code, data, reply, flags)
                }
        }

    override fun onBind(intent: Intent?): IBinder = binder

    companion object {
        const val INTERFACE_DESCRIPTOR = "dev.caracal.app.ICaracalSlotService"
        const val TRANSACT_GET_PID = 1
        const val TRANSACT_GET_SLOT_ID = 2
    }
}

private const val SLOT_INDEX_3 = 3
private const val SLOT_INDEX_4 = 4
private const val SLOT_INDEX_5 = 5
private const val SLOT_INDEX_6 = 6
private const val SLOT_INDEX_7 = 7
private const val SLOT_INDEX_8 = 8
private const val SLOT_INDEX_9 = 9
private const val SLOT_INDEX_10 = 10
private const val SLOT_INDEX_11 = 11
private const val SLOT_INDEX_12 = 12
private const val SLOT_INDEX_13 = 13
private const val SLOT_INDEX_14 = 14
private const val SLOT_INDEX_15 = 15

class CaracalSlot0Service : CaracalSlotService(0)

class CaracalSlot1Service : CaracalSlotService(1)

class CaracalSlot2Service : CaracalSlotService(2)

class CaracalSlot3Service : CaracalSlotService(SLOT_INDEX_3)

class CaracalSlot4Service : CaracalSlotService(SLOT_INDEX_4)

class CaracalSlot5Service : CaracalSlotService(SLOT_INDEX_5)

class CaracalSlot6Service : CaracalSlotService(SLOT_INDEX_6)

class CaracalSlot7Service : CaracalSlotService(SLOT_INDEX_7)

class CaracalSlot8Service : CaracalSlotService(SLOT_INDEX_8)

class CaracalSlot9Service : CaracalSlotService(SLOT_INDEX_9)

class CaracalSlot10Service : CaracalSlotService(SLOT_INDEX_10)

class CaracalSlot11Service : CaracalSlotService(SLOT_INDEX_11)

class CaracalSlot12Service : CaracalSlotService(SLOT_INDEX_12)

class CaracalSlot13Service : CaracalSlotService(SLOT_INDEX_13)

class CaracalSlot14Service : CaracalSlotService(SLOT_INDEX_14)

class CaracalSlot15Service : CaracalSlotService(SLOT_INDEX_15)
