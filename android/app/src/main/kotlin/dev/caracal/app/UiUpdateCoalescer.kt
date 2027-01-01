package dev.caracal.app

import android.os.Handler
import android.os.Looper
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

/**
 * Coalesces high-frequency background progress updates so the UI thread processes at most one update per
 * [intervalMs] window instead of queueing thousands of `runOnUiThread` runnables.
 */
internal class UiProgressCoalescer<T>(
    private val intervalMs: Long = DEFAULT_INTERVAL_MS,
    private val schedule: (Long, Runnable) -> Unit,
    private val postImmediate: (Runnable) -> Unit,
    private val deliver: (T) -> Unit,
) {
    private val latest = AtomicReference<T?>(null)
    private val scheduled = AtomicBoolean(false)
    private val flushRunnable = Runnable { drainScheduled() }

    fun submit(value: T) {
        latest.set(value)
        if (scheduled.compareAndSet(false, true)) {
            schedule(intervalMs, flushRunnable)
        }
    }

    fun flushNow() {
        scheduled.set(false)
        val pending = latest.getAndSet(null)
        if (pending != null) {
            postImmediate { deliver(pending) }
        }
    }

    private fun drainScheduled() {
        scheduled.set(false)
        val value = latest.getAndSet(null)
        if (value != null) {
            deliver(value)
        }
        if (latest.get() != null && scheduled.compareAndSet(false, true)) {
            schedule(intervalMs, flushRunnable)
        }
    }

    companion object {
        const val DEFAULT_INTERVAL_MS = 80L

        fun <T> forMainLooper(
            intervalMs: Long = DEFAULT_INTERVAL_MS,
            deliver: (T) -> Unit,
        ): UiProgressCoalescer<T> {
            val handler = Handler(Looper.getMainLooper())
            return UiProgressCoalescer(
                intervalMs = intervalMs,
                schedule = { delay, task -> handler.postDelayed(task, delay) },
                postImmediate = { task -> handler.post(task) },
                deliver = deliver,
            )
        }
    }
}

/**
 * Batches high-volume background log lines so the UI thread appends once per [intervalMs] window with bounded
 * memory ([maxPending]) to prevent main-looper starvation and ANRs during package installs.
 */
internal class UiLogBatcher(
    private val intervalMs: Long = DEFAULT_INTERVAL_MS,
    private val maxPending: Int = DEFAULT_MAX_PENDING,
    private val schedule: (Long, Runnable) -> Unit,
    private val postImmediate: (Runnable) -> Unit,
    private val deliver: (List<String>) -> Unit,
) {
    private val lock = Any()
    private val pending = ArrayDeque<String>()
    private val scheduled = AtomicBoolean(false)
    private val flushRunnable = Runnable { drainScheduled() }

    fun enqueue(line: String) {
        synchronized(lock) {
            while (pending.size >= maxPending) {
                pending.removeFirst()
            }
            pending.addLast(line)
        }
        if (scheduled.compareAndSet(false, true)) {
            schedule(intervalMs, flushRunnable)
        }
    }

    fun flushNow() {
        scheduled.set(false)
        val batch = drainPending()
        if (batch.isNotEmpty()) {
            postImmediate { deliver(batch) }
        }
    }

    private fun drainPending(): List<String> =
        synchronized(lock) {
            if (pending.isEmpty()) {
                emptyList()
            } else {
                val out = pending.toList()
                pending.clear()
                out
            }
        }

    private fun drainScheduled() {
        scheduled.set(false)
        val batch = drainPending()
        if (batch.isNotEmpty()) {
            deliver(batch)
        }
        val hasMore = synchronized(lock) { pending.isNotEmpty() }
        if (hasMore && scheduled.compareAndSet(false, true)) {
            schedule(intervalMs, flushRunnable)
        }
    }

    companion object {
        const val DEFAULT_INTERVAL_MS = 80L
        const val DEFAULT_MAX_PENDING = 200

        fun forMainLooper(
            intervalMs: Long = DEFAULT_INTERVAL_MS,
            maxPending: Int = DEFAULT_MAX_PENDING,
            deliver: (List<String>) -> Unit,
        ): UiLogBatcher {
            val handler = Handler(Looper.getMainLooper())
            return UiLogBatcher(
                intervalMs = intervalMs,
                maxPending = maxPending,
                schedule = { delay, task -> handler.postDelayed(task, delay) },
                postImmediate = { task -> handler.post(task) },
                deliver = deliver,
            )
        }

        fun appendBounded(target: MutableList<String>, lines: List<String>, maxLines: Int) {
            target.addAll(lines)
            val overflow = target.size - maxLines
            if (overflow > 0) {
                target.subList(0, overflow).clear()
            }
        }

        fun latestNonBlank(lines: List<String>): String? =
            lines.asReversed().firstOrNull { it.isNotBlank() }?.trim()
    }
}
