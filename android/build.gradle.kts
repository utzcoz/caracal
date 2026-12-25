import java.io.File

plugins {
    id("com.android.application") version "9.0.0" apply false
    id("com.android.library") version "9.0.0" apply false
    id("com.diffplug.spotless") version "8.12.0"
}

val detektVersion = "2.0.0-alpha.6"

val detekt: Configuration by configurations.creating

dependencies {
    detekt("dev.detekt:detekt-cli:$detektVersion")
    detekt("dev.detekt:detekt-rules:$detektVersion")
}

val kotlinSources =
    fileTree(projectDir) {
        include("**/src/**/*.kt")
        exclude("**/build/**", "**/.gradle/**")
    }

spotless {
    kotlin {
        target(kotlinSources)
        ktfmt("0.65").kotlinlangStyle().configure { it.setMaxWidth(120) }
        trimTrailingWhitespace()
        endWithNewline()
    }
    kotlinGradle {
        target("*.gradle.kts", "*/*.gradle.kts")
        targetExclude("**/build/**", "**/.gradle/**")
        ktfmt("0.65").kotlinlangStyle().configure { it.setMaxWidth(120) }
        trimTrailingWhitespace()
        endWithNewline()
    }
}

tasks.register<JavaExec>("detekt") {
    group = "verification"
    description = "Runs Detekt static analysis on all Caracal Android Kotlin sources (no baseline)."
    classpath = detekt
    mainClass.set("dev.detekt.cli.Main")
    inputs.files(kotlinSources, file("detekt.yml"))
    val inputDirs =
        subprojects.map { it.file("src") }.filter { it.exists() }.joinToString(File.pathSeparator) { it.absolutePath }
    args(
        "--input",
        inputDirs,
        "--excludes",
        "**/build/**,**/.gradle/**",
        "--config",
        file("detekt.yml").absolutePath,
        "--build-upon-default-config",
        "--parallel",
        "--base-path",
        projectDir.absolutePath,
        "--report",
        "md:${layout.buildDirectory.file("reports/detekt/detekt.md").get().asFile.absolutePath}",
    )
    doFirst { layout.buildDirectory.dir("reports/detekt").get().asFile.mkdirs() }
}
