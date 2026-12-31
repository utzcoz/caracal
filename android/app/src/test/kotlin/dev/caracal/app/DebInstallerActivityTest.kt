package dev.caracal.app

import java.io.ByteArrayInputStream
import java.io.File
import java.io.IOException
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class DebInstallerActivityTest {
    @Test
    fun buildDebInstallArgsUsesAdminLandlockAndDepRecovery() {
        val args =
            DebInstallerActivity.buildDebInstallArgs(
                traceboxPath = "/lib/libcaracal_tracebox.so",
                rootfsPath = "/data/rootfs",
                loaderPath = "/lib/libcaracal_loader.so",
                stageDirPath = "/data/stage",
                debFileName = "sample.deb",
            )
        assertTrue("-0" in args)
        assertTrue("--anon-exec" in args)
        val llIdx = args.indexOf("--landlock-profile")
        assertTrue(llIdx >= 0 && args[llIdx + 1] == "admin")
        assertTrue(args.any { it.contains("apt-get -y -f install") })
        assertEquals("${DebInstallerActivity.GUEST_INSTALL_DIR}/sample.deb", args.last())
    }

    @Test
    fun copyStreamBoundedEnforcesLimitAndCleansUp() {
        val dir = Files.createTempDirectory("caracal-deb-test").toFile()
        try {
            val okTarget = File(dir, "ok.deb")
            DebInstallerActivity.copyStreamBounded(ByteArrayInputStream(ByteArray(32) { 1 }), okTarget, 64L)
            assertEquals(32L, okTarget.length())

            val bigTarget = File(dir, "big.deb")
            try {
                DebInstallerActivity.copyStreamBounded(
                    ByteArrayInputStream(ByteArray(128) { 2 }),
                    bigTarget,
                    64L,
                )
                fail("Expected IOException for oversized DEB stream")
            } catch (_: IOException) {
                assertFalse("Oversized partial file must be deleted", bigTarget.exists())
            }
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun orgPolicyBlocksExternalDeb() {
        assertFalse(DebInstallerActivity.isBlockedByOrgPolicy(EnterprisePolicy()))
        assertTrue(
            DebInstallerActivity.isBlockedByOrgPolicy(EnterprisePolicy(disableExternalDeb = true)),
        )
    }
}
