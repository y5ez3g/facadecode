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
    }
    testImplementation("junit:junit:4.13.2")
    testImplementation("com.google.code.gson:gson:2.11.0")
    testImplementation(kotlin("stdlib"))
}

kotlin { jvmToolchain(21) }

intellijPlatform {
    buildSearchableOptions = false
    pluginConfiguration {
        ideaVersion {
            sinceBuild = "252"
            untilBuild = provider { null }
        }
    }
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
    inputs.files("../test/fakeCli.ts", "../test/filter.json", "../vscode/package.json")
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
