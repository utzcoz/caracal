plugins {
    id("com.android.library")
}

android {
    namespace = "dev.caracal.backend.tracebox"
    compileSdk = 37

    defaultConfig {
        minSdk = 34
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    api(project(":backend-api"))
    api(project(":core-protocol"))
    testImplementation("junit:junit:4.13.2")
}
