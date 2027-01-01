package dev.caracal.app

import org.junit.Assert.assertEquals
import org.junit.Test

class UiUpdateCoalescerTest {
    @Test
    fun progressCoalescerCollapsesRapidUpdatesToLatestValue() {
        val scheduled = ArrayList<Runnable>()
        val immediate = ArrayList<Runnable>()
        val delivered = ArrayList<Int>()
        val coalescer =
            UiProgressCoalescer<Int>(
                intervalMs = 80L,
                schedule = { _, task -> scheduled.add(task) },
                postImmediate = { task -> immediate.add(task) },
                deliver = { value -> delivered.add(value) },
            )

        for (i in 1..1000) {
            coalescer.submit(i)
        }
        assertEquals(1, scheduled.size)
        assertEquals(0, delivered.size)

        scheduled.removeAt(0).run()
        assertEquals(listOf(1000), delivered)

        coalescer.submit(1001)
        coalescer.submit(1002)
        coalescer.flushNow()
        assertEquals(1, immediate.size)
        immediate.removeAt(0).run()
        assertEquals(listOf(1000, 1002), delivered)
    }

    @Test
    fun logBatcherBoundsPendingLinesAndPreservesOrder() {
        val scheduled = ArrayList<Runnable>()
        val immediate = ArrayList<Runnable>()
        val batches = ArrayList<List<String>>()
        val batcher =
            UiLogBatcher(
                intervalMs = 80L,
                maxPending = 5,
                schedule = { _, task -> scheduled.add(task) },
                postImmediate = { task -> immediate.add(task) },
                deliver = { batch -> batches.add(batch) },
            )

        for (i in 1..500) {
            batcher.enqueue("line-$i")
        }
        assertEquals(1, scheduled.size)
        scheduled.removeAt(0).run()
        assertEquals(listOf(listOf("line-496", "line-497", "line-498", "line-499", "line-500")), batches)

        batcher.enqueue("final-a")
        batcher.enqueue("final-b")
        batcher.flushNow()
        assertEquals(1, immediate.size)
        immediate.removeAt(0).run()
        assertEquals(listOf("final-a", "final-b"), batches.last())
    }
}
