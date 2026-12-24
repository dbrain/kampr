plugins {
    alias(libs.plugins.kotlin.jvm)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.compose.multiplatform)
}

kotlin {
    jvmToolchain(27)
}

dependencies {
    implementation(project(":shared"))
    implementation(project(":terminal"))
    implementation(project(":conversation"))
    implementation(project(":mosaic"))
    implementation(libs.compose.runtime)
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.kotlinx.coroutines.swing)
    implementation(libs.dbus.java.core)
    implementation(libs.dbus.java.transport.unixsocket)
    testImplementation(kotlin("test"))
    testImplementation(libs.compose.ui.test)
}

tasks.processResources {
    from(rootProject.file("webApp/src/wasmJsMain/resources/icons/kampr-32.png")) { rename { "kampr-tray.png" } }
}

// jpackage wants a bare MAJOR.MINOR.PATCH, so the +<sha> suffix goes.
val packageVersionName: String =
    rootProject.file("version.properties").readLines()
        .first { it.startsWith("versionName=") }
        .substringAfter('=')
        .substringBefore('+')

// Packaged launcher only: $APPDIR means nothing to `run`. install-desktop.sh trains this AOT
// cache and rewrites this exact line for its training runs; a missing or stale cache only costs
// startup time. afterEvaluate because the Compose plugin sets launcherJvmArgs from its own.
afterEvaluate {
    tasks.withType<org.jetbrains.compose.desktop.application.tasks.AbstractJPackageTask>().configureEach {
        launcherJvmArgs.add("-XX:AOTCache=\$APPDIR/kampr.aot")
    }
}

compose.desktop {
    application {
        mainClass = "dev.kampr.desktop.MainKt"
        jvmArgs += "--enable-native-access=ALL-UNNAMED"

        nativeDistributions {
            packageName = "kampr"
            packageVersion = packageVersionName
            description = "Kampr — remote access to your herd"
            vendor = "Kampr"
            modules("java.naming", "java.net.http", "jdk.crypto.ec", "jdk.security.auth", "jdk.unsupported")
            linux {
                iconFile.set(rootProject.file("webApp/src/wasmJsMain/resources/icons/kampr-512.png"))
            }
        }
    }
}
