package app.term.one

import android.content.Context
import android.os.Build
import android.system.ErrnoException
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

class BootstrapException(message: String, cause: Throwable? = null) : Exception(message, cause)

// Installs the base system. The app only brings tn; tn downloads everything else from the TP
// repository, in the same way as it installs any other package.
class Bootstrapper(private val context: Context, private val paths: TermPaths) {

    interface Progress {
        fun onProgress(stage: String, percent: Int)
    }

    fun install(progress: Progress) {
        try {
            perform(progress)
        } catch (e: BootstrapException) {
            throw e
        } catch (e: IOException) {
            throw BootstrapException(e.message ?: "I/O error", e)
        } catch (e: ErrnoException) {
            throw BootstrapException("System error: ${e.message}", e)
        }
    }

    private fun perform(progress: Progress) {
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

        TermScripts.installForBootstrap(context, paths)
        val tn = File(paths.bin, "tn")
        if (!tn.canExecute()) {
            throw BootstrapException(
                "This build has no tn for your CPU (${Build.SUPPORTED_ABIS.joinToString()})"
            )
        }

        progress.onProgress("Fetching the package lists", -1)
        runTn(tn, listOf("gp:update"), home, temp) { }

        // A package that cannot be installed does not stop the others. bash is the only one
        // that is required.
        val failed = mutableListOf<String>()
        val reasons = linkedMapOf<String, String>()
        for ((index, name) in BASE.withIndex()) {
            val percent = index * 100 / BASE.size
            progress.onProgress("Installing $name", percent)
            try {
                runTn(tn, listOf("$name:install", "-y"), home, temp) { line ->
                    if (line.startsWith("[")) {
                        progress.onProgress(line.take(60), percent)
                    }
                }
            } catch (e: BootstrapException) {
                failed.add(name)
                reasons[name] = e.message ?: "unknown error"
            }
        }
        if (!paths.bash.canExecute()) {
            val own = reasons["bash"] ?: "bash is not installed"
            val others = reasons.keys.filter { it != "bash" }
            val more = if (others.isEmpty()) "" else "\nAlso failed: ${others.joinToString(", ")}"
            throw BootstrapException("bash could not be installed:\n$own$more")
        }

        progress.onProgress("Done", 100)
        paths.bootstrapMarker.writeText(
            "kind=tn\ninstalled=${System.currentTimeMillis()}\nfailed=${failed.joinToString(",")}\n"
        )
    }

    private fun runTn(tn: File, args: List<String>, home: File, temp: File, onLine: (String) -> Unit) {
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
            throw BootstrapException("Unable to start tn: ${e.message}", e)
        }
        val tail = ArrayDeque<String>()
        process.inputStream.bufferedReader().forEachLine { line ->
            val clean = line.trim()
            if (clean.isNotEmpty()) {
                tail.addLast(clean.removePrefix("x ").take(160))
                if (tail.size > 6) {
                    tail.removeFirst()
                }
                onLine(clean)
            }
        }
        if (!process.waitFor(30, TimeUnit.MINUTES)) {
            process.destroyForcibly()
            throw BootstrapException("tn did not finish in time")
        }
        val code = process.exitValue()
        if (code != 0) {
            val reason = if (code > 128) "tn was stopped by signal ${code - 128}" else "tn exited with code $code"
            throw BootstrapException(tail.toList().takeLast(3).joinToString("\n").ifEmpty { reason })
        }
    }

    private companion object {
        // Order matters a little: bash first, then what the user reaches for most.
        val BASE = listOf(
            "bash", "ncurses", "coreutils", "tar", "zlib", "bzip2", "xz-utils",
            "openssl", "ca-certificates", "curl", "wget"
        )
    }
}