// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

import javax.inject.Inject
import org.gradle.api.artifacts.component.ModuleComponentIdentifier
import org.gradle.api.artifacts.result.ResolvedComponentResult
import org.gradle.api.artifacts.result.ResolvedDependencyResult
import org.gradle.process.ExecOperations

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

val repository: Directory = rootProject.layout.projectDirectory.dir("..")

/** All apps have the version of the Rust workspace. */
val appVersion: String = providers.fileContents(repository.file("Cargo.toml")).asText.get()
    .lineSequence().first { it.startsWith("version = ") }.substringAfter('"').substringBefore('"')

/**
 * The number of commits, as for the Mac app. Google Play takes each number only once, so a candidate
 * and the release after it need different ones. Without the whole history, this is no release.
 */
val appVersionCode: Int = providers.exec {
    workingDir = repository.asFile
    commandLine("git", "rev-list", "--count", "HEAD")
    isIgnoreExitValue = true
}.standardOutput.asText.get().trim().toIntOrNull() ?: 1

/** A processor, as Android and as Rust call it, and how the compiler of the NDK calls it. */
enum class Processor(val abi: String, val rust: String, val driver: String) {
    ARM64("arm64-v8a", "aarch64-linux-android", "aarch64-linux-android"),
    ARM32("armeabi-v7a", "armv7-linux-androideabi", "armv7a-linux-androideabi"),
    X64("x86_64", "x86_64-linux-android", "x86_64-linux-android"),
}

/** Fewer processors make a test build faster: -Pfreight.abis=arm64-v8a. Releases need all. */
val processors: List<Processor> = providers.gradleProperty("freight.abis").orNull
    ?.split(',')?.map { abi -> Processor.entries.single { it.abi == abi } }
    ?: Processor.entries

android {
    namespace = "freight.commander"
    compileSdk { version = release(37) { minorApiLevel = 1 } }
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = providers.gradleProperty("freight.applicationId").get()
        minSdk = 30
        targetSdk = 36
        versionCode = appVersionCode
        versionName = appVersion
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk { abiFilters += processors.map { it.abi } }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            ndk { debugSymbolLevel = "FULL" }
        }
    }

    buildFeatures { compose = true }

    androidResources {
        // Android then offers the languages of the app in its settings.
        generateLocaleConfig = true
        // Libraries bring many more, and a screen would mix two languages.
        localeFilters += listOf("en", "de", "es", "ja", "ar")
    }

    // Otherwise a store would leave out the languages that the phone itself doesn't use, although
    // the person can choose them for this app.
    bundle { language { enableSplit = false } }

    // Which libraries are in the app is no secret, but the block that says so is encrypted for Google.
    dependenciesInfo {
        includeInApk = false
        includeInBundle = false
    }

    lint {
        warningsAsErrors = true
        abortOnError = true
        // Newer versions are found by looking for them, and not by a build that fails one day.
        disable += setOf("GradleDependency", "AndroidGradlePluginVersion", "NewerVersionAvailable", "OldTargetApi")
        // It can't read the list of processors above, which has x86_64.
        disable += "ChromeOsAbiSupport"
    }

    packaging { resources.excludes += setOf("META-INF/{AL2.0,LGPL2.1}", "DebugProbesKt.bin") }
}

kotlin { compilerOptions { allWarningsAsErrors = true } }

dependencies {
    implementation(platform(libs.compose.bom))
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.camera.camera2)
    implementation(libs.androidx.camera.compose)
    implementation(libs.androidx.camera.lifecycle)
    implementation(libs.androidx.window)
    implementation(libs.zxing.core)
    implementation(libs.compose.material3)
    implementation(libs.jna) { artifact { type = "aar" } }

    debugImplementation(libs.compose.ui.test.manifest)
    testImplementation(libs.junit)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.androidx.junit)
    androidTestImplementation(libs.androidx.runner)
    androidTestImplementation(libs.compose.ui.test.junit4)
}

/** Builds the Rust library for one processor. Cargo itself knows what is out of date. */
abstract class BuildRust : DefaultTask() {
    @get:Inject abstract val exec: ExecOperations
    @get:Input abstract val target: Property<String>
    @get:Input abstract val abi: Property<String>
    @get:Input abstract val driver: Property<String>
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE) abstract val sources: ConfigurableFileCollection
    @get:Internal abstract val workspace: DirectoryProperty
    @get:Internal abstract val ndk: DirectoryProperty
    @get:Input abstract val ndkVersion: Property<String>
    @get:Internal abstract val work: DirectoryProperty
    @get:OutputDirectory abstract val libraries: DirectoryProperty

    @TaskAction
    fun build() {
        val name = target.get()
        val compilers = ndk.get().asFile.resolve("toolchains/llvm/prebuilt").listFiles().orEmpty()
            .single { it.isDirectory }.resolve("bin")
        exec.exec {
            workingDir = workspace.get().asFile
            environment("PATH", "${System.getProperty("user.home")}/.cargo/bin:${System.getenv("PATH")}")
            // Either would silently replace the flags in .cargo/config.toml.
            environment.remove("RUSTFLAGS")
            environment.remove("CARGO_ENCODED_RUSTFLAGS")
            val variable = name.replace('-', '_')
            val compiler = compilers.resolve("${driver.get()}-clang").path
            environment("CARGO_TARGET_${variable.uppercase()}_LINKER", compiler)
            // The encryption contains C code.
            environment("CC_$variable", compiler)
            environment("AR_$variable", compilers.resolve("llvm-ar").path)
            // The same names on every computer, so that others can build the same file. The real ones also
            // say who has built it. These flags are added to those in .cargo/config.toml.
            val cargo = System.getenv("CARGO_HOME") ?: "${System.getProperty("user.home")}/.cargo"
            val names = listOf(workspace.get().asFile.canonicalPath to "/freight", cargo to "/cargo", ndk.get().asFile.path to "/ndk")
            // The C compiler gets its flags as one text, so a folder with a space in its name can't be in there.
            environment("CFLAGS_$variable", names.filter { ' ' !in it.first }.joinToString(" ") { (from, to) -> "-ffile-prefix-map=$from=$to" })
            val flags = names.joinToString { (from, to) -> "\"--remap-path-prefix=$from=$to\"" }
            commandLine(
                "cargo", "--config", "target.$name.rustflags=[$flags]",
                "rustc", "--locked", "--package", "ferry-android", "--lib", "--crate-type", "cdylib",
                "--profile", "android", "--target", name, "--target-dir", work.get().asFile.path,
            )
        }
        val folder = libraries.get().asFile.resolve(abi.get()).apply { mkdirs() }
        work.get().asFile.resolve("$name/android/libferry_android.so")
            .copyTo(folder.resolve("libferry_android.so"), overwrite = true)
    }
}

/** Writes the Kotlin code that calls the library. */
abstract class WriteBindings : DefaultTask() {
    @get:Inject abstract val exec: ExecOperations
    @get:InputDirectory @get:PathSensitive(PathSensitivity.RELATIVE) abstract val libraries: DirectoryProperty
    @get:InputFile @get:PathSensitive(PathSensitivity.NONE) abstract val settings: RegularFileProperty
    @get:Internal abstract val workspace: DirectoryProperty
    @get:Internal abstract val work: DirectoryProperty
    @get:OutputDirectory abstract val kotlin: DirectoryProperty

    @TaskAction
    fun write() {
        val library = libraries.get().asFile.walk().first { it.extension == "so" }
        kotlin.get().asFile.deleteRecursively()
        exec.exec {
            workingDir = workspace.get().asFile
            environment("PATH", "${System.getProperty("user.home")}/.cargo/bin:${System.getenv("PATH")}")
            commandLine(
                "cargo", "run", "--locked", "--quiet", "--package", "ferry-android", "--features", "bindgen",
                "--bin", "uniffi-bindgen-kotlin", "--target-dir", work.get().asFile.path, "--",
                "generate", library.path, "--language", "kotlin", "--config", "android/ffi/uniffi.toml", "--no-format", "--out-dir", kotlin.get().asFile.path,
            )
        }
    }
}

val rustSources = repository.asFileTree.matching {
    include("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml")
    include("core/Cargo.toml", "core/src/**", "android/ffi/**")
    include("link/Cargo.toml", "link/src/**", "messages/Cargo.toml", "messages/src/**")
}

androidComponents {
    val ndkFolder = sdkComponents.ndkDirectory
    val api = 30
    val rust = processors.associateWith { processor ->
        tasks.register<BuildRust>("buildRust${processor.name}") {
            target = processor.rust
            abi = processor.abi
            driver = "${processor.driver}$api"
            sources.from(rustSources)
            workspace = repository
            ndk = ndkFolder
            ndkVersion = android.ndkVersion
            // One each, so that they don't wait for each other. Cargo doesn't notice another NDK.
            work = layout.buildDirectory.dir("cargo/${android.ndkVersion}/${processor.abi}")
            libraries = layout.buildDirectory.dir("generated/rust/${processor.abi}")
        }
    }
    val bindings = tasks.register<WriteBindings>("writeBindings") {
        libraries = rust.values.first().flatMap { it.libraries }
        settings = repository.file("android/ffi/uniffi.toml")
        workspace = repository
        work = layout.buildDirectory.dir("cargo/host")
        kotlin = layout.buildDirectory.dir("generated/bindings")
    }
    onVariants { variant ->
        rust.values.forEach { variant.sources.jniLibs?.addGeneratedSourceDirectory(it, BuildRust::libraries) }
        variant.sources.kotlin?.addGeneratedSourceDirectory(bindings, WriteBindings::kotlin)

        // Libraries can add permissions, and parts that other apps can reach, without a word.
        val check = tasks.register<CheckManifest>("checkManifest${variant.name.replaceFirstChar(Char::uppercase)}") {
            manifest = variant.artifacts.get(com.android.build.api.artifact.SingleArtifact.MERGED_MANIFEST)
            expected = layout.projectDirectory.file("permissions.txt")
            applicationId = variant.applicationId
        }
        if (variant.name == "release") {
            val libraryNames = variant.runtimeConfiguration.incoming.resolutionResult.rootComponent.map(::names)
            tasks.register<Libraries>("writeLibraries") {
                found = libraryNames
                list = layout.projectDirectory.file("libraries.txt")
                write = true
            }
            val libraries = tasks.register<Libraries>("checkLibraries") {
                found = libraryNames
                list = layout.projectDirectory.file("libraries.txt")
                write = false
            }
            tasks.named("check") { dependsOn(check, libraries) }
        }
    }
}

/** Everything below a component, with versions. */
fun names(root: ResolvedComponentResult): List<String> {
    val seen = mutableSetOf<ResolvedComponentResult>()
    fun visit(component: ResolvedComponentResult) {
        if (!seen.add(component)) return
        component.dependencies.filterIsInstance<ResolvedDependencyResult>().forEach { visit(it.selected) }
    }
    visit(root)
    return seen.mapNotNull { (it.id as? ModuleComponentIdentifier)?.displayName }
}

/** Writes or compares libraries.txt, from which scripts/licenses.py makes the list of licences. */
abstract class Libraries : DefaultTask() {
    @get:Input abstract val found: ListProperty<String>
    @get:Internal abstract val list: RegularFileProperty
    @get:Input abstract val write: Property<Boolean>

    @TaskAction
    fun compare() {
        val text = found.get().distinct().sorted().joinToString("\n", postfix = "\n")
        val file = list.get().asFile
        if (write.get()) {
            file.writeText(text)
        } else if (!file.exists() || file.readText() != text) {
            throw GradleException(
                "The app has other libraries than libraries.txt. Run ./gradlew :app:writeLibraries, " +
                    "then python3 -I scripts/licenses.py.",
            )
        }
    }
}

/** Compares the finished manifest with permissions.txt. */
abstract class CheckManifest : DefaultTask() {
    @get:InputFile @get:PathSensitive(PathSensitivity.NONE) abstract val manifest: RegularFileProperty
    @get:InputFile @get:PathSensitive(PathSensitivity.NONE) abstract val expected: RegularFileProperty
    @get:Input abstract val applicationId: Property<String>

    @TaskAction
    fun check() {
        val space = "http://schemas.android.com/apk/res/android"
        val document = javax.xml.parsers.DocumentBuilderFactory.newInstance().apply { isNamespaceAware = true }
            .newDocumentBuilder().parse(manifest.get().asFile)
        fun all(tag: String) = document.getElementsByTagName(tag)
            .let { list -> (0 until list.length).map { list.item(it) as org.w3c.dom.Element } }
        fun org.w3c.dom.Element.value(name: String) = getAttributeNS(space, name)
        val found = buildList {
            for (tag in listOf("permission", "uses-permission", "uses-permission-sdk-23")) {
                all(tag).forEach { add("$tag ${it.value("name")} ${it.value("protectionLevel")}".trim()) }
            }
            for (tag in listOf("activity", "activity-alias", "service", "receiver", "provider")) {
                all(tag).filter { it.value("exported") == "true" }
                    .forEach { add("exported $tag ${it.value("name")} ${it.value("permission")}".trim()) }
            }
            val application = all("application").single()
            add("allowBackup ${application.value("allowBackup")}")
            add("debuggable ${application.value("debuggable").ifEmpty { "false" }}")
            add("usesCleartextTraffic ${application.value("usesCleartextTraffic")}")
            // With this, Android ignores the line above.
            add("networkSecurityConfig ${application.value("networkSecurityConfig").ifEmpty { "none" }}")
        }.map { it.replace(applicationId.get(), "\${applicationId}") }.sorted()
        val wanted = expected.get().asFile.readLines().filter { it.isNotBlank() && !it.startsWith("#") }.sorted()
        if (found != wanted) {
            throw GradleException(
                "The manifest and app/permissions.txt differ.\n" +
                    "Only in the app: ${found - wanted.toSet()}\nOnly in the list: ${wanted - found.toSet()}",
            )
        }
    }
}
