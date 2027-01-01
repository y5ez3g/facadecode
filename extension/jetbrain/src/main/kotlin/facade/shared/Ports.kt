package facade.shared

/** JB-34, JB-52. The IDE displays the event and reason separately. The log keeps the full diagnostic. */
internal class Notice(
    val title: String,
    val text: String,
    val logText: String = text,
    val level: Level = Level.ERROR,
    val actions: List<Action> = emptyList()
) {
    enum class Level { ERROR, WARNING, INFORMATION }
    class Action(val title: String, val run: () -> Unit)
}

/** Tells the person something they did not ask for. */
internal fun interface Notices {
    fun show(notice: Notice)
}

/** JB-34. The IDE's log. It never holds an environment, terminal input or terminal output. */
internal fun interface Log {
    fun write(line: String)
}

/** Runs a job on the event thread, unless the project or its tool window has closed by then. */
internal fun interface Post {
    fun run(job: () -> Unit)
}
