package dev.caracal.app

import android.content.Context
import android.os.Build
import android.os.Process
import android.provider.DocumentsContract
import android.system.Os
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.tracebox.TraceboxBackend
import dev.caracal.protocol.CaracalBridgesNative
import dev.caracal.protocol.GuestPtyNative
import dev.caracal.protocol.PtySession
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CaracalRuntimeInstrumentationTest {
    private val context: Context
        get() = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun traceboxBackendProbeReportsAvailable() {
        val backend = TraceboxBackend(context)
        val caps = backend.probeCapabilities()
        assertTrue("Expected Tracebox available: ${caps.note}", caps.available)
        assertEquals(BackendTier.TRACEBOX, caps.tier)
        assertTrue(caps.pageSizeBytes >= 4096L)
        assertTrue(caps.landlockAbi >= 0)
        assertTrue(backend.traceboxFile.canExecute())
        assertTrue(backend.loaderFile.canExecute())
    }

    @Test
    fun backendSelectorProbesFourTiersAndDefaultsToTracebox() {
        val selector = BackendSelector(context)
        val tiers = selector.probeAll()
        assertEquals(4, tiers.size)
        assertEquals(BackendTier.TRACEBOX, selector.selectBest().tier)

        assertFalse(BackendSelector.isTurnipEnabled(context))
        BackendSelector.setTurnipEnabled(context, true)
        try {
            assertTrue(BackendSelector.isTurnipEnabled(context))
        } finally {
            BackendSelector.setTurnipEnabled(context, false)
        }
        assertFalse(BackendSelector.isTurnipEnabled(context))
    }

    @Test
    fun secretStoreAndroidKeyStoreAesGcmRoundtrip() {
        val store = SecretStore(context)
        val key = "inst_secret_${System.nanoTime()}"
        val value = "caracal-unicode-秘密-🔐"
        try {
            store.put(key, value)
            assertEquals(value, store.get(key))
            val encFile = File(context.filesDir, "secrets.enc")
            assertTrue(encFile.isFile)
            assertFalse(encFile.readText(Charsets.UTF_8).contains(value))
            assertTrue(store.delete(key))
            assertNull(store.get(key))
        } finally {
            store.delete(key)
        }
    }

    @Test
    fun catalogManagerLoadsAndVerifiesBundledCatalog() {
        val catalog = CatalogManager.loadVerifiedCatalog(context)
        assertTrue("Expected >= 8 apps, got ${catalog.apps.size}", catalog.apps.size >= 8)
        for (app in catalog.apps) {
            assertTrue(app.id.isNotBlank())
            assertTrue(app.name.isNotBlank())
            assertTrue(app.packageName.isNotBlank())
            assertTrue(app.exec.isNotBlank())
        }
    }

    @Test
    fun documentsProviderCrudAndRootDeleteRejected() {
        val resolver = context.contentResolver
        val authority = "${context.packageName}.documents"
        val rootUri = DocumentsContract.buildDocumentUri(authority, CaracalDocumentsProvider.ROOT_ROOT)
        val docName = "caracal_inst_${System.nanoTime()}.txt"
        val docUri = DocumentsContract.createDocument(resolver, rootUri, "text/plain", docName)
        assertNotNull(docUri)
        val uri = requireNotNull(docUri)
        val payload = "caracal-documents-provider-ok"
        resolver.openOutputStream(uri)?.use { it.write(payload.toByteArray(Charsets.UTF_8)) }
        val readBack = resolver.openInputStream(uri)?.use { it.readBytes().toString(Charsets.UTF_8) }
        assertEquals(payload, readBack)
        assertTrue(DocumentsContract.deleteDocument(resolver, uri))

        val rejected =
            try {
                DocumentsContract.deleteDocument(resolver, rootUri)
                false
            } catch (_: FileNotFoundException) {
                true
            } catch (_: SecurityException) {
                true
            }
        assertTrue("Deleting ROOT_ROOT must be rejected", rejected)
    }

    @Test
    fun gpuServiceIsolatedProcessAndCrashRecovery() {
        val bridge = CaracalGpuBridge(context) {}
        val mainPid = Process.myPid()
        try {
            assertTrue(bridge.bind())
            assertTrue(bridge.awaitConnected(BIND_TIMEOUT_MS))
            val gpuPid = bridge.getPid()
            assertTrue(gpuPid > 0)
            assertNotEquals(mainPid, gpuPid)
            val summary = bridge.getSummary()
            assertTrue("Expected ahb=true in '$summary'", summary.contains("ahb=true"))

            bridge.simulateCrash()
            assertTrue(bridge.awaitDeath(DEATH_TIMEOUT_MS))
            bridge.unbind()

            assertTrue(bridge.bind())
            assertTrue(bridge.awaitConnected(BIND_TIMEOUT_MS))
            val restartedPid = bridge.getPid()
            assertTrue(restartedPid > 0)
            assertNotEquals(gpuPid, restartedPid)
            assertNotEquals(mainPid, restartedPid)
        } finally {
            bridge.unbind()
        }
    }

    @Test
    fun slotManagerIsolatesMultipleSlots() {
        val manager = SlotManager(context)
        val mainPid = Process.myPid()
        try {
            assertTrue(manager.bindSlot(0))
            assertTrue(manager.bindSlot(1))
            val slot0Pid = manager.awaitSlotPid(0, BIND_TIMEOUT_MS)
            val slot1Pid = manager.awaitSlotPid(1, BIND_TIMEOUT_MS)
            assertTrue(slot0Pid > 0 && slot1Pid > 0)
            assertNotEquals(slot0Pid, slot1Pid)
            assertNotEquals(mainPid, slot0Pid)
            assertNotEquals(mainPid, slot1Pid)
            val active = manager.activeSlots()
            assertEquals(slot0Pid, active[0])
            assertEquals(slot1Pid, active[1])
        } finally {
            manager.unbindAll()
        }
    }

    @Test
    fun hostBrokerAndBridgesEnforce0700And0600Modes() {
        val sessionDir = CaracalHostService.sessionDir(context)
        val capsDir = File(context.filesDir, "run/caps")
        val callback = CaracalBridgeManager(context) {}
        CaracalHostService.start(context)
        val rc = CaracalBridgesNative.nativeStartBridges(capsDir.absolutePath, callback)
        val started = rc == 0
        assertTrue("nativeStartBridges rc=$rc", started || rc == EALREADY_RC)
        try {
            val ctrlSock = File(sessionDir, "ctrl.sock")
            val cameraSock = File(capsDir, "camera.sock")
            assertTrue(awaitCondition(BIND_TIMEOUT_MS) { ctrlSock.exists() && cameraSock.exists() })
            assertEquals(DIR_MODE_0700, Os.stat(sessionDir.absolutePath).st_mode and PERM_MASK)
            assertEquals(DIR_MODE_0700, Os.stat(capsDir.absolutePath).st_mode and PERM_MASK)
            assertEquals(SOCK_MODE_0600, Os.stat(ctrlSock.absolutePath).st_mode and PERM_MASK)
            assertEquals(SOCK_MODE_0600, Os.stat(cameraSock.absolutePath).st_mode and PERM_MASK)
        } finally {
            if (started) {
                CaracalBridgesNative.nativeStopBridges()
            }
        }
    }

    @Test
    fun guestPtyNativeRunsAndroidShellEcho() {
        val session =
            GuestPtyNative.spawn(
                argv = listOf("/system/bin/sh", "-c", "echo pty-android-ok"),
                env = mapOf("PATH" to "/system/bin"),
                cols = 80,
                rows = 24,
            )
        assertNotNull(session)
        requireNotNull(session).use {
            val output = readPtyOutput(it)
            assertEquals(0, it.waitForExit())
            assertTrue("Unexpected PTY output: '$output'", output.contains("pty-android-ok"))
        }
    }

    @Test
    fun phantomProcessDetectorReturnsNonBlankSummary() {
        val status = PhantomProcessDetector.check(context)
        assertTrue(status.summary.isNotBlank())
    }

    @Test
    fun appStoreFiltersCatalogByHostArchitectureAndReadsInstalledDebs() {
        val hostArch = HostArchitecture.detect()
        val expectedFromAbi =
            if (Build.SUPPORTED_ABIS.firstOrNull() == "arm64-v8a") {
                HostArchitecture.ARM64
            } else {
                HostArchitecture.X86_64
            }
        assertEquals(expectedFromAbi, hostArch)

        val catalog = CatalogManager.loadVerifiedCatalog(context)
        val compatible = catalog.compatibleApps(hostArch)
        assertTrue(compatible.any { it.id == "foot" })
        val vscode = compatible.first { it.id == "vscode" }
        val resolvedVscode = vscode.resolveFor(hostArch)
        if (hostArch == HostArchitecture.ARM64) {
            assertTrue(resolvedVscode.debUrl.orEmpty().contains("linux-deb-arm64"))
            assertTrue(compatible.any { it.id == "box64" })
            assertFalse(compatible.any { it.id == "wine" })
        } else {
            assertTrue(resolvedVscode.debUrl.orEmpty().contains("linux-deb-x64"))
            assertTrue(compatible.any { it.id == "wine" })
            assertFalse(compatible.any { it.id == "box64" })
        }

        val rootfs = File(context.filesDir, "rootfs")
        if (File(rootfs, "var/lib/dpkg/status").isFile) {
            val installed = AppStoreManager.detectInstalledPackages(rootfs, hostArch)
            assertTrue("Expected dpkg in installed packages for ${hostArch.debianArch}", "dpkg" in installed)
        }
    }

    private fun readPtyOutput(session: PtySession): String {
        val sb = StringBuilder()
        val buf = ByteArray(4096)
        try {
            while (true) {
                val n = session.inputStream.read(buf)
                if (n <= 0) break
                sb.append(String(buf, 0, n, Charsets.UTF_8))
            }
        } catch (_: IOException) {
            // EIO on PTY master EOF is expected once the slave closes.
        }
        return sb.toString()
    }

    private fun awaitCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(POLL_MS)
        }
        return predicate()
    }

    companion object {
        private const val BIND_TIMEOUT_MS = 5_000L
        private const val DEATH_TIMEOUT_MS = 5_000L
        private const val POLL_MS = 50L
        private const val EALREADY_RC = -114
        private const val PERM_MASK = 0x1FF
        private const val DIR_MODE_0700 = 0x1C0
        private const val SOCK_MODE_0600 = 0x180
    }
}
