package dev.caracal.backend.avf

import android.content.Context
import android.os.Build
import dev.caracal.backend.api.BackendCapabilities
import dev.caracal.backend.api.BackendTier
import dev.caracal.backend.api.ExecResult
import dev.caracal.backend.api.RuntimeBackend
import dev.caracal.backend.api.SpawnSpec
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.EOFException
import java.io.File
import java.io.IOException
import java.net.InetSocketAddress
import java.net.Socket

interface VsockTransport {
    fun execute(payload: ByteArray): ByteArray?
}

class TcpVsockTransport(
    private val host: String = DEFAULT_HOST,
    private val port: Int = DEFAULT_PORT,
    private val timeoutMs: Int = DEFAULT_TIMEOUT_MS,
) : VsockTransport {
    fun probeReachable(): Boolean =
        try {
            Socket().use { socket ->
                socket.connect(InetSocketAddress(host, port), timeoutMs)
                true
            }
        } catch (_: IOException) {
            false
        }

    override fun execute(payload: ByteArray): ByteArray? =
        if (payload.isEmpty() || payload.size > MAX_WIRE_FRAME_BYTES) {
            null
        } else {
            try {
                Socket().use { socket ->
                    socket.connect(InetSocketAddress(host, port), timeoutMs)
                    socket.soTimeout = timeoutMs
                    val out = DataOutputStream(socket.getOutputStream())
                    out.writeInt(payload.size)
                    out.write(payload)
                    out.flush()
                    val input = DataInputStream(socket.getInputStream())
                    val responseLen = input.readInt()
                    if (responseLen !in 1..MAX_WIRE_FRAME_BYTES) {
                        null
                    } else {
                        ByteArray(responseLen).also { input.readFully(it) }
                    }
                }
            } catch (_: IOException) {
                null
            }
        }

    companion object {
        const val DEFAULT_HOST = "127.0.0.1"
        const val DEFAULT_PORT = 44_100
        const val DEFAULT_TIMEOUT_MS = 2_000
        const val MAX_WIRE_FRAME_BYTES = 16 * 1024 * 1024
    }
}

object VsockFrameCodec {
    const val FRAME_MAGIC: Int = 0x4156_4631
    const val FRAME_VERSION: Int = 1
    private const val MAX_FIELD_BYTES: Int = 16 * 1024 * 1024
    private const val MAX_COLLECTION_COUNT: Int = 4096

    fun encodeExecRequest(spec: SpawnSpec): ByteArray {
        val buffer = ByteArrayOutputStream()
        DataOutputStream(buffer).use { out ->
            writeHeader(out)
            writeString(out, spec.rootfsPath)
            writeString(out, spec.workingDir)
            out.writeBoolean(spec.fakeRoot)
            out.writeBoolean(spec.anonExec)
            out.writeInt(spec.command.size)
            for (arg in spec.command) {
                writeString(out, arg)
            }
            out.writeInt(spec.env.size)
            for ((key, value) in spec.env) {
                writeString(out, key)
                writeString(out, value)
            }
            out.writeInt(spec.bindMounts.size)
            for ((host, guest) in spec.bindMounts) {
                writeString(out, host)
                writeString(out, guest)
            }
        }
        return buffer.toByteArray()
    }

    fun decodeExecRequest(bytes: ByteArray): SpawnSpec =
        try {
            DataInputStream(ByteArrayInputStream(bytes)).use { input ->
                readHeader(input)
                val rootfsPath = readString(input)
                val workingDir = readString(input)
                val fakeRoot = input.readBoolean()
                val anonExec = input.readBoolean()
                val commandCount = readCount(input, "command")
                val command = List(commandCount) { readString(input) }
                val envCount = readCount(input, "env")
                val env = LinkedHashMap<String, String>(envCount)
                repeat(envCount) { env[readString(input)] = readString(input) }
                val mountCount = readCount(input, "bindMounts")
                val bindMounts = List(mountCount) { readString(input) to readString(input) }
                require(input.available() == 0) { "Unexpected trailing bytes: ${input.available()}" }
                SpawnSpec(
                    rootfsPath = rootfsPath,
                    command = command,
                    workingDir = workingDir,
                    bindMounts = bindMounts,
                    fakeRoot = fakeRoot,
                    anonExec = anonExec,
                    env = env,
                )
            }
        } catch (e: EOFException) {
            throw IllegalArgumentException("Truncated AVF request frame", e)
        } catch (e: IOException) {
            throw IllegalArgumentException("Malformed AVF request frame", e)
        }

    fun encodeExecResult(result: ExecResult): ByteArray {
        val buffer = ByteArrayOutputStream()
        DataOutputStream(buffer).use { out ->
            writeHeader(out)
            out.writeInt(result.exitCode)
            writeString(out, result.output)
        }
        return buffer.toByteArray()
    }

    fun decodeExecResult(bytes: ByteArray): ExecResult =
        try {
            DataInputStream(ByteArrayInputStream(bytes)).use { input ->
                readHeader(input)
                val exitCode = input.readInt()
                val output = readString(input)
                require(input.available() == 0) { "Unexpected trailing bytes: ${input.available()}" }
                ExecResult(exitCode = exitCode, output = output)
            }
        } catch (e: EOFException) {
            throw IllegalArgumentException("Truncated AVF result frame", e)
        } catch (e: IOException) {
            throw IllegalArgumentException("Malformed AVF result frame", e)
        }

    private fun writeHeader(out: DataOutputStream) {
        out.writeInt(FRAME_MAGIC)
        out.writeInt(FRAME_VERSION)
    }

    private fun writeString(out: DataOutputStream, value: String) {
        val encoded = value.encodeToByteArray()
        require(encoded.size <= MAX_FIELD_BYTES) { "Field exceeds max length: ${encoded.size}" }
        out.writeInt(encoded.size)
        out.write(encoded)
    }

    private fun readHeader(input: DataInputStream) {
        val magic = input.readInt()
        require(magic == FRAME_MAGIC) { "Invalid AVF frame magic: 0x${magic.toUInt().toString(HEX_RADIX)}" }
        val version = input.readInt()
        require(version == FRAME_VERSION) { "Unsupported AVF frame version: $version" }
    }

    private fun readCount(input: DataInputStream, label: String): Int {
        val count = input.readInt()
        require(count in 0..MAX_COLLECTION_COUNT) { "Invalid $label count: $count" }
        return count
    }

    private fun readString(input: DataInputStream): String {
        val length = input.readInt()
        require(length in 0..MAX_FIELD_BYTES) { "Invalid string length: $length" }
        require(length <= input.available()) {
            "String length $length exceeds remaining bytes ${input.available()}"
        }
        val payload = ByteArray(length)
        input.readFully(payload)
        return payload.decodeToString()
    }

    private const val HEX_RADIX: Int = 16
}

class AvfBackend(
    private val context: Context? = null,
    private val transport: VsockTransport? = null,
    private val vmController: AvfVmController? = null,
) : RuntimeBackend {
    override val tier: BackendTier = BackendTier.AVF

    fun startVm(): AvfVmStatus =
        vmController?.start()
            ?: AvfVmStatus(
                state = AvfVmState.UNAVAILABLE,
                detail = "AVF VM controller not configured",
                vmApiAvailable = false,
                hasPermission = false,
            )

    fun stopVm() {
        vmController?.stop()
    }

    fun vmStatus(): AvfVmStatus =
        vmController?.status()
            ?: AvfVmStatus(
                state = AvfVmState.UNAVAILABLE,
                detail = "AVF VM controller not configured",
                vmApiAvailable = false,
                hasPermission = false,
            )

    override fun probeCapabilities(): BackendCapabilities {
        val abi = Build.SUPPORTED_ABIS.firstOrNull() ?: "unknown"
        val sdkOk = Build.VERSION.SDK_INT >= API_AVF_MIN
        val featureOk = hasVirtualizationFeature()
        val kvmOk = hasKvmDevice()
        val available = sdkOk && featureOk && kvmOk
        val note = buildProbeNote(sdkOk = sdkOk, featureOk = featureOk, kvmOk = kvmOk)
        return BackendCapabilities(
            tier = tier,
            abi = abi,
            pageSizeBytes = 0L,
            landlockAbi = 0,
            available = available,
            note = note,
        )
    }

    override fun runCommand(spec: SpawnSpec): ExecResult {
        val activeTransport = transport ?: vmController?.ensureTransport()
        return if (activeTransport == null) {
            ExecResult(exitCode = -1, output = "AVF vsock transport not connected")
        } else {
            executeOverTransport(activeTransport, spec)
        }
    }

    fun probeVmReachability(): Boolean =
        when {
            transport is TcpVsockTransport -> transport.probeReachable()
            transport != null -> true
            vmController?.status()?.state == AvfVmState.RUNNING -> true
            else -> false
        }

    private fun executeOverTransport(activeTransport: VsockTransport, spec: SpawnSpec): ExecResult {
        val payload = VsockFrameCodec.encodeExecRequest(spec)
        val response = activeTransport.execute(payload)
        return if (response == null) {
            ExecResult(exitCode = -1, output = "AVF vsock transport returned no response")
        } else {
            decodeResponse(response)
        }
    }

    private fun decodeResponse(response: ByteArray): ExecResult =
        try {
            VsockFrameCodec.decodeExecResult(response)
        } catch (e: IllegalArgumentException) {
            ExecResult(exitCode = -1, output = "Invalid AVF response frame: ${e.message}")
        }

    private fun hasVirtualizationFeature(): Boolean {
        val ctx = context ?: return false
        return try {
            ctx.packageManager.hasSystemFeature(FEATURE_VIRTUALIZATION_FRAMEWORK)
        } catch (_: SecurityException) {
            false
        }
    }

    private fun hasKvmDevice(): Boolean =
        try {
            File(KVM_DEVICE_PATH).exists()
        } catch (_: SecurityException) {
            false
        }

    private fun buildProbeNote(sdkOk: Boolean, featureOk: Boolean, kvmOk: Boolean): String {
        val missing = mutableListOf<String>()
        if (!sdkOk) missing += "SDK < $API_AVF_MIN"
        if (!featureOk) missing += "missing $FEATURE_VIRTUALIZATION_FRAMEWORK"
        if (!kvmOk) missing += "missing $KVM_DEVICE_PATH"
        return if (missing.isEmpty()) {
            val vmState = if (probeVmReachability()) "vsock transport connected" else "awaiting VM daemon"
            "AVF available ($vmState)"
        } else {
            missing.joinToString(", ")
        }
    }

    companion object {
        const val API_AVF_MIN = 35
        const val FEATURE_VIRTUALIZATION_FRAMEWORK = "android.software.virtualization_framework"
        const val KVM_DEVICE_PATH = "/dev/kvm"
    }
}
