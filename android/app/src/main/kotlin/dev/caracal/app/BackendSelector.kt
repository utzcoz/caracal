package dev.caracal.app

import android.content.Context
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.api.RuntimeBackend
import dev.caracal.backend.avf.AvfBackend
import dev.caracal.backend.avf.AvfVmController
import dev.caracal.backend.root.RootNsBackend
import dev.caracal.backend.shizuku.ShizukuBackend
import dev.caracal.backend.tracebox.TraceboxBackend
import java.io.IOException

/**
 * Coordinates Caracal's four runtime backend tiers and experimental graphics preferences.
 *
 * Selection policy: if a caller requests a [preferred] tier and its probe reports `available == true`, that
 * backend is returned. Otherwise selection defaults to [BackendTier.TRACEBOX] (Tier 0), which is the safe,
 * unprivileged, always-available production backend on stock Android devices. Higher tiers are strictly
 * opt-in until explicitly preferred by the user.
 */
class BackendSelector(context: Context) {
    private val appContext = context.applicationContext ?: context
    private val traceboxBackend = TraceboxBackend(appContext)
    private val shizukuBackend = ShizukuBackend(appContext)
    private val avfBackend = AvfBackend(appContext, vmController = AvfVmController.create(appContext))
    private val rootNsBackend = RootNsBackend()

    private val backendsInOrder: List<RuntimeBackend> =
        listOf(traceboxBackend, shizukuBackend, avfBackend, rootNsBackend)

    fun probeAll(): List<BackendCapabilities> = backendsInOrder.map(::safeProbe)

    /**
     * Selects [preferred] when available; otherwise falls back to [BackendTier.TRACEBOX] as the safe Tier 0
     * default on stock Android devices.
     */
    fun selectBest(preferred: BackendTier? = null): RuntimeBackend {
        val candidate = preferred?.let { tier -> backendsInOrder.firstOrNull { it.tier == tier } }
        return if (candidate != null && safeProbe(candidate).available) {
            candidate
        } else {
            traceboxBackend
        }
    }

    private fun safeProbe(backend: RuntimeBackend): BackendCapabilities =
        try {
            backend.probeCapabilities()
        } catch (e: IOException) {
            failedProbe(backend.tier, "${e::class.java.simpleName}: ${e.message}")
        } catch (e: SecurityException) {
            failedProbe(backend.tier, "${e::class.java.simpleName}: ${e.message}")
        } catch (e: IllegalStateException) {
            failedProbe(backend.tier, "${e::class.java.simpleName}: ${e.message}")
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            failedProbe(backend.tier, "${e::class.java.simpleName}: ${e.message}")
        } catch (e: UnsatisfiedLinkError) {
            failedProbe(backend.tier, "${e::class.java.simpleName}: ${e.message}")
        }

    private fun failedProbe(tier: BackendTier, note: String): BackendCapabilities =
        BackendCapabilities(
            tier = tier,
            abi = UNKNOWN_ABI,
            pageSizeBytes = 0L,
            landlockAbi = 0,
            available = false,
            note = note,
        )

    companion object {
        const val PREFS_NAME = "caracal_prefs"
        const val KEY_EXPERIMENTAL_TURNIP = "experimental_turnip"
        private const val UNKNOWN_ABI = "unknown"

        fun isTurnipEnabled(context: Context): Boolean =
            context
                .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .getBoolean(KEY_EXPERIMENTAL_TURNIP, false)

        fun setTurnipEnabled(context: Context, enabled: Boolean) {
            context
                .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putBoolean(KEY_EXPERIMENTAL_TURNIP, enabled)
                .apply()
        }
    }
}
