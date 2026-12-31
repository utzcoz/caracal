package dev.caracal.app

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import java.time.Instant

internal data class ProcessExitRecord(
    val processName: String,
    val reasonCode: Int,
    val reasonLabel: String,
    val status: Int,
    val timestampMs: Long,
    val description: String,
)

internal object ProcessExitDiagnostics {
    private const val DEFAULT_MAX_RECORDS = 15
    private const val SIGKILL_STATUS = 9
    private val ABNORMAL_REASONS =
        setOf(
            ApplicationExitInfo.REASON_CRASH,
            ApplicationExitInfo.REASON_CRASH_NATIVE,
            ApplicationExitInfo.REASON_ANR,
            ApplicationExitInfo.REASON_LOW_MEMORY,
            ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE,
            ApplicationExitInfo.REASON_SIGNALED,
        )

    fun queryRecentAbnormalExits(
        context: Context,
        maxRecords: Int = DEFAULT_MAX_RECORDS,
    ): List<ProcessExitRecord> = runCatching {
        val am = context.getSystemService(ActivityManager::class.java) ?: return emptyList()
        am.getHistoricalProcessExitReasons(context.packageName, 0, maxRecords)
            .filter { it.reason in ABNORMAL_REASONS }
            .map { info ->
                ProcessExitRecord(
                    processName = info.processName.orEmpty(),
                    reasonCode = info.reason,
                    reasonLabel = reasonLabel(info.reason),
                    status = info.status,
                    timestampMs = info.timestamp,
                    description = info.description.orEmpty(),
                )
            }
    }
        .getOrDefault(emptyList())

    fun reasonLabel(code: Int): String =
        when (code) {
            ApplicationExitInfo.REASON_CRASH -> "CRASH"
            ApplicationExitInfo.REASON_CRASH_NATIVE -> "CRASH_NATIVE"
            ApplicationExitInfo.REASON_ANR -> "ANR"
            ApplicationExitInfo.REASON_LOW_MEMORY -> "LOW_MEMORY"
            ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE -> "EXCESSIVE_RESOURCE_USAGE"
            ApplicationExitInfo.REASON_SIGNALED -> "SIGNALED"
            else -> "REASON_$code"
        }

    fun hasPhantomOrMemoryKills(records: List<ProcessExitRecord>): Boolean = records.any { rec ->
        rec.reasonCode == ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE ||
            rec.reasonCode == ApplicationExitInfo.REASON_LOW_MEMORY ||
            (rec.reasonCode == ApplicationExitInfo.REASON_SIGNALED && rec.status == SIGKILL_STATUS)
    }

    fun formatReport(records: List<ProcessExitRecord>): String =
        if (records.isEmpty()) {
            ""
        } else {
            records.joinToString("\n") { rec ->
                val ts = Instant.ofEpochMilli(rec.timestampMs)
                val desc = DiagnosticsBundleExporter.redactSensitiveText(rec.description)
                "$ts process=${rec.processName} reason=${rec.reasonLabel} status=${rec.status} $desc".trim()
            } + "\n"
        }
}
