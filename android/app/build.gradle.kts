// Ecnanib's Android app (APP-001): Kotlin on the Android SDK alone. Nothing is in the APK but
// the app and Kotlin's own library: no AndroidX, no Compose, no HTTP or JSON library (APP-008).

plugins {
    id("com.android.application")
}

android {
    namespace = "io.github.twonet.ecnanib"
    compileSdk = 36

    defaultConfig {
        applicationId = "io.github.twonet.ecnanib"
        // Android 10 (APP-001): the first whose own theme follows the device's (APP-007).
        minSdk = 29
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    lint {
        warningsAsErrors = true
        abortOnError = true
        // These depend on the network, and would start to fail as new releases appear: versions
        // are raised by hand. So is the version of Android that the app targets, once the app
        // has been tried on it: no check raises that.
        disable += setOf(
            "GradleDependency",
            "NewerVersionAvailable",
            "AndroidGradlePluginVersion",
            "OldTargetApi",
        )
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    testImplementation("junit:junit:4.13.2")
    // Android's JSON classes, which a unit test on this machine has only stubs of.
    testImplementation("org.json:json:20250517")
}
