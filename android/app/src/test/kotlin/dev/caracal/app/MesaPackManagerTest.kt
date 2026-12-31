package dev.caracal.app

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files
import java.security.MessageDigest
import java.util.zip.GZIPOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class MesaPackManagerTest {
    @Test
    fun inspectEmptyAndInstallValidPackWithLongPathAndExecBit() {
        val rootfs = Files.createTempDirectory("caracal-mesa-test-").toFile()
        try {
            assertFalse(MesaPackManager.inspect(rootfs).installed)
            assertFalse(MesaPackManager.hasHardwareVulkanIcd(rootfs))
            val deepPath =
                "share/vulkan/icd.d/nested_directory_with_long_name_for_ustar_prefix_testing/" +
                    "extra_segment_one/extra_segment_two/placeholder_info.json"
            assertTrue(deepPath.toByteArray(Charsets.UTF_8).size > 100)
            val archiveBytes =
                buildTarGz(
                    listOf(
                        TarFixture("share/vulkan/icd.d/virtio_icd.json", "{}", PosixTarIo.MODE_FILE),
                        TarFixture("share/vulkan/icd.d/freedreno_icd.json", "{}", PosixTarIo.MODE_FILE),
                        TarFixture("lib/libvulkan_virtio.so", "ELF", PosixTarIo.MODE_EXEC),
                        TarFixture(deepPath, "deep-ok", PosixTarIo.MODE_FILE),
                    ),
                )
            val installed =
                MesaPackManager.installFromTarGz(
                        ByteArrayInputStream(archiveBytes),
                        rootfs,
                        sha256Hex(archiveBytes),
                        "25.0.0",
                    )
                    .getOrThrow()
            assertTrue(installed.installed && installed.hasVirtioIcd && installed.hasTurnipIcd)
            assertEquals("25.0.0", installed.version)
            assertTrue(installed.sizeBytes > 0L)
            assertTrue(File(rootfs, "${MesaPackManager.MESA_INSTALL_REL}/$deepPath").isFile)
            assertTrue(
                File(rootfs, "${MesaPackManager.MESA_INSTALL_REL}/lib/libvulkan_virtio.so").canExecute(),
            )
            verifyMesaEnvAndRemove(rootfs)
        } finally {
            rootfs.deleteRecursively()
        }
    }

    private fun verifyMesaEnvAndRemove(rootfs: File) {
        assertTrue(MesaPackManager.hasHardwareVulkanIcd(rootfs, turnipEnabled = false))
        val venusEnv =
            MesaPackManager.resolveMesaGpuEnv(rootfs, turnipEnabled = false, venusSocketPresent = true)
        assertEquals(
            "/usr/local/lib/caracal/mesa/share/vulkan/icd.d/virtio_icd.json",
            venusEnv["VK_ICD_FILENAMES"],
        )
        assertEquals(
            "/usr/local/lib/caracal/mesa/share/glvnd/egl_vendor.d",
            venusEnv["__EGL_VENDOR_LIBRARY_DIRS"],
        )
        assertEquals("zink", venusEnv["GALLIUM_DRIVER"])
        assertEquals("zink", venusEnv["MESA_LOADER_DRIVER_OVERRIDE"])
        assertEquals("vtest", venusEnv["VN_DEBUG"])
        assertEquals("no_fence_feedback,no_event_feedback,no_query_feedback", venusEnv["VN_PERF"])
        assertEquals("/run/caracal-host/caps/venus.sock", venusEnv["VTEST_SOCKET_NAME"])
        assertEquals("/usr/local/lib/caracal/mesa/lib", venusEnv["CARACAL_MESA_LIB_DIR"])
        val venusNoSock =
            MesaPackManager.resolveMesaGpuEnv(rootfs, turnipEnabled = false, venusSocketPresent = false)
        assertFalse(venusNoSock.containsKey("VN_DEBUG"))
        assertFalse(venusNoSock.containsKey("VN_PERF"))
        assertFalse(venusNoSock.containsKey("VTEST_SOCKET_NAME"))
        val turnipEnv =
            MesaPackManager.resolveMesaGpuEnv(rootfs, turnipEnabled = true, venusSocketPresent = true)
        assertEquals(
            "/usr/local/lib/caracal/mesa/share/vulkan/icd.d/freedreno_icd.json",
            turnipEnv["VK_ICD_FILENAMES"],
        )
        assertFalse(turnipEnv.containsKey("VN_DEBUG"))
        assertFalse(turnipEnv.containsKey("VN_PERF"))
        assertFalse(turnipEnv.containsKey("VTEST_SOCKET_NAME"))
        val quirkEnv =
            resolveQuirkLaunchEnv(
                "qt-wayland",
                rootfs,
                turnipEnabled = false,
                venusSocketPresent = true,
            )
        assertEquals(venusEnv["VK_ICD_FILENAMES"], quirkEnv["VK_ICD_FILENAMES"])
        assertEquals("vtest", quirkEnv["VN_DEBUG"])
        assertEquals("no_fence_feedback,no_event_feedback,no_query_feedback", quirkEnv["VN_PERF"])
        assertEquals("/run/caracal-host/caps/venus.sock", quirkEnv["VTEST_SOCKET_NAME"])
        assertFalse(quirkEnv.containsKey("LIBGL_ALWAYS_SOFTWARE"))
        val launchCmd =
            buildGuestLaunchCommand(
                "kwrite",
                mesaLibDir = venusEnv["CARACAL_MESA_LIB_DIR"],
            )
        assertTrue(launchCmd.contains("LD_LIBRARY_PATH=/usr/local/lib/caracal/mesa/lib:/usr/local/lib"))
        assertTrue(MesaPackManager.remove(rootfs))
        assertFalse(MesaPackManager.inspect(rootfs).installed)
    }

    @Test
    fun installRejectsShaMismatchTraversalAndAbsoluteSymlink() {
        val rootfs = Files.createTempDirectory("caracal-mesa-sec-").toFile()
        try {
            val validArchive =
                buildTarGz(
                    listOf(TarFixture("share/vulkan/icd.d/virtio_icd.json", "{}", PosixTarIo.MODE_FILE)),
                )
            val badShaResult =
                MesaPackManager.installFromTarGz(
                    inputStream = ByteArrayInputStream(validArchive),
                    rootfsDir = rootfs,
                    expectedSha256 = "0".repeat(64),
                )
            assertTrue(badShaResult.isFailure)
            assertFalse(MesaPackManager.inspect(rootfs).installed)

            val traversalArchive =
                buildTarGz(listOf(TarFixture("../escape.txt", "bad", PosixTarIo.MODE_FILE)))
            assertTrue(
                MesaPackManager.installFromTarGz(ByteArrayInputStream(traversalArchive), rootfs).isFailure,
            )

            val badLinkArchive =
                buildTarGz(
                    listOf(
                        TarFixture(
                            name = "lib/bad.so",
                            content = "",
                            mode = PosixTarIo.MODE_LINK,
                            typeFlag = PosixTarIo.TYPE_LINK,
                            linkName = "/etc/passwd",
                        ),
                    ),
                )
            assertTrue(
                MesaPackManager.installFromTarGz(ByteArrayInputStream(badLinkArchive), rootfs).isFailure,
            )
            assertFalse(MesaPackManager.inspect(rootfs).installed)
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun bundledMesaSyncInstallsUpgradesAndPreservesCustomPack() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val bundled = BundledMesaPackInstaller.isBundled(context, HostArchitecture.ARM64)
        val bundledMeta = BundledMesaPackInstaller.readBundledMeta(context, HostArchitecture.ARM64)
        assertEquals(bundled, bundledMeta != null)
        if (bundledMeta != null) {
            assertTrue(bundledMeta.version.isNotBlank())
        }

        val rootfs = Files.createTempDirectory("caracal-mesa-bundled-").toFile()
        try {
            File(rootfs, "etc/debian_version").apply {
                parentFile?.mkdirs()
                writeText("13.0\n")
            }
            val packV1 =
                buildTarGz(
                    listOf(
                        TarFixture("share/vulkan/icd.d/virtio_icd.json", "{\"v\":1}", PosixTarIo.MODE_FILE),
                    ),
                )
            val metaV1 = BundledMesaMeta("25.0.0", sha256Hex(packV1))
            val installedV1 =
                BundledMesaPackInstaller.syncFromStreams(rootfs, metaV1) { ByteArrayInputStream(packV1) }
            assertTrue(installedV1.installed)
            assertTrue(installedV1.bundledAvailable)
            assertEquals("25.0.0", installedV1.version)
            assertEquals(BundledMesaPackInstaller.SOURCE_BUNDLED, installedV1.installedSource)

            val packV2 =
                buildTarGz(
                    listOf(
                        TarFixture("share/vulkan/icd.d/virtio_icd.json", "{\"v\":2}", PosixTarIo.MODE_FILE),
                    ),
                )
            val metaV2 = BundledMesaMeta("25.0.1", sha256Hex(packV2))
            val upgraded =
                BundledMesaPackInstaller.syncFromStreams(rootfs, metaV2) { ByteArrayInputStream(packV2) }
            assertEquals("25.0.1", upgraded.version)
            assertEquals(BundledMesaPackInstaller.SOURCE_BUNDLED, upgraded.installedSource)

            MesaPackManager.installFromTarGz(
                    ByteArrayInputStream(packV1),
                    rootfs,
                    expectedSha256 = sha256Hex(packV1),
                    version = "custom-99",
                    source = "custom",
                )
                .getOrThrow()
            val preserved =
                BundledMesaPackInstaller.syncFromStreams(rootfs, metaV2) { ByteArrayInputStream(packV2) }
            assertEquals("custom-99", preserved.version)
            assertEquals("custom", preserved.installedSource)
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun selectGpuDriverPrioritizesTurnipOnAdrenoAndFallsBackToVenus() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        assertEquals(GpuDriverPreference.AUTO, BackendSelector.getGpuDriverPreference(context))
        BackendSelector.setGpuDriverPreference(context, GpuDriverPreference.VENUS)
        assertEquals(GpuDriverPreference.VENUS, BackendSelector.getGpuDriverPreference(context))
        assertFalse(BackendSelector.isTurnipEnabled(context))
        BackendSelector.setTurnipEnabled(context, true)
        assertEquals(GpuDriverPreference.TURNIP, BackendSelector.getGpuDriverPreference(context))
        assertTrue(BackendSelector.isTurnipEnabled(context))
        BackendSelector.setGpuDriverPreference(context, GpuDriverPreference.AUTO)

        val rootfs = Files.createTempDirectory("caracal-mesa-prio-").toFile()
        try {
            File(rootfs, "${MesaPackManager.MESA_INSTALL_REL}/share/vulkan/icd.d").apply {
                mkdirs()
                File(this, "virtio_icd.json").writeText("{}")
                File(this, "freedreno_icd.json").writeText("{}")
            }
            val adrenoSummary = "vulkan=true;device=Adreno (TM) 750;turnip=available;venus_vtest=ready"
            val maliSummary = "vulkan=true;device=Mali-G715 MC7;turnip=disabled;venus_vtest=ready"
            assertTrue(GpuDriverPolicy.isTurnipAvailableInGpuSummary(adrenoSummary))
            assertFalse(GpuDriverPolicy.isTurnipAvailableInGpuSummary(maliSummary))
            assertEquals(
                ActiveGpuDriver.TURNIP,
                GpuDriverPolicy.selectGpuDriver(rootfs, GpuDriverPreference.AUTO, true),
            )
            assertTrue(GpuDriverPolicy.shouldUseTurnip(rootfs, GpuDriverPreference.AUTO, adrenoSummary))
            assertEquals(
                ActiveGpuDriver.VENUS,
                GpuDriverPolicy.selectGpuDriver(rootfs, GpuDriverPreference.AUTO, false),
            )
            assertFalse(GpuDriverPolicy.shouldUseTurnip(rootfs, GpuDriverPreference.AUTO, maliSummary))
            assertEquals(
                ActiveGpuDriver.VENUS,
                GpuDriverPolicy.selectGpuDriver(rootfs, GpuDriverPreference.VENUS, true),
            )
            assertEquals(
                ActiveGpuDriver.VENUS,
                GpuDriverPolicy.selectGpuDriver(
                    rootfs,
                    GpuDriverPreference.TURNIP,
                    true,
                    policyDisableTurnip = true,
                ),
            )
            val fakeKgsl = File(rootfs, "kgsl-3d0").apply { writeText("") }
            assertEquals(
                listOf(GpuDriverPolicy.KGSL_DEVICE_PATH to GpuDriverPolicy.KGSL_DEVICE_PATH),
                GpuDriverPolicy.resolveKgslBind(useTurnip = true, kgslFile = fakeKgsl),
            )
            assertTrue(GpuDriverPolicy.resolveKgslBind(useTurnip = false, kgslFile = fakeKgsl).isEmpty())
            assertTrue(
                GpuDriverPolicy.resolveKgslBind(useTurnip = true, kgslFile = File(rootfs, "absent"))
                    .isEmpty(),
            )
        } finally {
            rootfs.deleteRecursively()
        }
    }

    private data class TarFixture(
        val name: String,
        val content: String,
        val mode: Int,
        val typeFlag: Char = PosixTarIo.TYPE_FILE,
        val linkName: String = "",
    )

    private fun buildTarGz(entries: List<TarFixture>): ByteArray {
        val out = ByteArrayOutputStream()
        GZIPOutputStream(out).use { gz ->
            for (entry in entries) {
                val bytes = entry.content.toByteArray(Charsets.UTF_8)
                val size = if (entry.typeFlag == PosixTarIo.TYPE_FILE) bytes.size.toLong() else 0L
                PosixTarIo.writeEntry(
                    gz,
                    TarHeader(entry.name, size, entry.mode, entry.typeFlag, entry.linkName),
                )
                if (size > 0L) {
                    gz.write(bytes)
                    PosixTarIo.writePadding(gz, size)
                }
            }
            PosixTarIo.writeEof(gz)
        }
        return out.toByteArray()
    }

    private fun sha256Hex(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
}
