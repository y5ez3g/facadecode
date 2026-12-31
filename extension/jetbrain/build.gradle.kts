import org.jetbrains.intellij.platform.gradle.tasks.VerifyPluginTask.FailureLevel

plugins {
    kotlin("jvm") version "2.1.20"
    id("org.jetbrains.intellij.platform") version "2.7.2"
}

group = "com.facadecode"
version = "0.0.1"

repositories {
    mavenCentral()
    intellijPlatform { defaultRepositories() }
}

dependencies {
    intellijPlatform {
        val home = providers.environmentVariable("IDEA_HOME").orNull
        if (home == null) intellijIdeaCommunity("2025.2.4") else local(home)
        bundledPlugin("org.jetbrains.plugins.terminal")
        bundledPlugin("com.intellij.modules.json")
        pluginVerifier()
    }
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.ow2.asm:asm-commons:9.8")
    testImplementation("com.google.code.gson:gson:2.11.0")
    testImplementation(kotlin("stdlib"))
}

kotlin { jvmToolchain(21) }

// JB-44. The IDE and JetBrains Marketplace show the changelog's section of this version as the change notes.
val notes = providers.fileContents(layout.projectDirectory.file("CHANGELOG.md")).asText.map { text ->
    val section = requireNotNull(Regex("""(?ms)^## \Q$version\E\n(.*?)(?=^## |\z)""").find(text)) { "CHANGELOG.md has no section $version" }
    section.groupValues[1].trim().removePrefix("- ").split("\n- ").joinToString("", "<ul>", "</ul>") { entry ->
        "<li>" + entry.replace(Regex("\\s+"), " ").replace("&", "&amp;").replace("<", "&lt;")
            .replace(Regex("""\*\*(.+?)\*\*"""), "<b>$1</b>") + "</li>"
    }
}

intellijPlatform {
    buildSearchableOptions = false
    pluginConfiguration {
        changeNotes = notes
        ideaVersion {
            sinceBuild = "252"
            untilBuild = provider { null }
        }
    }
    pluginVerification {
        failureLevel = listOf(FailureLevel.COMPATIBILITY_PROBLEMS, FailureLevel.INTERNAL_API_USAGES,
            FailureLevel.MISSING_DEPENDENCIES)
        // JB-42. Both IDEs load the plugin, but the verifier reports com.intellij.modules.os.unix as missing in them.
        freeArgs = listOf("-ignore-os-arch")
    }
}

// The ZIP that verifyPlugin and ideTest check. FACADE_PLUGIN_ZIP names one that was packaged before, so that CI tests
// exactly the file that a release publishes.
val archive: Provider<RegularFile> = layout.file(providers.environmentVariable("FACADE_PLUGIN_ZIP").map(::File))
    .orElse(tasks.buildPlugin.flatMap { it.archiveFile })

// JB-40. Checks the ZIP against the platform it is built with and, where VERIFY_IDEA names an installed IDE,
// against that one too. This downloads JetBrains' verifier, so `check` does not depend on it.
tasks.verifyPlugin {
    archiveFile = archive
    ides.from(provider { intellijPlatform.platformPath })
    providers.environmentVariable("VERIFY_IDEA").orNull?.let { ides.from(it) }
}

val buildPanel by tasks.registering(Exec::class) {
    inputs.files("build-panel.mjs")
    inputs.files("../ThirdPartyNotices.txt", "../vscode/media/settings.schema.json")
    inputs.dir("compact")
    inputs.dir("src/main/resources")
    inputs.dir("../media")
    inputs.dir("../l10n")
    outputs.dir(layout.buildDirectory.dir("panelResources"))
    commandLine("node", "build-panel.mjs")
}

tasks.processResources {
    from(buildPanel)
    from("..") { include("LICENSE.txt") }
}

// JB-22. Share the release and its verification with the VS Code build. A clean
// plugin checkout needs neither VS Code's node_modules nor its compiled tests.
val stageFramework by tasks.registering(Exec::class) {
    val programs = providers.environmentVariable("FACADE_FRAMEWORK_PROGRAMS").orElse("release")
    inputs.property("programs", programs)
    inputs.property("os", System.getProperty("os.name"))
    inputs.property("arch", System.getProperty("os.arch"))
    inputs.files("../scripts/framework.mjs", "../scripts/native.mjs", "../vscode/package.json")
    outputs.dir("../bin")
    outputs.upToDateWhen { programs.get() == "release" }
    commandLine("node", "--input-type=module", "-e",
        "import { stageFramework } from '../scripts/framework.mjs'; await stageFramework()")
}

// JB-42. A local build carries this computer's programs. A release sets FACADE_PLUGIN_PROGRAMS to a folder with the
// programs of all four targets, each built and tested on a runner of its own.
val gathered = providers.environmentVariable("FACADE_PLUGIN_PROGRAMS")
val programs by tasks.registering(Sync::class) {
    into(layout.buildDirectory.dir("programs"))
    if (gathered.isPresent) from(gathered) else {
        dependsOn(stageFramework)
        val os = if (System.getProperty("os.name").startsWith("Mac")) "darwin" else "linux"
        val cpu = if (System.getProperty("os.arch") == "aarch64") "arm64" else "x64"
        from("../bin") {
            include("facade", "facade-mcp", "VERSION")
            into("$os-$cpu")
        }
    }
}

tasks.prepareSandbox {
    from(programs) {
        into("${rootProject.name}/bin")
        filePermissions { unix("755") }
    }
}

// DEV-29. Every run of the unit tests has a new Facade home, which goes even if a test fails.
val removeTestHome by tasks.registering(Delete::class) { delete(layout.buildDirectory.dir("tmp/test/home")) }

tasks.test {
    dependsOn(stageFramework)
    finalizedBy(removeTestHome)
    inputs.files("../test/fakeCli.ts", "../test/filter.json", "../vscode/package.json", "islands.json",
        "src/main/resources/META-INF/plugin.xml")
    inputs.dir("src/main/kotlin")
    // JB-21. The rules, and what they name outside the sources.
    inputs.files(fileTree("../../docs") { include("framework/**/*.md", "extension/**/*.md") })
    inputs.files(fileTree(".") { include("*.mjs", "src/ideTest/**") }, "../../.github/workflows/jetbrains-check.yml")
    inputs.dir("../bin")
    systemProperty("java.awt.headless", "true")
    val home = temporaryDir.resolve("home")
    environment("FACADE_HOME", home)
    environment("FACADE_AGENT", "")
    doFirst {
        delete(home)
        home.mkdirs()
    }
}

// JB-43. The journeys see the plugin's own types, like the unit tests. In the IDE they are a plugin beside it.
val journeys: SourceSet by sourceSets.creating {
    kotlin.srcDir("src/ideTest/kotlin")
    compileClasspath += sourceSets.main.get().output + sourceSets.main.get().compileClasspath
}
kotlin.target.compilations.run { getByName("journeys").associateWith(getByName("main")) }

// The IntelliJ plugin puts the packaged plugin's descriptor among the resources of every source set.
val journeysJar by tasks.registering(Jar::class) {
    from(journeys.output.classesDirs)
    from("src/ideTest/plugin.xml") { into("META-INF") }
    archiveBaseName = "journeys"
    destinationDirectory = temporaryDir
}

// JB-40, JB-43. Runs the plugin in the IDE it is built with and, where VERIFY_IDEA names an installed one, in that one too.
val ideTest by tasks.registering(Exec::class) {
    dependsOn(journeysJar)
    inputs.file(archive)
    commandLine("node", "ide-test.mjs", archive.get().asFile, journeysJar.get().archiveFile.get().asFile,
        intellijPlatform.platformPath, *listOfNotNull(providers.environmentVariable("VERIFY_IDEA").orNull).toTypedArray())
}

val checkPackage by tasks.registering(Exec::class) {
    val built = tasks.buildPlugin.flatMap { it.archiveFile }
    dependsOn(tasks.buildPlugin)
    inputs.file(built)
    inputs.dir(programs.map { it.destinationDir })
    commandLine("node", "check-package.mjs", built.get().asFile, programs.get().destinationDir,
        *(if (gathered.isPresent) arrayOf("--complete") else emptyArray()))
}

tasks.check { dependsOn(checkPackage) }
