package dev.caracal.app

import android.app.Activity
import dev.caracal.backend.tracebox.TraceboxBackend

/**
 * Runs all six core Caracal verification suites sequentially inside a single app session (designed both for automated
 * device checks via `scripts/run-showcase.sh` and for recording a complete end-to-end feature demo video). The live
 * Wayland compositor demo runs last so the rendered guest window stays open on screen.
 */
internal class FullShowcaseRunner(
    private val activity: Activity,
    private val backend: TraceboxBackend,
    private val log: (String) -> Unit,
    private val runPty: (String) -> Pair<Int, String>,
) {
    fun run(): Boolean {
        val context = activity.applicationContext
        log("=== Caracal Full Core Showcase START ===")

        log("[1/6] Guest Runtime, Debian 13, SysV IPC & PTY")
        val guestOk = SelfTestRunner(context, backend, log, runPty).run()

        log("[2/6] Isolated :gpu Vulkan/AHB & Process Slots")
        val gpuOk = GpuIsolationDemoRunner(context, backend, log).run()

        log("[3/6] Host Bridges (Documents, Late-Bind, V4L2, KeyStore, Catalog)")
        val bridgesOk = BridgesDemoRunner(context, backend, log).run()

        log("[4/6] Pluggable Backends & Socket Security")
        val backendsOk = BackendsDemoRunner(context, log).run()

        log("[5/6] Simulated External Display (App-Only Render Capture)")
        val externalDisplayOk = ExternalDisplayShowcaseRunner(activity, backend, log).run()

        log("[6/6] Live Wayland Compositor & Window Presentation")
        val compositorOk = CompositorDemoRunner(context, backend, log).run()

        val allOk = guestOk && gpuOk && bridgesOk && backendsOk && externalDisplayOk && compositorOk
        val status = if (allOk) "CARACAL_SHOWCASE_PASS" else "CARACAL_SHOWCASE_FAIL"
        log(
            "$status guest=$guestOk gpu=$gpuOk bridges=$bridgesOk backends=$backendsOk " +
                "externalDisplay=$externalDisplayOk compositor=$compositorOk",
        )
        return allOk
    }
}
