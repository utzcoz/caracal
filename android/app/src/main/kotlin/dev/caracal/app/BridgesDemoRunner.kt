package dev.caracal.app

import android.content.Context
import android.provider.DocumentsContract
import dev.caracal.backend.tracebox.RootfsProvisioner
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalBridgesNative
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit
import org.json.JSONArray
import org.json.JSONException

internal class BridgesDemoRunner(
    private val context: Context,
    private val backend: TraceboxBackend,
    private val log: (String) -> Unit,
) {
    private data class CameraResult(val ok: Boolean, val sessions: Int, val activeAfter: Int)

    fun run(): Boolean {
        val bridgeManager = CaracalBridgeManager(context, log = log)
        var started = false
        var passed = false
        try {
            val capsDir = File(context.filesDir, "run/caps").apply { mkdirs() }
            val rootfs = File(context.filesDir, "rootfs")
            if (!ensureRootfs(rootfs)) {
                log("CARACAL_BRIDGES_FAIL missing rootfs at ${rootfs.absolutePath}")
            } else {
                val startRc = CaracalBridgesNative.nativeStartBridges(capsDir.absolutePath, bridgeManager)
                started = startRc == 0
                log("Bridges: nativeStartBridges rc=$startRc capsDir=${capsDir.absolutePath}")
                if (!started && startRc != EALREADY_RC) {
                    log("CARACAL_BRIDGES_FAIL nativeStartBridges rc=$startRc")
                } else {
                    passed = executeChecks(rootfs, capsDir, bridgeManager)
                }
            }
        } catch (e: IOException) {
            log("CARACAL_BRIDGES_FAIL io=${e.message}")
        } catch (e: IllegalStateException) {
            log("CARACAL_BRIDGES_FAIL state=${e.message}")
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
            log("CARACAL_BRIDGES_FAIL interrupted=${e.message}")
        } catch (e: SecurityException) {
            log("CARACAL_BRIDGES_FAIL security=${e.message}")
        } catch (e: JSONException) {
            log("CARACAL_BRIDGES_FAIL json=${e.message}")
        } catch (e: UnsatisfiedLinkError) {
            log("CARACAL_BRIDGES_FAIL jni=${e.message}")
        } finally {
            if (started) {
                CaracalBridgesNative.nativeStopBridges()
            }
        }
        return passed
    }

    private fun executeChecks(rootfs: File, capsDir: File, bridgeManager: CaracalBridgeManager): Boolean {
        val docsOk = verifyDocumentsProvider()
        val lateBindOk = verifyLateBind(rootfs, capsDir)
        val cam = verifyV4l2Bridge(rootfs, capsDir)
        val secretOk = verifySecretStore()
        val usbCount = JSONArray(bridgeManager.onUsbListDevices()).length()
        val usbOk = usbCount >= 0
        log("Bridges: usb deviceCount=$usbCount")
        val catalogApps = verifyCatalog()
        val catalogOk = catalogApps >= MIN_CATALOG_APPS
        val hostOk = docsOk && secretOk && usbOk
        val guestOk = lateBindOk && cam.ok && catalogOk
        return if (hostOk && guestOk) {
            log(
                "CARACAL_BRIDGES_PASS docs=ok lateBind=ok cameraSessions=${cam.sessions} " +
                    "activeCam=${cam.activeAfter} secret=ok usb=ok catalogApps=$catalogApps",
            )
            true
        } else {
            log(
                "CARACAL_BRIDGES_FAIL docs=$docsOk lateBind=$lateBindOk camOk=${cam.ok} " +
                    "camSessions=${cam.sessions} activeCam=${cam.activeAfter} " +
                    "secret=$secretOk usb=$usbOk catalogApps=$catalogApps",
            )
            false
        }
    }

    private fun verifyDocumentsProvider(): Boolean {
        val resolver = context.contentResolver
        val authority = "${context.packageName}.documents"
        val rootUri = DocumentsContract.buildDocumentUri(authority, CaracalDocumentsProvider.ROOT_HOME)
        val docUri = DocumentsContract.createDocument(resolver, rootUri, "text/plain", DOC_TEST_FILENAME)
        if (docUri == null) {
            log("Bridges: docs createDocument returned null")
            return false
        }
        val wrote =
            resolver.openOutputStream(docUri)?.use { out ->
                out.write(DOC_TEST_PAYLOAD.toByteArray(Charsets.UTF_8))
                true
            } ?: false
        val readBack =
            resolver.openInputStream(docUri)?.use { inp -> inp.readBytes().toString(Charsets.UTF_8) }
        val deleted = DocumentsContract.deleteDocument(resolver, docUri)
        val ok = wrote && readBack == DOC_TEST_PAYLOAD && deleted
        log("Bridges: docs wrote=$wrote match=${readBack == DOC_TEST_PAYLOAD} deleted=$deleted")
        return ok
    }

    private fun verifyLateBind(rootfs: File, capsDir: File): Boolean {
        val hostDir = File(context.filesDir, "tmp/late-bind-src").apply { mkdirs() }
        File(hostDir, "hello.txt").writeText(LATE_BIND_MARKER, Charsets.UTF_8)
        val lateSock = File(capsDir, "late_binds.sock")
        val waitScript =
            "i=0; while [ \$i -lt $LATE_BIND_POLL_COUNT ]; do " +
                "if [ -f $GUEST_LATE_BIND_PATH/hello.txt ]; then " +
                "cat $GUEST_LATE_BIND_PATH/hello.txt; exit 0; fi; " +
                "sleep 0.1; i=\$((i+1)); done; exit 1"
        val args = buildTraceboxArgs(backend, rootfs, capsDir) + listOf("--", "/bin/sh", "-c", waitScript)
        val pb = ProcessBuilder(args).redirectErrorStream(true)
        pb.environment()
            .putAll(
                mapOf(
                    "PATH" to MainActivity.GUEST_PATH,
                    "HOME" to "/root",
                    "CARACAL_LATE_BINDS_SOCK" to lateSock.absolutePath,
                ),
            )
        val proc = pb.start()
        val addRc = awaitLateBindSend(lateSock.absolutePath, hostDir.absolutePath)
        val output = proc.inputStream.bufferedReader().readText()
        val exited = proc.waitFor(LATE_BIND_TIMEOUT_SECONDS, TimeUnit.SECONDS)
        if (!exited) proc.destroyForcibly()
        val remRc =
            SafMountManager.sendLateBind(
                sockPath = lateSock.absolutePath,
                add = false,
                hostPath = hostDir.absolutePath,
                guestPath = GUEST_LATE_BIND_PATH,
                readOnly = true,
            )
        val ok = addRc == 0 && exited && output.contains(LATE_BIND_MARKER)
        log("Bridges: lateBind addRc=$addRc remRc=$remRc exited=$exited out='${output.trim()}'")
        return ok
    }

    private fun verifyV4l2Bridge(rootfs: File, capsDir: File): CameraResult {
        val bin = resolveGuestBinary(rootfs, "test_v4l2_bridge")
        if (bin == null) {
            return if (!BuildConfig.DEBUG) {
                log("Bridges: test_v4l2_bridge not bundled in release build (skipping)")
                CameraResult(ok = true, sessions = 0, activeAfter = 0)
            } else {
                log("Bridges: missing test_v4l2_bridge in rootfs")
                CameraResult(ok = false, sessions = 0, activeAfter = -1)
            }
        }
        val args =
            buildTraceboxArgs(backend, rootfs, capsDir) +
                listOf(
                    "--",
                    "/usr/bin/env",
                    "CARACAL_CAPS_DIR=$GUEST_CAPS_DIR",
                    bin,
                    "--socket",
                    "$GUEST_CAPS_DIR/camera.sock",
                )
        val pb = ProcessBuilder(args).redirectErrorStream(true)
        pb.environment()
            .putAll(
                mapOf(
                    "PATH" to MainActivity.GUEST_PATH,
                    "HOME" to "/root",
                ),
            )
        val proc = pb.start()
        val output = proc.inputStream.bufferedReader().readText()
        val exited = proc.waitFor(V4L2_TIMEOUT_SECONDS, TimeUnit.SECONDS)
        if (!exited) proc.destroyForcibly()
        output.lineSequence().filter { it.isNotBlank() }.forEach { log("v4l2: $it") }
        val activeAfter = awaitCameraClosed()
        val sessions = CaracalBridgesNative.nativeGetCameraSessionCount()
        val markerOk = output.contains(V4L2_PASS_MARKER_A) || output.contains(V4L2_PASS_MARKER_B)
        val passed = exited && proc.exitValue() == 0 && markerOk && activeAfter == 0
        return CameraResult(ok = passed, sessions = sessions, activeAfter = activeAfter)
    }

    private fun verifySecretStore(): Boolean {
        val store = SecretStore(context)
        store.put(SECRET_TEST_KEY, SECRET_TEST_VALUE)
        val encFile = File(context.filesDir, "secrets.enc")
        val diskText = if (encFile.isFile) encFile.readText(Charsets.UTF_8) else ""
        val noPlaintext = encFile.isFile && !diskText.contains(SECRET_TEST_VALUE)
        val roundTrip = store.get(SECRET_TEST_KEY) == SECRET_TEST_VALUE
        val deleted = store.delete(SECRET_TEST_KEY)
        val goneAfterDelete = store.get(SECRET_TEST_KEY) == null
        log(
            "Bridges: secret noPlaintext=$noPlaintext roundTrip=$roundTrip " +
                "deleted=$deleted gone=$goneAfterDelete",
        )
        return noPlaintext && roundTrip && deleted && goneAfterDelete
    }

    private fun verifyCatalog(): Int {
        val catalog = CatalogManager.loadVerifiedCatalog(context)
        val tampered = catalog.rawBytes.copyOf()
        if (tampered.isNotEmpty()) {
            tampered[0] = (tampered[0].toInt() xor 1).toByte()
        }
        val sig =
            CatalogManager.readAssetBytes(context, CatalogManager.ASSET_CATALOG_SIG).toString(Charsets.UTF_8)
        val pubkey =
            CatalogManager.readAssetBytes(context, CatalogManager.ASSET_PUBKEY).toString(Charsets.UTF_8)
        val tamperedRejected = !CatalogManager.verifyRaw(tampered, sig, pubkey)
        log("Bridges: catalog apps=${catalog.apps.size} tamperedRejected=$tamperedRejected")
        return if (tamperedRejected) catalog.apps.size else -1
    }

    private fun ensureRootfs(rootfs: File): Boolean {
        val stagedTar = File(context.filesDir, "rootfs.tar.gz")
        return when {
            File(rootfs, "etc/debian_version").isFile -> true
            stagedTar.isFile -> {
                log("Bridges: extracting rootfs from ${stagedTar.absolutePath}...")
                val stats = RootfsProvisioner.extractTarGz(stagedTar, rootfs)
                RootfsProvisioner.applyGuestOverlay(context, rootfs)
                log("Bridges: rootfs extracted files=${stats.files} symlinks=${stats.symlinks}")
                true
            }
            else -> false
        }
    }

    companion object {
        private const val EALREADY_RC = -114
        private const val MIN_CATALOG_APPS = 6
        private const val GUEST_CAPS_DIR = "/run/caracal-host/caps"
        private const val GUEST_LATE_BIND_PATH = "/mnt/live"
        private const val DOC_TEST_FILENAME = "caracal_doc_test.txt"
        private const val DOC_TEST_PAYLOAD = "caracal-docs-ok"
        private const val LATE_BIND_MARKER = "late-bind-ok"
        private const val LATE_BIND_POLL_COUNT = 50
        private const val LATE_BIND_TIMEOUT_SECONDS = 15L
        private const val LATE_BIND_CONNECT_TIMEOUT_MS = 3_000L
        private const val V4L2_TIMEOUT_SECONDS = 15L
        private const val CAMERA_CLOSE_TIMEOUT_MS = 2_000L
        private const val POLL_INTERVAL_MS = 100L
        private const val V4L2_PASS_MARKER_A = "CARACAL_V4L2_PASS"
        private const val V4L2_PASS_MARKER_B = "V4L2_BRIDGE_TEST_PASS"
        private const val SECRET_TEST_KEY = "caracal_secret_probe"
        private const val SECRET_TEST_VALUE = "caracal-secret-roundtrip-token"

        private fun buildTraceboxArgs(backend: TraceboxBackend, rootfs: File, capsDir: File): List<String> =
            listOf(
                backend.traceboxFile.absolutePath,
                "-r",
                rootfs.absolutePath,
                "-l",
                backend.loaderFile.absolutePath,
                "-0",
                "--anon-exec",
                "-b",
                "${capsDir.absolutePath}:$GUEST_CAPS_DIR",
            )

        private fun awaitLateBindSend(sockPath: String, hostPath: String): Int {
            val deadline = System.currentTimeMillis() + LATE_BIND_CONNECT_TIMEOUT_MS
            var lastRc = -1
            while (System.currentTimeMillis() < deadline && lastRc != 0) {
                lastRc = SafMountManager.sendLateBind(sockPath, true, hostPath, GUEST_LATE_BIND_PATH, true)
                if (lastRc != 0) Thread.sleep(POLL_INTERVAL_MS)
            }
            return lastRc
        }

        private fun awaitCameraClosed(): Int {
            val deadline = System.currentTimeMillis() + CAMERA_CLOSE_TIMEOUT_MS
            var active = CaracalBridgesNative.nativeGetActiveCameraClients()
            while (System.currentTimeMillis() < deadline && active != 0) {
                Thread.sleep(POLL_INTERVAL_MS)
                active = CaracalBridgesNative.nativeGetActiveCameraClients()
            }
            return active
        }

        private fun resolveGuestBinary(rootfs: File, name: String): String? =
            listOf("/usr/local/bin/$name", "/usr/bin/$name").firstOrNull {
                File(rootfs, it.removePrefix("/")).exists()
            }
    }
}
