package app.term.one

import android.content.Context
import android.os.Build
import android.system.ErrnoException
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

// report is the whole log of the installation; the screen shows it and it is saved in bootstrap.log.
class BootstrapException(
    message: String,
    val report: String = "",
    cause: Throwable? = null
) : Exception(message, cause)

// Installs the base system. The app only brings tn; tn downloads everything else from the TP
// repository, in the same way as it installs any other package.
class Bootstrapper(private val context: Context, private val paths: TermPaths) {

    interface Progress {
        fun onProgress(stage: String, percent: Int)
    }

    fun install(progress: Progress) {
        val log = StringBuilder()
        try {
            perform(progress, log)
        } catch (e: BootstrapException) {
            save(log)
            throw BootstrapException(e.message ?: "unknown error", log.toString(), e)
        } catch (e: IOException) {
            log.appendLine("I/O error: ${e.message}")
            save(log)
            throw BootstrapException(e.message ?: "I/O error", log.toString(), e)
        } catch (e: ErrnoException) {
            log.appendLine("System error: ${e.message}")
            save(log)
            throw BootstrapException("System error: ${e.message}", log.toString(), e)
        }
        save(log)
    }

    private fun save(log: StringBuilder) {
        val files = paths.prefix.parentFile?.parentFile ?: return
        try {
            File(files, "bootstrap.log").writeText(log.toString())
        } catch (e: IOException) {
            // The log is a convenience; the screen shows it as well.
        }
    }

    private fun perform(progress: Progress, log: StringBuilder) {
        progress.onProgress("Preparing", -1)
        val root = paths.prefix.parentFile ?: throw BootstrapException("Unable to find the root folder")
        val files = root.parentFile ?: throw BootstrapException("Unable to find the files folder")
        val home = File(root, "home")
        val temp = File(files, "temp")
        val folders = listOf(
            paths.prefix,
            File(paths.prefix, "bin"),
            File(paths.prefix, "etc"),
            File(paths.prefix, "lib"),
            File(paths.prefix, "share"),
            File(paths.prefix, "tmp"),
            File(paths.prefix, "var/tmp"),
            home,
            temp
        )
        for (folder in folders) {
            if (!folder.isDirectory && !folder.mkdirs()) {
                throw BootstrapException("Unable to create $folder")
            }
        }
        log.appendLine("${paths.appId} on ${Build.SUPPORTED_ABIS.joinToString()}")

        TermScripts.installForBootstrap(context, paths)
        val tn = File(paths.bin, "tn")
        if (!tn.canExecute()) {
            throw BootstrapException(
                "This build has no tn for your CPU (${Build.SUPPORTED_ABIS.joinToString()})"
            )
        }

        progress.onProgress("Fetching the package lists", -1)
        try {
            runTn(tn, listOf("gp:update"), home, temp, log) { }
        } catch (e: BootstrapException) {
            throw BootstrapException("The package lists could not be fetched:\n${e.message}")
        }

        // A package that cannot be installed does not stop the others. bash is the only one
        // that is required.
        val failed = linkedMapOf<String, String>()
        for ((index, name) in BASE.withIndex()) {
            val percent = index * 100 / BASE.size
            progress.onProgress("Installing $name", percent)
            try {
                runTn(tn, listOf("$name:install", "-y"), home, temp, log) { line ->
                    if (line.startsWith("[")) {
                        progress.onProgress(line.take(60), percent)
                    }
                }
            } catch (e: BootstrapException) {
                failed[name] = e.message ?: "unknown error"
            }
        }
        log.appendLine("failed: ${failed.keys.joinToString(", ").ifEmpty { "none" }}")

        if (!paths.bash.canExecute()) {
            progress.onProgress("Checking the repository", -1)
            val available = availableNames(tn, home, temp, log)
            val lines = mutableListOf("bash could not be installed:", failed["bash"] ?: "bash is not installed")
            if (available != null) {
                val missing = BASE.filter { it !in available }
                if (missing.isNotEmpty()) {
                    lines.add("Not in the repository: ${missing.joinToString(", ")}")
                }
            }
            val others = failed.keys.filter { it != "bash" }
            if (others.isNotEmpty()) {
                lines.add("Also failed: ${others.joinToString(", ")}")
            }
            throw BootstrapException(lines.joinToString("\n"))
        }

        progress.onProgress("Done", 100)
        paths.bootstrapMarker.writeText(
            "kind=tn\ninstalled=${System.currentTimeMillis()}\nfailed=${failed.keys.joinToString(",")}\n"
        )
    }

    // The names of all packages in the active repositories, or null when tn cannot tell.
    private fun availableNames(tn: File, home: File, temp: File, log: StringBuilder): Set<String>? = try {
        runTn(tn, listOf("gp:available"), home, temp, log) { }
            .mapNotNull { line -> line.substringBefore(' ').takeIf { NAME.matches(it) } }
            .toSet()
    } catch (e: BootstrapException) {
        null
    }

    private fun runTn(
        tn: File,
        args: List<String>,
        home: File,
        temp: File,
        log: StringBuilder,
        onLine: (String) -> Unit
    ): List<String> {
        log.appendLine("$ tn ${args.joinToString(" ")}")
        val builder = ProcessBuilder(listOf(tn.path) + args)
        builder.directory(home)
        builder.redirectErrorStream(true)
        val env = builder.environment()
        env["PREFIX"] = paths.prefix.path
        env["HOME"] = home.path
        env["TMPDIR"] = temp.path
        env["TERM_APP_ID"] = paths.appId
        env["TN_ASCII"] = "1"
        env["PATH"] = "${paths.bin.path}:/system/bin"

        val process = try {
            builder.start()
        } catch (e: IOException) {
            log.appendLine("  could not start: ${e.message}")
            throw BootstrapException("Unable to start tn: ${e.message}", "", e)
        }
        val lines = mutableListOf<String>()
        process.inputStream.bufferedReader().forEachLine { line ->
            val clean = line.trim()
            if (clean.isNotEmpty()) {
                lines.add(clean.take(300))
                log.appendLine("  ${clean.take(300)}")
                onLine(clean)
            }
        }
        if (!process.waitFor(30, TimeUnit.MINUTES)) {
            process.destroyForcibly()
            log.appendLine("  timeout")
            throw BootstrapException("tn did not finish in time")
        }
        val code = process.exitValue()
        log.appendLine("  exit code $code")
        if (code != 0) {
            val reason = if (code > 128) "tn was stopped by signal ${code - 128}" else "tn exited with code $code"
            val tail = lines.takeLast(3).joinToString("\n") { it.removePrefix("x ") }
            throw BootstrapException(tail.ifEmpty { reason })
        }
        return lines
    }

    private companion object {
        val NAME = Regex("^[a-z0-9][a-z0-9+.-]*$")

        // Order matters a little: bash first, then what the user reaches for most.
        val BASE = listOf(
            "bash", "ncurses", "coreutils", "tar", "zlib", "bzip2", "xz-utils",
            "openssl", "ca-certificates", "curl", "wget"
        )
    }
}