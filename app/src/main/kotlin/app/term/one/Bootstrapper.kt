package app.term.one

import android.content.Context
import android.os.Build
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

class BootstrapException(message: String, cause: Throwable? = null) : Exception(message, cause)

// Installs the base system that is embedded in the app: one static busybox and a link for every
// applet. Nothing is downloaded.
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
        val abi = pickAbi()
        paths.ensureDirectories()

        progress.onProgress("Reading the boot files", -1)
        val binary = readAsset("boot/$abi/busybox")
        val applets = readAsset("boot/$abi/applets.txt")
            .toString(Charsets.UTF_8)
            .lineSequence()
            .map { it.trim() }
            .filter { it.isNotEmpty() && it != "busybox" }
            .distinct()
            .toList()
        if (applets.isEmpty()) {
            throw BootstrapException("The list of applets is empty")
        }

        progress.onProgress("Installing busybox", 20)
        deleteTree(paths.stagingPrefix)
        val bin = File(paths.stagingPrefix, "bin")
        if (!bin.mkdirs()) {
            throw BootstrapException("Unable to create $bin")
        }
        for (dir in listOf("etc", "lib", "share", "tmp", "var/tmp")) {
            File(paths.stagingPrefix, dir).mkdirs()
        }
        val busybox = File(bin, "busybox")
        busybox.writeBytes(binary)
        Os.chmod(busybox.path, EXEC_MODE)

        progress.onProgress("Linking the applets", 50)
        for (name in applets) {
            if (!NAME.matches(name)) {
                throw BootstrapException("Invalid applet name: $name")
            }
            Os.symlink("busybox", File(bin, name).path)
        }

        progress.onProgress("Checking busybox", 80)
        check(busybox)

        progress.onProgress("Activating", 95)
        paths.bootstrapMarker.delete()
        deleteTree(paths.prefix)
        if (!paths.stagingPrefix.renameTo(paths.prefix)) {
            throw BootstrapException("Unable to move the new prefix into place")
        }
        paths.bootstrapMarker.writeText("kind=boot\nabi=$abi\ninstalled=${System.currentTimeMillis()}\n")
        progress.onProgress("Done", 100)
    }

    private fun pickAbi(): String {
        for (abi in Build.SUPPORTED_ABIS) {
            if (abi == "arm64-v8a" || abi == "armeabi-v7a" || abi == "x86_64") {
                return abi
            }
        }
        throw BootstrapException("Unsupported CPU architecture: ${Build.SUPPORTED_ABIS.joinToString()}")
    }

    private fun readAsset(path: String): ByteArray = try {
        context.assets.open(path).use { it.readBytes() }
    } catch (e: IOException) {
        throw BootstrapException(
            "This build does not contain the boot files ($path). Run scripts/boot.sh fetch and build again.",
            e
        )
    }

    // Runs busybox once, before it is put in place. This also shows early when the device refuses
    // to run programs from the app storage.
    private fun check(busybox: File) {
        val process = try {
            ProcessBuilder(busybox.path, "sh", "-c", "echo ok").redirectErrorStream(true).start()
        } catch (e: IOException) {
            throw BootstrapException("This device refuses to run programs from the app storage: ${e.message}", e)
        }
        if (!process.waitFor(10, TimeUnit.SECONDS)) {
            process.destroyForcibly()
            throw BootstrapException("busybox did not answer")
        }
        val output = process.inputStream.bufferedReader().readText().trim()
        if (process.exitValue() != 0 || output != "ok") {
            throw BootstrapException("busybox does not run on this device (exit code ${process.exitValue()}): $output")
        }
    }

    // Deletes a tree without following symbolic links.
    private fun deleteTree(file: File) {
        val mode = try {
            Os.lstat(file.path).st_mode
        } catch (e: ErrnoException) {
            return
        }
        if (OsConstants.S_ISDIR(mode)) {
            file.list()?.forEach { deleteTree(File(file, it)) }
        }
        file.delete()
    }

    private companion object {
        val EXEC_MODE = "755".toInt(8)
        val NAME = Regex("^[A-Za-z0-9._+\\[\\]-]+$")
    }
}