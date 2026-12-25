pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "Caracal"

include(
    ":core-protocol",
    ":backend-api",
    ":backend-tracebox",
    ":backend-shizuku",
    ":backend-avf",
    ":backend-root",
    ":gpu-host",
    ":bridge-template",
    ":app",
)
