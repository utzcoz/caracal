plugins {
    id("com.android.library")
}

android {
    namespace = "dev.caracal.backend.root"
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
    implementation(project(":backend-api"))
    testImplementation("junit:junit:4.13.2")
}
