plugins {
    id("com.android.library")
}

android {
    namespace = "dev.caracal.backend.shizuku"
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
    implementation(project(":backend-tracebox"))
    testImplementation("junit:junit:4.13.2")
}
