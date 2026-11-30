package app.term.one

import android.system.ErrnoException
import android.system.Os
import java.io.File

// Links in the home folder to the places outside it, so ~/usr and ~/tmp work without typing the
// full path of the app. A real file or folder with the same name is never touched.
object HomeLinks {

    fun sync(paths: TermPaths) {
        val root = paths.prefix.parentFile ?: return
        val files = root.parentFile ?: return
        val home = File(root, "home")
        link(home, "usr", paths.prefix)
        link(home, "tmp", File(files, "temp"))
    }

    private fun link(home: File, name: String, target: File) {
        if (!home.isDirectory) {
            return
        }
        target.mkdirs()
        val path = File(home, name)
        try {
            if (Os.readlink(path.path) == target.path) {
                return
            }
            // A link to somewhere else, for example after a restore on another device.
            path.delete()
        } catch (e: ErrnoException) {
            // Not a link: either it is missing or it is a real file or folder.
            if (path.exists()) {
                return
            }
        }
        try {
            Os.symlink(target.path, path.path)
        } catch (e: ErrnoException) {
            // The link is a convenience; the shell works without it.
        }
    }
}