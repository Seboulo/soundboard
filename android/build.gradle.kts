import groovy.json.JsonSlurper

plugins {
    id("com.android.application") version "8.13.0"
}

// Même numéro de version que l'appli du PC.
@Suppress("UNCHECKED_CAST")
val appVersion = (JsonSlurper().parse(file("../src-tauri/tauri.conf.json")) as Map<String, Any>)["version"] as String
val keystore = providers.environmentVariable("ANDROID_KEYSTORE_FILE").orNull

// La page est celle que sert le PC : une seule source, ui/phone.html.
abstract class CopyPage : DefaultTask() {
    @get:InputFile
    abstract val page: RegularFileProperty

    @get:OutputDirectory
    abstract val out: DirectoryProperty

    @TaskAction
    fun run() {
        page.get().asFile.copyTo(out.file("phone.html").get().asFile, overwrite = true)
    }
}
val copyPage = tasks.register<CopyPage>("copyPage") {
    page = file("../ui/phone.html")
}
androidComponents {
    onVariants { it.sources.assets?.addGeneratedSourceDirectory(copyPage, CopyPage::out) }
}

android {
    namespace = "io.github.seboulo.soundboard"
    compileSdk = 35

    defaultConfig {
        applicationId = "io.github.seboulo.soundboard"
        minSdk = 26
        targetSdk = 34
        versionName = appVersion
        versionCode = appVersion.split(".").fold(0) { code, n -> code * 100 + n.toInt() }
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    signingConfigs {
        // Android n'accepte une mise à jour que signée avec la même clé. Tout le
        // secret est dans le fichier (secret GitHub ANDROID_KEYSTORE).
        if (keystore != null) create("release") {
            storeFile = file(keystore)
            storePassword = "soundboard"
            keyAlias = "soundboard"
            keyPassword = "soundboard"
        }
    }

    buildTypes {
        release { signingConfig = signingConfigs.findByName("release") }
    }

    // Règle du Play Store, où l'appli n'est pas.
    lint { disable += "ExpiredTargetSdkVersion" }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test:core:1.6.1")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
}
