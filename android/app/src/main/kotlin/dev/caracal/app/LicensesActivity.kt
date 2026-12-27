package dev.caracal.app

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

class LicensesActivity : ComponentActivity() {
    private var themeMode by mutableStateOf(AppThemeMode.SYSTEM)
    private var dynamicColor by mutableStateOf(false)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val initialEntryId = intent?.getStringExtra(EXTRA_INITIAL_ENTRY_ID)
        themeMode = CaracalPreferences.getThemeMode(this)
        dynamicColor = CaracalPreferences.isDynamicColorEnabled(this)

        setContent {
            val darkTheme = resolveDarkTheme(themeMode, isSystemInDarkTheme())
            SyncSystemBars(this, darkTheme)
            CaracalExpressiveTheme(darkTheme = darkTheme, dynamicColor = dynamicColor) {
                val adaptiveState = rememberCaracalAdaptiveState()
                LicensesScreen(
                    adaptiveState = adaptiveState,
                    initialEntryId = initialEntryId,
                    onBack = ::finish,
                )
            }
        }
    }

    override fun onResume() {
        super.onResume()
        themeMode = CaracalPreferences.getThemeMode(this)
        dynamicColor = CaracalPreferences.isDynamicColorEnabled(this)
    }

    companion object {
        const val EXTRA_INITIAL_ENTRY_ID = "dev.caracal.app.EXTRA_INITIAL_LICENSE_ID"
    }
}
