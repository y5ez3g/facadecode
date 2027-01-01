package facade.panel.model

import com.google.gson.Gson
import facade.framework.Folder
import facade.framework.LocationKind
import facade.framework.LocationRecord
import facade.launch.Catalog
import facade.pickers.Choice
import facade.shared.Words
import facade.workspace.FilterMode
import facade.workspace.Storage
import facade.workspace.ViewPreferences
import facade.workspace.WorkspaceStore
import org.junit.Assert.assertEquals
import org.junit.Test
import java.io.File
import java.util.Locale

class SharedFilterTest {
    private data class Case(val name: String, val toggle: List<String>, val search: String?,
                            val checked: List<String>, val accept: Boolean)

    private class Preferences : Storage {
        val writes = mutableListOf<String>()
        override fun read() = writes.lastOrNull()
        override fun write(value: String) { writes.add(value) }
    }

    // Count a confirmation even when the scope is already Auto and the store can skip the write.
    private class RecordingView(private val store: WorkspaceStore) : ViewPreferences by store {
        var confirmations = 0
        override fun saveFilter(mode: FilterMode, places: List<Folder>) {
            confirmations++
            store.saveFilter(mode, places)
        }
    }

    @Test fun `JB-10 PICK-9 PICK-10 the editors agree on checked targets and when to apply them`() {
        val cases = Gson().fromJson(File("../test/filter.json").readText(), Array<Case>::class.java)
        val folders = listOf(Folder("here", "/shop"), Folder("devbox", "/work/api"))
        val catalog = Catalog("/shop").apply {
            connected("here")
            remember(listOf(LocationRecord(folders.first(), LocationKind.MAIN)))
        }
        val rows = filterRows(catalog, folders, Words(Locale.ENGLISH))
        val choices = rows.associate { it.label.name to it.repository }
        for (example in cases) {
            val storage = Preferences()
            val view = RecordingView(WorkspaceStore(storage, hasProject = true))
            val draft = FilterDraft(view, catalog)
            for (label in example.toggle) when (label) {
                "All" -> draft.toggle(FilterMode.ALL)
                "Auto" -> draft.toggle(FilterMode.AUTO)
                else -> draft.toggle(choices.getValue(label))
            }
            example.search?.let { query ->
                val found = rows.map { row ->
                    Choice(row.repository, row.label.name, group = row.group, search = row.search, folder = row.repository.main) {}
                }.filter { it.matches(query) }
                assertEquals(example.name, listOf(folders.last()), found.map { it.folder })
                draft.refresh()
            }
            val mode = when (example.checked.first()) {
                "All" -> FilterMode.ALL
                "Auto" -> FilterMode.AUTO
                else -> FilterMode.PLACES
            }
            val places = if (mode == FilterMode.PLACES) example.checked.map { choices.getValue(it).main } else emptyList()
            assertEquals(example.name, mode, draft.mode)
            assertEquals(example.name, places, draft.repositories.map { it.main })
            assertEquals(example.name, 0, view.confirmations)
            assertEquals(example.name, 0, storage.writes.size)
            if (example.accept) repeat(2) { draft.apply() }
            assertEquals(example.name, if (example.accept) 1 else 0, view.confirmations)
            assertEquals(example.name, if (example.accept && mode != FilterMode.AUTO) 1 else 0, storage.writes.size)
            val reopened = WorkspaceStore(storage, hasProject = true)
            assertEquals(example.name, if (example.accept) mode else FilterMode.AUTO, reopened.mode)
            assertEquals(example.name, if (example.accept) places else emptyList(), reopened.places)
        }
    }
}
