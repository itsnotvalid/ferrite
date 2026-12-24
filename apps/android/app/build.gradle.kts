// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "io.ngjames.ferrite"
    compileSdk = 35

    defaultConfig {
        applicationId = "io.ngjames.ferrite"
        minSdk = 26
        targetSdk = 35
        versionCode = 3
        versionName = "0.3.0"
    }

    // Produce standard per-ABI APKs (arm64-v8a, armeabi-v7a, x86_64) AND a Universal APK
    splits {
        abi {
            isEnable = true
            reset()
            include("arm64-v8a", "armeabi-v7a", "x86_64")
            isUniversalApk = true
        }
    }

    val releaseKeystorePath = System.getenv("FERRITE_RELEASE_KEYSTORE")?.trim().orEmpty()
    val hasReleaseKeystore = releaseKeystorePath.isNotEmpty()
    val allowDebugSign = System.getenv("FERRITE_ALLOW_DEBUG_RELEASE_SIGNING") == "true"

    signingConfigs {
        create("release") {
            if (hasReleaseKeystore) {
                val ksFile = file(releaseKeystorePath)
                require(ksFile.isFile) {
                    "FERRITE_RELEASE_KEYSTORE does not point to an existing file: $releaseKeystorePath"
                }
                val ksStorePassword = System.getenv("FERRITE_RELEASE_STORE_PASSWORD").orEmpty()
                val ksKeyAlias = System.getenv("FERRITE_RELEASE_KEY_ALIAS").orEmpty()
                val ksKeyPassword = System.getenv("FERRITE_RELEASE_KEY_PASSWORD").orEmpty()
                require(ksStorePassword.isNotBlank() && ksKeyAlias.isNotBlank() && ksKeyPassword.isNotBlank()) {
                    "FERRITE_RELEASE_KEYSTORE requires non-blank FERRITE_RELEASE_STORE_PASSWORD, FERRITE_RELEASE_KEY_ALIAS, and FERRITE_RELEASE_KEY_PASSWORD"
                }
                storeFile = ksFile
                storePassword = ksStorePassword
                keyAlias = ksKeyAlias
                keyPassword = ksKeyPassword
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            signingConfig = when {
                hasReleaseKeystore -> signingConfigs.getByName("release")
                allowDebugSign -> signingConfigs.getByName("debug")
                else -> null
            }
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    testOptions {
        unitTests.all { test ->
            val jniLibDir = System.getenv("FERRITE_JNI_LIB_DIR")
                ?: rootProject.file("../../target/release").absolutePath
            test.systemProperty("java.library.path", jniLibDir)
        }
    }
}

dependencies {
    testImplementation("junit:junit:4.13.2")
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-ktx:1.9.3")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("androidx.annotation:annotation:1.9.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")

    // Automatic fallback engine for Widevine DRM, AES-128/fMP4 HLS, MP4 VOD, and catch-up seeking
    implementation("androidx.media3:media3-common:1.5.0")
    implementation("androidx.media3:media3-datasource:1.5.0")
    implementation("androidx.media3:media3-exoplayer:1.5.0")
    implementation("androidx.media3:media3-exoplayer-hls:1.5.0")
}
