plugins {
    id("com.android.application") version "9.5.1" apply false
    // Not applied anywhere: the Android plugin compiles Kotlin itself. Naming the Kotlin plugin
    // here sets the version of the compiler that it does so with.
    id("org.jetbrains.kotlin.android") version "2.4.21" apply false
}
