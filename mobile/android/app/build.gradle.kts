plugins {
    id("com.android.application")
}

// ---------------------------------------------------------------------------
// Identity & versioning
// ---------------------------------------------------------------------------

/** Application ID: env LINK_ANYTHING_APP_ID > -PlinkAnything.applicationId > gradle.properties. */
val appId: String = providers.environmentVariable("LINK_ANYTHING_APP_ID")
    .orElse(providers.gradleProperty("linkAnything.applicationId"))
    .getOrElse("com.sayahlee.linkanything")

/** versionName follows the Rust workspace version so desktop host and mobile viewer ship in lockstep. */
fun cargoWorkspaceVersion(): String? {
    val cargo = rootProject.file("../../Cargo.toml")
    if (!cargo.isFile) return null
    var inWorkspacePackage = false
    for (line in cargo.readLines()) {
        val trimmed = line.trim()
        if (trimmed.startsWith("[")) inWorkspacePackage = trimmed == "[workspace.package]"
        if (inWorkspacePackage) {
            Regex("""^version\s*=\s*"([^"]+)"""").find(trimmed)?.let { return it.groupValues[1] }
        }
    }
    return null
}

val appVersionName: String = providers.gradleProperty("versionName").orNull
    ?: cargoWorkspaceVersion()
    ?: "0.0.0"
val appVersionCode: Int = providers.gradleProperty("versionCode").orNull?.toInt() ?: 1

// ---------------------------------------------------------------------------
// Upload signing: the keystore lives OUTSIDE the repo; paths/passwords come from env only.
// ---------------------------------------------------------------------------
val uploadKeystore: String? = providers.environmentVariable("LINK_ANYTHING_UPLOAD_KEYSTORE").orNull

android {
    namespace = "app.linkanything.android"
    compileSdk = 36

    defaultConfig {
        applicationId = appId
        minSdk = 29
        targetSdk = 36
        versionCode = appVersionCode
        versionName = appVersionName
    }

    signingConfigs {
        create("upload") {
            if (uploadKeystore != null) {
                storeFile = file(uploadKeystore)
                storeType = providers.environmentVariable("LINK_ANYTHING_UPLOAD_STORE_TYPE").getOrElse("PKCS12")
                storePassword = providers.environmentVariable("LINK_ANYTHING_UPLOAD_STORE_PASSWORD").orNull
                keyAlias = providers.environmentVariable("LINK_ANYTHING_UPLOAD_KEY_ALIAS").getOrElse("upload")
                keyPassword = providers.environmentVariable("LINK_ANYTHING_UPLOAD_KEY_PASSWORD")
                    .orElse(providers.environmentVariable("LINK_ANYTHING_UPLOAD_STORE_PASSWORD")).orNull
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (uploadKeystore != null) signingConfig = signingConfigs.getByName("upload")
        }
        debug {
            applicationIdSuffix = ".debug"
            versionNameSuffix = "-debug"
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        buildConfig = true
    }

    androidResources {
        // Ship only the app's own languages (libraries such as ZXing bundle ~30 more).
        localeFilters += listOf("en", "ko", "zh-rCN")
    }

    lint {
        abortOnError = true
        checkReleaseBuilds = true
        // Version bumps are tracked manually: SDK 36 is the current Play target requirement, and
        // compileSdk 36 pins androidx.activity 1.12.x / androidx.core 1.18.x (newer need SDK 37).
        disable += setOf("GradleDependency", "NewerVersionAvailable", "AndroidGradlePluginVersion", "OldTargetApi")
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

dependencies {
    implementation("androidx.activity:activity-ktx:1.12.4")
    implementation("androidx.core:core-ktx:1.18.0")
    implementation("androidx.core:core-splashscreen:1.0.1")
    implementation("androidx.webkit:webkit:1.14.0")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")

    testImplementation("junit:junit:4.13.2")
}
