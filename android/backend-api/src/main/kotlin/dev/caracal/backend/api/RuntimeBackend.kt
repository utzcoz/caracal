package dev.caracal.backend.api

enum class BackendTier {
    TRACEBOX,
    SHIZUKU,
    AVF,
    ROOT_NS,
}

data class BackendCapabilities(
    val tier: BackendTier,
    val abi: String,
    val pageSizeBytes: Long,
    val landlockAbi: Int,
    val available: Boolean,
    val note: String = "",
)

data class ExecResult(
    val exitCode: Int,
    val output: String,
)

data class SpawnSpec(
    val rootfsPath: String,
    val command: List<String>,
    val workingDir: String = "/",
    val bindMounts: List<Pair<String, String>> = emptyList(),
    val fakeRoot: Boolean = true,
    val anonExec: Boolean = true,
    val env: Map<String, String> = emptyMap(),
)

interface RuntimeBackend {
    val tier: BackendTier

    fun probeCapabilities(): BackendCapabilities

    fun runCommand(spec: SpawnSpec): ExecResult
}
