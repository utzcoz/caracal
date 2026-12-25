package dev.caracal.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PhantomProcessDetectorTest {
    @Test
    fun classifiesDisabledStates() {
        for (value in listOf("false", "FALSE", "0")) {
            val status = PhantomProcessDetector.classifySetting(value, "17")
            assertFalse("Expected disabled for $value", status.monitoringEnabled)
            assertTrue(status.summary.contains("disabled"))
        }
    }

    @Test
    fun classifiesEnabledDefaultAndUnknownStates() {
        for (value in listOf("true", "TRUE", "1")) {
            val status = PhantomProcessDetector.classifySetting(value, "17")
            assertTrue("Expected enabled for $value", status.monitoringEnabled)
            assertTrue(status.summary.contains("enabled"))
        }

        val defaultStatus = PhantomProcessDetector.classifySetting(null, "17")
        assertTrue(defaultStatus.monitoringEnabled)
        assertEquals("Phantom Process Monitor active by default (Android 17)", defaultStatus.summary)

        val unknownStatus = PhantomProcessDetector.classifySetting("maybe", "17")
        assertFalse(unknownStatus.monitoringEnabled)
        assertTrue(unknownStatus.summary.contains("unknown"))
    }
}
