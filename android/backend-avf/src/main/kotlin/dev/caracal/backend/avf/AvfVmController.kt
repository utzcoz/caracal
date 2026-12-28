package dev.caracal.backend.avf

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.ParcelFileDescriptor
import java.lang.reflect.InvocationTargetException

data class AvfVmSpec(
    val name: String = DEFAULT_VM_NAME,
    val payloadBinaryName: String = DEFAULT_PAYLOAD_BINARY,
    val memoryMib: Int = DEFAULT_MEMORY_MIB,
    val vsockPort: Int = DEFAULT_VSOCK_PORT,
    val protectedVm: Boolean = false,
) {
    companion object {
        const val DEFAULT_VM_NAME = "caracal-linux-vm"
        const val DEFAULT_PAYLOAD_BINARY = "caracal_avf_agent.so"
        const val DEFAULT_MEMORY_MIB = 2048
        const val DEFAULT_VSOCK_PORT = TcpVsockTransport.DEFAULT_PORT
    }
}

enum class AvfVmState {
    UNAVAILABLE,
    STOPPED,
    STARTING,
    RUNNING,
    ERROR,
}

data class AvfVmStatus(
    val state: AvfVmState,
    val detail: String,
    val vmApiAvailable: Boolean,
    val hasPermission: Boolean,
)

interface AvfVmDriver {
    fun isApiAvailable(): Boolean

    fun hasManageVmPermission(): Boolean

    fun startVm(spec: AvfVmSpec): Result<Unit>

    fun stopVm()

    fun openVsockTransport(port: Int): VsockTransport?
}

class ReflectiveAvfVmDriver(
    private val context: Context,
) : AvfVmDriver {
    @Volatile private var activeVm: Any? = null

    override fun isApiAvailable(): Boolean =
        Build.VERSION.SDK_INT >= AvfBackend.API_AVF_MIN &&
            runCatching {
                    val managerClass = Class.forName(VM_MANAGER_CLASS)
                    context.getSystemService(managerClass) != null
                }
                .getOrDefault(false)

    override fun hasManageVmPermission(): Boolean = runCatching {
        context.checkSelfPermission(PERM_MANAGE_VM) == PackageManager.PERMISSION_GRANTED
    }
        .getOrDefault(false)

    override fun startVm(spec: AvfVmSpec): Result<Unit> = runCatching {
        val managerClass = Class.forName(VM_MANAGER_CLASS)
        val manager =
            context.getSystemService(managerClass)
                ?: throw IllegalStateException("VirtualMachineManager service unavailable")
        val builderClass = Class.forName(VM_CONFIG_BUILDER_CLASS)
        val builder = builderClass.getConstructor(Context::class.java).newInstance(context)
        builderClass
            .getMethod("setPayloadBinaryName", String::class.java)
            .invoke(builder, spec.payloadBinaryName)
        builderClass
            .getMethod("setMemoryBytes", Long::class.javaPrimitiveType)
            .invoke(builder, spec.memoryMib.toLong() * BYTES_PER_MIB)
        builderClass
            .getMethod("setProtectedVm", Boolean::class.javaPrimitiveType)
            .invoke(builder, spec.protectedVm)
        val config = builderClass.getMethod("build").invoke(builder)
        val configClass = Class.forName(VM_CONFIG_CLASS)
        val vm =
            managerClass
                .getMethod("getOrCreate", String::class.java, configClass)
                .invoke(manager, spec.name, config)
                ?: throw IllegalStateException("VirtualMachineManager.getOrCreate returned null")
        vm.javaClass.getMethod("run").invoke(vm)
        activeVm = vm
    }
        .recoverCatching { err ->
            val cause =
                if (err is InvocationTargetException && err.targetException != null) err.targetException
                else err
            throw cause
        }

    override fun stopVm() {
        val vm = activeVm
        activeVm = null
        if (vm != null) {
            runCatching { vm.javaClass.getMethod("stop").invoke(vm) }
        }
    }

    override fun openVsockTransport(port: Int): VsockTransport? {
        val vm = activeVm ?: return null
        return ParcelFdVsockTransport {
            runCatching {
                vm.javaClass
                    .getMethod("connectVsock", Long::class.javaPrimitiveType)
                    .invoke(vm, port.toLong()) as? ParcelFileDescriptor
            }
                .getOrNull()
        }
    }

    companion object {
        private const val VM_MANAGER_CLASS = "android.system.virtualmachine.VirtualMachineManager"
        private const val VM_CONFIG_CLASS = "android.system.virtualmachine.VirtualMachineConfig"
        private const val VM_CONFIG_BUILDER_CLASS =
            "android.system.virtualmachine.VirtualMachineConfig\$Builder"
        private const val PERM_MANAGE_VM = "android.permission.MANAGE_VIRTUAL_MACHINE"
        private const val BYTES_PER_MIB = 1024L * 1024L
    }
}

class AvfVmController(
    private val driver: AvfVmDriver,
    private val spec: AvfVmSpec = AvfVmSpec(),
) {
    private val lock = Any()
    private var state: AvfVmState = AvfVmState.STOPPED
    private var detail: String = "idle"

    fun status(): AvfVmStatus =
        synchronized(lock) {
            val apiOk = driver.isApiAvailable()
            val permOk = driver.hasManageVmPermission()
            val effectiveState = if (!apiOk || !permOk) AvfVmState.UNAVAILABLE else state
            val effectiveDetail =
                when {
                    !apiOk -> "AVF VirtualMachineManager API unavailable"
                    !permOk -> "missing MANAGE_VIRTUAL_MACHINE permission"
                    else -> detail
                }
            AvfVmStatus(
                state = effectiveState,
                detail = effectiveDetail,
                vmApiAvailable = apiOk,
                hasPermission = permOk,
            )
        }

    fun start(): AvfVmStatus =
        synchronized(lock) {
            val apiOk = driver.isApiAvailable()
            val permOk = driver.hasManageVmPermission()
            if (!apiOk || !permOk) {
                state = AvfVmState.UNAVAILABLE
                detail =
                    if (!apiOk) "AVF VirtualMachineManager API unavailable"
                    else "missing MANAGE_VIRTUAL_MACHINE permission"
            } else if (state != AvfVmState.RUNNING) {
                state = AvfVmState.STARTING
                val result = driver.startVm(spec)
                if (result.isSuccess) {
                    state = AvfVmState.RUNNING
                    detail = "running ${spec.name} (vsock:${spec.vsockPort})"
                } else {
                    state = AvfVmState.ERROR
                    detail = result.exceptionOrNull()?.message ?: "VM start failed"
                }
            }
            AvfVmStatus(state, detail, apiOk, permOk)
        }

    fun stop(): AvfVmStatus =
        synchronized(lock) {
            driver.stopVm()
            val apiOk = driver.isApiAvailable()
            val permOk = driver.hasManageVmPermission()
            state = if (apiOk && permOk) AvfVmState.STOPPED else AvfVmState.UNAVAILABLE
            detail = "stopped"
            AvfVmStatus(state, detail, apiOk, permOk)
        }

    fun ensureTransport(): VsockTransport? =
        synchronized(lock) {
            val current = status()
            val ready = if (current.state == AvfVmState.RUNNING) current else start()
            if (ready.state == AvfVmState.RUNNING) driver.openVsockTransport(spec.vsockPort) else null
        }

    companion object {
        fun create(context: Context, spec: AvfVmSpec = AvfVmSpec()): AvfVmController =
            AvfVmController(ReflectiveAvfVmDriver(context.applicationContext ?: context), spec)
    }
}
