package dev.caracal.app

import android.os.Build

enum class HostArchitecture(
    val catalogArch: String,
    val debianArch: String,
    val displayLabel: String,
) {
    ARM64(
        catalogArch = "arm64",
        debianArch = "arm64",
        displayLabel = "arm64 (arm64-v8a)",
    ),
    X86_64(
        catalogArch = "x86_64",
        debianArch = "amd64",
        displayLabel = "x86_64 (amd64)",
    );

    fun matchesDebianPackageArch(pkgArch: String): Boolean {
        val normalized = pkgArch.trim().lowercase()
        return normalized == debianArch || normalized == "all"
    }

    companion object {
        fun detect(
            supportedAbis: Array<String> = Build.SUPPORTED_ABIS,
            osArch: String = System.getProperty("os.arch").orEmpty(),
        ): HostArchitecture {
            val fromAbis = supportedAbis.firstNotNullOfOrNull { parse(it) }
            val fromOs = parse(osArch)
            return fromAbis ?: fromOs ?: ARM64
        }

        fun parse(raw: String): HostArchitecture? =
            when (raw.trim().lowercase()) {
                "arm64",
                "arm64-v8a",
                "aarch64" -> ARM64
                "x86_64",
                "amd64",
                "x64" -> X86_64
                else -> null
            }
    }
}
