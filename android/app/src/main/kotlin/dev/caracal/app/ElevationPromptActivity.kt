package dev.caracal.app

import android.app.AlertDialog
import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class ElevationPromptActivity : ComponentActivity() {
    private var requestId: Int = -1
    private var resolved: Boolean = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestId = intent.getIntExtra(EXTRA_REQUEST_ID, -1)
        val commandText = intent.getStringExtra(EXTRA_COMMAND).orEmpty()
        val cwd = intent.getStringExtra(EXTRA_CWD).orEmpty().ifBlank { "/" }
        val message = getString(R.string.sudo_prompt_body, commandText, cwd)
        AlertDialog.Builder(this)
            .setTitle(R.string.sudo_prompt_title)
            .setMessage(message)
            .setPositiveButton(R.string.sudo_prompt_allow) { _, _ -> finishWith(true) }
            .setNegativeButton(R.string.sudo_prompt_deny) { _, _ -> finishWith(false) }
            .setOnCancelListener { finishWith(false) }
            .show()
    }

    override fun onDestroy() {
        if (!isChangingConfigurations && !resolved && requestId >= 0) {
            complete(requestId, false)
        }
        super.onDestroy()
    }

    private fun finishWith(allowed: Boolean) {
        if (!resolved) {
            resolved = true
            complete(requestId, allowed)
        }
        finish()
    }

    companion object {
        private const val EXTRA_REQUEST_ID = "request_id"
        private const val EXTRA_COMMAND = "command"
        private const val EXTRA_CWD = "cwd"
        private const val TIMEOUT_SECONDS = 60L

        private val nextId = AtomicInteger(1)
        private val pending = ConcurrentHashMap<Int, CompletableFuture<Boolean>>()

        fun requestApproval(context: Context, cwd: String, argv: List<String>): Boolean {
            val hostActivity = ForegroundActivityTracker.get() ?: return false
            val id = nextId.getAndIncrement()
            val future = CompletableFuture<Boolean>()
            pending[id] = future
            val intent =
                Intent(context, ElevationPromptActivity::class.java).apply {
                    putExtra(EXTRA_REQUEST_ID, id)
                    putExtra(EXTRA_CWD, cwd)
                    putExtra(EXTRA_COMMAND, argv.joinToString(" "))
                }
            return try {
                hostActivity.startActivity(intent)
                future.get(TIMEOUT_SECONDS, TimeUnit.SECONDS)
            } catch (_: Exception) {
                pending.remove(id)
                false
            }
        }

        private fun complete(id: Int, allowed: Boolean) {
            pending.remove(id)?.complete(allowed)
        }
    }
}
