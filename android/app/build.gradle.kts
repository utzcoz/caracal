import java.io.File
import javax.xml.parsers.DocumentBuilderFactory
import org.gradle.api.artifacts.component.ModuleComponentIdentifier
import org.gradle.api.artifacts.result.ResolvedArtifactResult
import org.gradle.maven.MavenModule
import org.gradle.maven.MavenPomArtifact
import org.w3c.dom.Element

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

fun deriveVersionCode(versionName: String): Int {
    val parts =
        Regex("""^(\d+)\.(\d+)\.(\d+)(?:-(alpha|beta|rc)\.?(\d+))?(?:-.*)?$""").find(versionName)?.groupValues
            ?: return 1
    val major = parts[1].toIntOrNull() ?: return 1
    val minor = parts[2].toIntOrNull() ?: return 1
    val patch = parts[3].toIntOrNull() ?: return 1
    val preKind = parts[4]
    val preNum = parts[5].toIntOrNull() ?: 0
    val preOffset =
        when (preKind) {
            "" -> if (versionName.contains('-')) 1 else 99
            "alpha" -> (10 + preNum).coerceAtMost(29)
            "beta" -> (30 + preNum).coerceAtMost(69)
            "rc" -> (70 + preNum).coerceAtMost(98)
            else -> 1
        }
    return (major * 1_000_000 + minor * 10_000 + patch * 100 + preOffset).coerceAtLeast(1)
}

val envVersionName =
    System.getenv("CARACAL_VERSION_NAME")?.trim()?.removePrefix("v")?.takeIf { it.isNotEmpty() }
val releaseVersionName = envVersionName ?: "0.5.0"
val releaseVersionCode =
    System.getenv("CARACAL_VERSION_CODE")?.trim()?.toIntOrNull()
        ?: if (envVersionName != null) deriveVersionCode(releaseVersionName) else 1

val releaseKeystorePath = System.getenv("CARACAL_KEYSTORE_PATH")?.trim().orEmpty()
val releaseKeystorePassword = System.getenv("CARACAL_KEYSTORE_PASSWORD").orEmpty()
val releaseKeyAlias = System.getenv("CARACAL_KEY_ALIAS")?.trim().orEmpty()
val releaseKeyPassword = System.getenv("CARACAL_KEY_PASSWORD").orEmpty()
val hasReleaseSigning =
    releaseKeystorePath.isNotEmpty() &&
        file(releaseKeystorePath).isFile &&
        releaseKeystorePassword.isNotEmpty() &&
        releaseKeyAlias.isNotEmpty() &&
        releaseKeyPassword.isNotEmpty()

val defaultUpdateUrl =
    System.getenv("CARACAL_DEFAULT_UPDATE_URL")?.trim().orEmpty().replace("\\", "\\\\").replace("\"", "\\\"")
val defaultCatalogUrl =
    System.getenv("CARACAL_DEFAULT_CATALOG_URL")?.trim().orEmpty().replace("\\", "\\\\").replace("\"", "\\\"")

android {
    namespace = "dev.caracal.app"
    compileSdk = 37

    defaultConfig {
        applicationId = "dev.caracal.app"
        minSdk = 34
        targetSdk = 37
        versionCode = releaseVersionCode
        versionName = releaseVersionName
        buildConfigField("String", "DEFAULT_UPDATE_URL", "\"$defaultUpdateUrl\"")
        buildConfigField("String", "DEFAULT_CATALOG_URL", "\"$defaultCatalogUrl\"")
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    splits {
        abi {
            isEnable = true
            reset()
            include("arm64-v8a", "x86_64")
            isUniversalApk = true
        }
    }

    if (hasReleaseSigning) {
        signingConfigs {
            create("release") {
                storeFile = file(releaseKeystorePath)
                storePassword = releaseKeystorePassword
                keyAlias = releaseKeyAlias
                keyPassword = releaseKeyPassword
                enableV1Signing = false
                enableV2Signing = true
                enableV3Signing = true
            }
        }
    }

    buildTypes {
        getByName("release") {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
    }

    buildFeatures {
        buildConfig = true
        compose = true
    }

    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
    }

    androidResources {
        noCompress += listOf("tflite", "tgz")
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
        unitTests.isIncludeAndroidResources = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation(project(":core-protocol"))
    implementation(project(":backend-api"))
    implementation(project(":backend-tracebox"))
    implementation(project(":backend-shizuku"))
    implementation(project(":backend-avf"))
    implementation(project(":backend-root"))
    implementation(project(":gpu-host"))
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3:1.5.0")
    implementation("androidx.compose.material3.adaptive:adaptive")
    implementation("androidx.compose.material:material-icons-extended:1.7.8")
    implementation("com.google.ai.edge.litert:litert:2.5.0")
    implementation("com.google.ai.edge.litert:litert-gpu:2.5.0")
    testImplementation(platform("androidx.compose:compose-bom:2026.12.00"))
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.18.1")
    testImplementation("androidx.test:core:1.7.0")
    testImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test:core:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
}

val guestOverlayOut = layout.buildDirectory.dir("generated/guestOverlayAssets")
val copyGuestOverlay =
    tasks.register<Copy>("copyGuestOverlay") {
        from(rootProject.file("../guest-overlay"))
        into(guestOverlayOut.map { it.dir("guest-overlay") })
    }

val catalogAssetsOut = layout.buildDirectory.dir("generated/catalogAssets")
val copyCatalogAssets =
    tasks.register<Copy>("copyCatalogAssets") {
        from(rootProject.file("../catalog")) {
            include("catalog.json", "catalog.sig", "pubkey.ed25519", "keyring.json")
        }
        into(catalogAssetsOut.map { it.dir("catalog") })
    }

val rootfsManifestAssetsOut = layout.buildDirectory.dir("generated/rootfsManifestAssets")
val copyRootfsManifestAssets =
    tasks.register<Copy>("copyRootfsManifestAssets") {
        from(rootProject.file("../prebuilts")) {
            include(
                "rootfs-manifest.json",
                "rootfs-manifest.sig",
                "rootfs-pubkey.ed25519",
                "rootfs-keyring.json",
            )
        }
        into(rootfsManifestAssetsOut.map { it.dir("rootfs") })
    }

val guestBinsSrc = rootProject.file("../build/guest")
val guestBinsDebugOut = layout.buildDirectory.dir("generated/guestBinAssetsDebug")
val copyGuestBinsDebug =
    tasks.register<Copy>("copyGuestBinsDebug") {
        from(guestBinsSrc)
        into(guestBinsDebugOut.map { it.dir("guest-bins") })
        doFirst {
            guestBinsDebugOut.get().asFile.deleteRecursively()
            guestBinsDebugOut.get().dir("guest-bins").asFile.mkdirs()
        }
    }

val guestBinsReleaseOut = layout.buildDirectory.dir("generated/guestBinAssetsRelease")
val copyGuestBinsRelease =
    tasks.register<Copy>("copyGuestBinsRelease") {
        from(guestBinsSrc) { exclude("**/usr/local/bin/test_*") }
        into(guestBinsReleaseOut.map { it.dir("guest-bins") })
        doFirst {
            guestBinsReleaseOut.get().asFile.deleteRecursively()
            guestBinsReleaseOut.get().dir("guest-bins").asFile.mkdirs()
        }
    }

val mesaPacksSrc = rootProject.file("../build/mesa")
val mesaPacksOut = layout.buildDirectory.dir("generated/mesaPackAssets")
val copyMesaPacks =
    tasks.register<Copy>("copyMesaPacks") {
        from(mesaPacksSrc) {
            rename { name -> if (name == "mesa-pack.tar.gz") "mesa-pack.tgz" else name }
        }
        into(mesaPacksOut.map { it.dir("mesa") })
        doFirst {
            mesaPacksOut.get().asFile.deleteRecursively()
            mesaPacksOut.get().dir("mesa").asFile.mkdirs()
        }
    }

val licenseAssetsOut = layout.buildDirectory.dir("generated/licenseAssets")
val copyLicenseAsset =
    tasks.register<Copy>("copyLicenseAsset") {
        from(rootProject.file("../LICENSE")) { rename { "APACHE-2.0.txt" } }
        from(rootProject.file("../NOTICE")) { rename { "NOTICE.txt" } }
        into(licenseAssetsOut.map { it.dir("licenses") })
    }

android.sourceSets.named("main") {
    assets.directories.add(guestOverlayOut.get().asFile.absolutePath)
    assets.directories.add(catalogAssetsOut.get().asFile.absolutePath)
    assets.directories.add(rootfsManifestAssetsOut.get().asFile.absolutePath)
    assets.directories.add(mesaPacksOut.get().asFile.absolutePath)
    assets.directories.add(licenseAssetsOut.get().asFile.absolutePath)
}

android.sourceSets.named("debug") { assets.directories.add(guestBinsDebugOut.get().asFile.absolutePath) }

android.sourceSets.named("release") { assets.directories.add(guestBinsReleaseOut.get().asFile.absolutePath) }

tasks
    .matching {
        (it.name.startsWith("merge") && it.name.endsWith("Assets")) ||
            (it.name.startsWith("generate") && it.name.contains("Lint") && it.name.endsWith("ReportModel")) ||
            it.name.startsWith("lintVitalAnalyze") ||
            it.name.startsWith("lintAnalyze")
    }
    .configureEach {
        dependsOn(copyGuestOverlay)
        dependsOn(copyCatalogAssets)
        dependsOn(copyRootfsManifestAssets)
        dependsOn(copyGuestBinsDebug)
        dependsOn(copyGuestBinsRelease)
        dependsOn(copyMesaPacks)
        dependsOn(copyLicenseAsset)
    }

tasks.register("checkReleaseLicenses") {
    group = "verification"
    description = "Verifies release runtime dependencies use permissive licenses."
    doLast {
        val copyleftRegex = Regex("""(?i)\b(?:A?GPL|LGPL|MPL|CDDL|EPL|CPL|SSPL|BUSL)\b""")
        val permissiveRegex =
            Regex(
                """(?i)(?:apache(?:\s+(?:software\s+)?license)?(?:,?\s*version)?[\s,-]*2\.0|""" +
                    """apache\.org/licenses/license-2\.0|mit\b|bsd\b|isc\b|""" +
                    """unlicense|public\s+domain|unicode|bouncy\s*castle|cc0)""",
            )
        val docFactory =
            DocumentBuilderFactory.newInstance().apply {
                isNamespaceAware = false
                setFeature("http://apache.org/xml/features/disallow-doctype-decl", true)
            }

        fun fetchPomFile(group: String, artifact: String, version: String): File? {
            val result =
                dependencies
                    .createArtifactResolutionQuery()
                    .forModule(group, artifact, version)
                    .withArtifacts(MavenModule::class.java, MavenPomArtifact::class.java)
                    .execute()
            return result.resolvedComponents
                .flatMap { it.getArtifacts(MavenPomArtifact::class.java) }
                .filterIsInstance<ResolvedArtifactResult>()
                .firstOrNull()
                ?.file
        }

        fun extractLicenses(pomFile: File, depth: Int = 0): List<String> {
            if (depth > 5) return emptyList()
            val root = docFactory.newDocumentBuilder().parse(pomFile).documentElement
            val licenseNodes = root.getElementsByTagName("license")
            val found = mutableListOf<String>()
            for (i in 0 until licenseNodes.length) {
                val node = licenseNodes.item(i) as? Element ?: continue
                if (node.parentNode?.parentNode != root) continue
                val name = node.getElementsByTagName("name").item(0)?.textContent?.trim().orEmpty()
                val url = node.getElementsByTagName("url").item(0)?.textContent?.trim().orEmpty()
                if (name.isNotEmpty() || url.isNotEmpty()) {
                    found.add("$name ($url)")
                }
            }
            if (found.isNotEmpty()) return found
            val parentNodes = root.getElementsByTagName("parent")
            for (i in 0 until parentNodes.length) {
                val p = parentNodes.item(i) as? Element ?: continue
                if (p.parentNode != root) continue
                val pg = p.getElementsByTagName("groupId").item(0)?.textContent?.trim().orEmpty()
                val pa = p.getElementsByTagName("artifactId").item(0)?.textContent?.trim().orEmpty()
                val pv = p.getElementsByTagName("version").item(0)?.textContent?.trim().orEmpty()
                if (pg.isNotEmpty() && pa.isNotEmpty() && pv.isNotEmpty()) {
                    val parentPom = fetchPomFile(pg, pa, pv) ?: return emptyList()
                    return extractLicenses(parentPom, depth + 1)
                }
            }
            return emptyList()
        }

        val coords = linkedSetOf<Triple<String, String, String>>()
        val releaseCfg = configurations.getByName("releaseRuntimeClasspath")
        releaseCfg.incoming.resolutionResult.allComponents.forEach { comp ->
            val id = comp.id
            if (id is ModuleComponentIdentifier) {
                coords.add(Triple(id.group, id.module, id.version))
            }
        }

        val failures = mutableListOf<String>()
        for ((g, a, v) in coords.sortedWith(compareBy({ it.first }, { it.second }, { it.third }))) {
            val pom = fetchPomFile(g, a, v)
            if (pom == null) {
                failures.add("$g:$a:$v -> missing POM metadata")
                continue
            }
            val licenses = extractLicenses(pom)
            if (licenses.isEmpty()) {
                failures.add("$g:$a:$v -> no <license> metadata in POM")
                continue
            }
            val hasPermissive = licenses.any { permissiveRegex.containsMatchIn(it) }
            val hasCopyleftOnly = !hasPermissive && licenses.any { copyleftRegex.containsMatchIn(it) }
            if (hasCopyleftOnly || !hasPermissive) {
                failures.add("$g:$a:$v -> non-permissive license(s): ${licenses.joinToString("; ")}")
            }
        }

        if (failures.isNotEmpty()) {
            throw GradleException(
                "Release dependency license check failed (${failures.size} issue(s)):\n" +
                    failures.joinToString("\n") { "  - $it" },
            )
        }
        logger.lifecycle("Release license check PASS (${coords.size} external artifact(s) verified)")
    }
}
