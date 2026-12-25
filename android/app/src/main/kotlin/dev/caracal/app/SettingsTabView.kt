package dev.caracal.app

import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

internal object SettingsTabView {
    private const val TITLE_SP = 21f
    private const val ROW_SP = 13f
    private const val PAD_H = 32
    private const val PAD_TOP = 28
    private const val PAD_BOTTOM = 28
    private const val GAP_SM = 12
    private const val GAP_MD = 18
    private const val ROW_PAD_V = 12

    data class SettingsState(
        val hostArch: HostArchitecture,
        val debianVersion: String,
        val compositorReady: Boolean,
        val isBusy: Boolean,
    )

    data class SettingsCallbacks(
        val onUpdatePackages: () -> Unit,
        val onResetConfirmed: () -> Unit,
        val onOpenDiagnostics: () -> Unit,
    )

    fun buildView(context: Context, state: SettingsState, callbacks: SettingsCallbacks): View {
        val column =
            LinearLayout(context).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(PAD_H, PAD_TOP, PAD_H, PAD_BOTTOM)
            }
        val title =
            TextView(context).apply {
                text = "Settings"
                textSize = TITLE_SP
                setTypeface(null, Typeface.BOLD)
                setTextColor(Color.parseColor(CaracalUiTokens.COLOR_TEXT_PRIMARY))
            }
        column.addView(title)
        column.addView(buildEnvCard(context, state, callbacks), matchWrapTop(GAP_MD))
        column.addView(buildInputCard(context), matchWrapTop(GAP_MD))
        column.addView(buildFilesCard(context), matchWrapTop(GAP_MD))
        column.addView(buildAdvancedCard(context, callbacks.onOpenDiagnostics), matchWrapTop(GAP_MD))
        return ScrollView(context).apply { addView(column) }
    }

    private fun buildEnvCard(
        context: Context,
        state: SettingsState,
        callbacks: SettingsCallbacks,
    ): LinearLayout {
        val actions =
            LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                addView(
                    CaracalUiTokens.primaryButton(
                        context,
                        "Update Package Index",
                        enabled = !state.isBusy,
                        onClick = callbacks.onUpdatePackages,
                    ),
                )
                addView(
                    CaracalUiTokens.dangerButton(context, "Reset", enabled = !state.isBusy) {
                        confirmReset(context, callbacks.onResetConfirmed)
                    },
                    wrapLeft(GAP_SM),
                )
            }
        return CaracalUiTokens.card(context).apply {
            addView(CaracalUiTokens.sectionTitle(context, "Linux Environment"))
            addView(kvRow(context, "Distribution", "Debian ${state.debianVersion} (trixie/slim)"))
            addView(kvRow(context, "Architecture", state.hostArch.displayLabel))
            addView(kvRow(context, "Runtime Backend", "Tracebox · untrusted_app"))
            addView(
                kvRow(
                    context,
                    "Wayland Compositor",
                    if (state.compositorReady) "Ready" else "Missing",
                ),
            )
            addView(actions, matchWrapTop(GAP_MD))
        }
    }

    private fun buildInputCard(context: Context): LinearLayout {
        val phantom = PhantomProcessDetector.check(context)
        return CaracalUiTokens.card(context).apply {
            addView(CaracalUiTokens.sectionTitle(context, "Desktop & Input"))
            addView(kvRow(context, "Keyboard", "XKB US-QWERTY + IME"))
            addView(kvRow(context, "Mouse", "Buttons, Hover & Wheel"))
            addView(kvRow(context, "External Display", "Freeform Multi-Window"))
            if (phantom.monitoringEnabled) {
                addView(
                    CaracalUiTokens.mutedText(context, phantom.summary).apply {
                        setTextColor(Color.parseColor(CaracalUiTokens.COLOR_WARNING_TEXT))
                    },
                    matchWrapTop(GAP_SM),
                )
                addView(
                    CaracalUiTokens.secondaryButton(context, "Open Developer Options") {
                        try {
                            context.startActivity(PhantomProcessDetector.devOptionsIntent())
                        } catch (_: ActivityNotFoundException) {
                            Unit
                        } catch (_: SecurityException) {
                            Unit
                        }
                    },
                    wrapTop(GAP_SM),
                )
            }
        }
    }

    private fun buildFilesCard(context: Context): LinearLayout =
        CaracalUiTokens.card(context).apply {
            addView(CaracalUiTokens.sectionTitle(context, "Files & Packages"))
            addView(
                CaracalUiTokens.bodyText(
                    context,
                    "Linux files appear in the Android Files app via DocumentsProvider. " +
                        "Tap any .deb file to install it directly.",
                ),
                matchWrapTop(GAP_SM),
            )
        }

    private fun buildAdvancedCard(context: Context, onOpenDiagnostics: () -> Unit): LinearLayout =
        CaracalUiTokens.card(context).apply {
            addView(CaracalUiTokens.sectionTitle(context, "Advanced"))
            addView(
                CaracalUiTokens.mutedText(
                    context,
                    "Run showcase checks, GPU slot isolation tests, host bridge tests, or a guest PTY shell.",
                ),
                matchWrapTop(GAP_SM),
            )
            addView(
                CaracalUiTokens.secondaryButton(
                    context,
                    "Open Developer Diagnostics",
                    onClick = onOpenDiagnostics,
                ),
                wrapTop(GAP_MD),
            )
        }

    private fun kvRow(context: Context, label: String, value: String): LinearLayout =
        LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, ROW_PAD_V, 0, ROW_PAD_V)
            addView(
                TextView(context).apply {
                    text = label
                    textSize = ROW_SP
                    setTextColor(Color.parseColor(CaracalUiTokens.COLOR_TEXT_SECONDARY))
                },
                LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
            )
            addView(
                TextView(context).apply {
                    text = value
                    textSize = ROW_SP
                    setTypeface(null, Typeface.BOLD)
                    setTextColor(Color.parseColor(CaracalUiTokens.COLOR_TEXT_PRIMARY))
                },
            )
        }

    private fun confirmReset(context: Context, onConfirm: () -> Unit) {
        AlertDialog.Builder(context)
            .setTitle("Reset Linux Environment?")
            .setMessage(
                "This deletes the local Debian 13 rootfs and all installed Linux packages. " +
                    "You will return to first-run setup.",
            )
            .setNegativeButton("Cancel", null)
            .setPositiveButton("Reset") { _, _ -> onConfirm() }
            .show()
    }

    private fun matchWrapTop(topMarginPx: Int): LinearLayout.LayoutParams =
        LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
            .apply { topMargin = topMarginPx }

    private fun wrapTop(topMarginPx: Int): LinearLayout.LayoutParams =
        LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
            .apply { topMargin = topMarginPx }

    private fun wrapLeft(leftMarginPx: Int): LinearLayout.LayoutParams =
        LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
            .apply { leftMargin = leftMarginPx }
}
