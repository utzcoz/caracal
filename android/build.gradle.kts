import java.io.File

plugins {
    id("com.android.application") version "9.1.1" apply false
    id("com.android.library") version "9.1.1" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.2.10" apply false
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
        ktfmt("0.65").kotlinlangStyle().configure { it.setMaxWidth(110) }
        trimTrailingWhitespace()
        endWithNewline()
    }
    kotlinGradle {
        target("*.gradle.kts", "*/*.gradle.kts")
        targetExclude("**/build/**", "**/.gradle/**")
        ktfmt("0.65").kotlinlangStyle().configure { it.setMaxWidth(110) }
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
        subprojects
            .map { it.file("src") }
            .filter { it.exists() }
            .joinToString(File.pathSeparator) { it.absolutePath }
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

val fqnRegex =
    Regex(
        """\b(?:android|androidx|java|javax|kotlin|kotlinx|org|dev\.caracal)\.(?:[a-z][a-z0-9_]*\.)+[A-Za-z_][A-Za-z0-9_]*""",
    )

val checkNoFullyQualifiedNames =
    tasks.register("checkNoFullyQualifiedNames") {
        group = "verification"
        description =
            "Rejects inline fully-qualified Kotlin type/member references; use package imports instead."
        inputs.files(kotlinSources)
        doLast {
            val violations = mutableListOf<String>()
            kotlinSources.files.sorted().forEach { file ->
                var inBlockComment = false
                file.readLines().forEachIndexed { idx, rawLine ->
                    val trimmed = rawLine.trimStart()
                    if (trimmed.startsWith("package ") || trimmed.startsWith("import ")) return@forEachIndexed
                    val sb = StringBuilder()
                    var i = 0
                    var inStr = false
                    while (i < rawLine.length) {
                        val c = rawLine[i]
                        val next = if (i + 1 < rawLine.length) rawLine[i + 1] else '\u0000'
                        when {
                            inBlockComment -> {
                                if (c == '*' && next == '/') {
                                    inBlockComment = false
                                    i += 2
                                } else {
                                    i++
                                }
                            }
                            !inStr && c == '/' && next == '*' -> {
                                inBlockComment = true
                                i += 2
                            }
                            !inStr && c == '/' && next == '/' -> i = rawLine.length
                            c == '\\' && inStr -> i += 2
                            c == '"' -> {
                                inStr = !inStr
                                i++
                            }
                            inStr -> i++
                            else -> {
                                sb.append(c)
                                i++
                            }
                        }
                    }
                    fqnRegex.findAll(sb.toString()).forEach { match ->
                        val rel = file.relativeTo(projectDir).path
                        violations.add("$rel:${idx + 1}: use an import instead of '${match.value}'")
                    }
                }
            }
            if (violations.isNotEmpty()) {
                throw GradleException(
                    "Found ${violations.size} inline fully-qualified Kotlin reference(s):\n" +
                        violations.joinToString("\n"),
                )
            }
        }
    }

tasks.named("spotlessCheck").configure { dependsOn(checkNoFullyQualifiedNames) }

tasks.named("detekt").configure { dependsOn(checkNoFullyQualifiedNames) }
