import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "com.commanderlab.forgeengine"
    compileSdk = 36

    defaultConfig {
        minSdk = 24
        consumerProguardFiles("consumer-rules.pro")
    }

    compileOptions {
        // Forge is Java 17 bytecode; D8 desugars it for Android.
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_17
    }
}

dependencies {
    implementation(project(":tauri-android"))
    // Forge's engine modules, their libraries and the bridge (CI copies them
    // here from the Forge bridge build; the plugin loads them by name, so it
    // also builds without them).
    implementation(fileTree(mapOf("dir" to "libs", "include" to listOf("*.jar"))))
}
