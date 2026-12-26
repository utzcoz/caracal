plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

fun deriveVersionCode(versionName: String): Int {
    val parts = Regex("""^(\d+)\.(\d+)\.(\d+)""").find(versionName)?.groupValues ?: return 1
    val major = parts[1].toIntOrNull() ?: return 1
    val minor = parts[2].toIntOrNull() ?: return 1
    val patch = parts[3].toIntOrNull() ?: return 1
    return (major * 10000 + minor * 100 + patch).coerceAtLeast(1)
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

android {
    namespace = "dev.caracal.app"
    compileSdk = 37

    defaultConfig {
        applicationId = "dev.caracal.app"
        minSdk = 34
        targetSdk = 36
        versionCode = releaseVersionCode
        versionName = releaseVersionName
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk {
            abiFilters += listOf("x86_64", "arm64-v8a")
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
            isMinifyEnabled = false
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            }
        }
    }

    flavorDimensions += "dist"
    productFlavors {
        create("play") {
            dimension = "dist"
            applicationIdSuffix = ".play"
            buildConfigField("boolean", "ALLOW_BRIDGE_APKS", "false")
            buildConfigField("boolean", "IS_FOSS", "false")
        }
        create("foss") {
            dimension = "dist"
            applicationIdSuffix = ".foss"
            buildConfigField("boolean", "ALLOW_BRIDGE_APKS", "true")
            buildConfigField("boolean", "IS_FOSS", "true")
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
        noCompress += "tflite"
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
    add("fossImplementation", project(":bridge-template"))
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3:1.5.0")
    implementation("androidx.compose.material3.adaptive:adaptive")
    implementation("androidx.compose.material:material-icons-extended:1.7.8")
    implementation("com.google.ai.edge.litert:litert:1.4.2")
    implementation("com.google.ai.edge.litert:litert-gpu:1.4.2")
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
            include("catalog.json", "catalog.sig", "pubkey.ed25519")
        }
        into(catalogAssetsOut.map { it.dir("catalog") })
    }

val guestBinsSrc = rootProject.file("../build/guest")
val guestBinsOut = layout.buildDirectory.dir("generated/guestBinAssets")
val copyGuestBins =
    tasks.register<Copy>("copyGuestBins") {
        from(guestBinsSrc)
        into(guestBinsOut.map { it.dir("guest-bins") })
        doFirst {
            guestBinsOut.get().asFile.deleteRecursively()
            guestBinsOut.get().dir("guest-bins").asFile.mkdirs()
        }
    }

val licenseAssetsOut = layout.buildDirectory.dir("generated/licenseAssets")
val copyLicenseAsset =
    tasks.register<Copy>("copyLicenseAsset") {
        from(rootProject.file("../LICENSE")) { rename { "APACHE-2.0.txt" } }
        into(licenseAssetsOut.map { it.dir("licenses") })
    }

android.sourceSets.named("main") {
    assets.directories.add(guestOverlayOut.get().asFile.absolutePath)
    assets.directories.add(catalogAssetsOut.get().asFile.absolutePath)
    assets.directories.add(guestBinsOut.get().asFile.absolutePath)
    assets.directories.add(licenseAssetsOut.get().asFile.absolutePath)
}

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
        dependsOn(copyGuestBins)
        dependsOn(copyLicenseAsset)
    }
