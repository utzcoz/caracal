package dev.caracal.app

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge

class LicensesActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val initialEntryId = intent?.getStringExtra(EXTRA_INITIAL_ENTRY_ID)
        val dynamicColor = CaracalPreferences.isDynamicColorEnabled(this)

        setContent {
            CaracalExpressiveTheme(dynamicColor = dynamicColor) {
                val adaptiveState = rememberCaracalAdaptiveState()
                LicensesScreen(
                    adaptiveState = adaptiveState,
                    initialEntryId = initialEntryId,
                    onBack = ::finish,
                )
            }
        }
    }

    companion object {
        const val EXTRA_INITIAL_ENTRY_ID = "dev.caracal.app.EXTRA_INITIAL_LICENSE_ID"
    }
}
