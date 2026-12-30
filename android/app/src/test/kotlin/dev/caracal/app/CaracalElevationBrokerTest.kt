package dev.caracal.app

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import dev.caracal.protocol.CaracalProto
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class CaracalElevationBrokerTest {
    private val context: Context = ApplicationProvider.getApplicationContext()

    @Test
    fun aptCommandClassificationMatchesExpectedTools() {
        assertTrue(CaracalElevationBroker.isAptPackageCommand(listOf("apt", "update")))
        assertTrue(CaracalElevationBroker.isAptPackageCommand(listOf("/usr/bin/apt-get", "upgrade")))
        assertTrue(CaracalElevationBroker.isAptPackageCommand(listOf("/usr/bin/dpkg", "-i", "a.deb")))
        assertTrue(CaracalElevationBroker.isAptPackageCommand(listOf("/usr/local/bin/caracal-apt", "update")))
        assertFalse(CaracalElevationBroker.isAptPackageCommand(listOf("/bin/sh", "-c", "id")))
        assertFalse(CaracalElevationBroker.isAptPackageCommand(emptyList()))
    }

    @Test
    fun brokerEnforcesDisabledPolicyAndNonInteractivePrompt() {
        val disabled =
            CaracalElevationBroker(
                context = context,
                policyEnabled = { false },
                traceboxFileProvider = { File("/bin/tracebox") },
                loaderFileProvider = { File("/bin/loader") },
            )
        val denyDisabled = disabled.authorize(0, "/", arrayOf("apt", "update"), emptyArray())
        assertEquals("DENY", denyDisabled[0])
        assertEquals(CaracalProto.ELEVATE_STATUS_DISABLED.toString(), denyDisabled[1])

        val requirePrompt =
            CaracalElevationBroker(
                context = context,
                policyEnabled = { true },
                confirmNonApt = { true },
                promptApproval = { _, _ -> false },
                traceboxFileProvider = { File("/bin/tracebox") },
                loaderFileProvider = { File("/bin/loader") },
            )
        val denyNonInteractive =
            requirePrompt.authorize(
                CaracalProto.ELEVATE_FLAG_NON_INTERACTIVE,
                "/home/caracal",
                arrayOf("/bin/echo", "hi"),
                emptyArray(),
            )
        assertEquals("DENY", denyNonInteractive[0])
        assertEquals(CaracalProto.ELEVATE_STATUS_DENIED.toString(), denyNonInteractive[1])

        val denyPrompt = requirePrompt.authorize(0, "/home/caracal", arrayOf("/bin/echo", "hi"), emptyArray())
        assertEquals("DENY", denyPrompt[0])

        val allowApt =
            requirePrompt.authorize(
                CaracalProto.ELEVATE_FLAG_NON_INTERACTIVE,
                "/home/caracal",
                arrayOf("apt-get", "update"),
                arrayOf("TERM=xterm-256color", "LD_PRELOAD=/evil.so"),
            )
        assertEquals("ALLOW", allowApt[0])
        val argc = allowApt[1].toInt()
        val argv = allowApt.slice(2 until 2 + argc)
        val env = allowApt.slice(2 + argc until allowApt.size)
        assertTrue(argv.contains("--landlock-profile"))
        assertTrue(argv.contains("admin"))
        assertTrue(argv.contains("-0"))
        assertTrue(argv.contains("apt-get"))
        assertTrue(env.any { it == "TERM=xterm-256color" })
        assertFalse(env.any { it.startsWith("LD_PRELOAD=") })
    }
}
