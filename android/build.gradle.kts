import groovy.json.JsonSlurper

plugins {
    id("com.android.application") version "8.13.0"
}

// Même numéro de version que l'appli du PC.
@Suppress("UNCHECKED_CAST")
val appVersion = (JsonSlurper().parse(file("../src-tauri/tauri.conf.json")) as Map<String, Any>)["version"] as String
val keystore = providers.environmentVariable("ANDROID_KEYSTORE_FILE").orNull

// La page est celle que sert le PC : une seule source, dans ui/.
abstract class CopyPage : DefaultTask() {
    @get:InputFiles
    abstract val page: ConfigurableFileCollection

    @get:OutputDirectory
    abstract val out: DirectoryProperty

    @TaskAction
    fun run() {
        page.forEach { it.copyTo(out.file(it.name).get().asFile, overwrite = true) }
    }
}
val copyPage = tasks.register<CopyPage>("copyPage") {
    page.from("../ui/phone.html", "../ui/emoji.js", "../ui/fonts/SchibstedGrotesk-latin.woff2")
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

    buildFeatures { buildConfig = true }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
    testImplementation("junit:junit:4.13.2")
    // org.json est dans Android, mais vide dans les tests sur l'ordinateur.
    testImplementation("org.json:json:20240303")
    androidTestImplementation("androidx.test:core:1.6.1")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
}
