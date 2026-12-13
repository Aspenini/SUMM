package dev.summ.android.ui

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.view.isVisible
import androidx.core.widget.doAfterTextChanged
import androidx.fragment.app.Fragment
import androidx.recyclerview.widget.LinearLayoutManager
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import dev.summ.android.Refreshable
import dev.summ.android.SummApplication
import dev.summ.android.databinding.FragmentListBinding
import dev.summ.android.engine
import dev.summ.android.fmtBytes
import dev.summ.android.fmtDate
import dev.summ.android.io
import dev.summ.android.snack
import dev.summ.core.ConflictView
import dev.summ.core.EngineEvent
import dev.summ.core.FileState
import dev.summ.core.InstalledModView
import dev.summ.engine.UnmanagedEntry
import java.io.File

class ModsFragment : Fragment(), Refreshable {
    private var _b: FragmentListBinding? = null
    private val b get() = _b!!
    private val adapter = CardAdapter()
    private var mods: List<InstalledModView> = emptyList()
    private var conflicts: List<ConflictView> = emptyList()
    private var unmanaged: List<UnmanagedEntry> = emptyList()
    private var filter = ""
    private val listener: (EngineEvent) -> Unit = { if (it is EngineEvent.LibraryChanged) refresh() }

    private val pickArchive = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri -> uri?.let { installFrom(it) } }

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _b = FragmentListBinding.inflate(inflater, container, false)
        return b.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        b.toolbar.title = "Installed Mods"
        b.list.layoutManager = LinearLayoutManager(requireContext())
        b.list.adapter = adapter
        b.refresh.setOnRefreshListener { refresh() }
        val field = TextInputLayout(requireContext()).apply {
            hint = getString(dev.summ.android.R.string.filter_hint)
            addView(TextInputEditText(context).apply { maxLines = 1; doAfterTextChanged { filter = it?.toString().orEmpty().lowercase(); show() } })
        }
        b.header.addView(field)
        b.toolbar.menu.add("Install from file").setOnMenuItemClickListener { pickArchive.launch(arrayOf("application/zip", "application/x-7z-compressed", "application/vnd.rar", "application/x-rar-compressed", "application/octet-stream")); true }
        b.toolbar.menu.add("Check for updates").setOnMenuItemClickListener {
            io(b.root, { engine.checkUpdates() }) { n -> b.root.snack(if (n == 0u) "All GameBanana mods are up to date" else "$n update(s) available"); refresh() }
            true
        }
        b.toolbar.menu.add("Find manual installs").setOnMenuItemClickListener {
            io(b.root, { engine.scanUnmanaged() }) { u -> unmanaged = u; if (u.isEmpty()) b.root.snack("No manually installed mods found"); show() }
            true
        }
        SummApplication.instance.addListener(listener)
        refresh()
    }

    override fun onDestroyView() {
        SummApplication.instance.removeListener(listener)
        _b = null
        super.onDestroyView()
    }

    override fun refresh() {
        val bb = _b ?: return
        if (engine.setupState().emulator == null) {
            bb.empty.text = getString(dev.summ.android.R.string.no_emulator)
            bb.empty.isVisible = true
            bb.refresh.isRefreshing = false
            return
        }
        io(bb.root, { engine.mods() to runCatching { engine.conflicts() }.getOrDefault(emptyList()) }) { (m, c) ->
            mods = m; conflicts = c
            show()
        }
    }

    private fun show() {
        val bb = _b ?: return
        bb.refresh.isRefreshing = false
        val items = ArrayList<CardItem>()
        if (conflicts.isNotEmpty()) {
            items += CardItem("conflicts", "${conflicts.size} conflict(s)", detail = conflicts.take(8).joinToString("\n") { "${it.subject} — ${it.mods.joinToString(", ")} ${it.explanation}" }, highlight = true)
        }
        unmanaged.forEach { u ->
            items += CardItem("u${u.path}", u.path, subtitle = "Installed manually · ${u.fileCount} files · ${fmtBytes(u.bytes)}", actions = listOf(CardAction("Add to library") {
                io(bb.root, { engine.adopt(u.path, null) }) { unmanaged = unmanaged - u; bb.root.snack("Added to the library"); refresh() }
            }))
        }
        mods.filter { filter.isEmpty() || it.name.lowercase().contains(filter) }.sortedBy { it.name.lowercase() }.forEach { m ->
            items += CardItem(
                id = m.id,
                title = m.name,
                subtitle = "${m.kind.name.lowercase().replace('_', ' ')} · ${m.fileCount} files · ${fmtBytes(m.totalBytes)}${m.version?.let { " · $it" } ?: ""}",
                detail = m.issues.joinToString("; ").ifEmpty { null },
                badge = if (m.updateAvailable) "Update" else null,
                toggle = m.enabled,
                onToggle = { v -> io(bb.root, { engine.setModEnabled(m.id, v) }) { w -> w.firstOrNull()?.let { bb.root.snack(it) }; refresh() } },
                onClick = { details(m) },
            )
        }
        adapter.submitList(items)
        bb.empty.isVisible = mods.isEmpty()
        bb.empty.text = "No mods installed yet. Find mods in Discover or install an archive from a file."
    }

    private fun details(m: InstalledModView) {
        val msg = buildString {
            append("${m.kind.name.lowercase()} from ${m.origin.name.lowercase().replace('_', ' ')}\nInstalled ${fmtDate(m.installedAt)} · updated ${fmtDate(m.updatedAt)}")
            if (m.arcFolders.isNotEmpty()) append("\nFolders: ${m.arcFolders.joinToString(", ")}")
            m.issues.forEach { append("\n⚠ $it") }
            m.notes?.let { append("\n\n$it") }
        }
        val ctx = requireContext()
        val body = android.widget.LinearLayout(ctx).apply {
            orientation = android.widget.LinearLayout.VERTICAL
            val pad = (20 * resources.displayMetrics.density).toInt()
            setPadding(pad, pad / 2, pad, 0)
        }
        val page = Page(body)
        page.text(msg)
        var dialog: androidx.appcompat.app.AlertDialog? = null
        fun act(label: String, primary: Boolean = false, danger: Boolean = false, run: () -> Unit) =
            CardAction(label, primary = primary, danger = danger) { dialog?.dismiss(); run() }
        val actions = ArrayList<CardAction>()
        if (m.updateAvailable) actions += act("Download update", primary = true) { io(b.root, { engine.downloadUpdate(m.id) }) { x -> b.root.snack("Downloading ${x.fileName}") } }
        actions += act("Verify files") {
            io(b.root, { engine.modFiles(m.id, true) }) { f ->
                val bad = f.count { it.state == FileState.MISSING || it.state == FileState.MODIFIED }
                b.root.snack(if (bad == 0) "All files are intact" else "$bad file(s) missing or changed — reinstall the mod")
            }
        }
        m.gbModId?.let { id -> actions += act("GameBanana page") { startActivity(Intent(ctx, ModDetailActivity::class.java).putExtra(ModDetailActivity.EXTRA_ID, id.toLong())) } }
        actions += act("Uninstall", danger = true) {
            MaterialAlertDialogBuilder(ctx).setTitle("Uninstall ${m.name}?")
                .setMessage("Its files are removed from the SD card. Files of other mods it had replaced are restored.")
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Uninstall") { _, _ -> io(b.root, { engine.uninstallMod(m.id) }) { w -> b.root.snack(if (w.isEmpty()) "Uninstalled" else "Uninstalled. ${w.joinToString(" ")}"); refresh() } }
                .show()
        }
        page.buttons(*actions.toTypedArray())
        dialog = MaterialAlertDialogBuilder(ctx).setTitle(m.name)
            .setView(android.widget.ScrollView(ctx).apply { addView(body) })
            .setNegativeButton("Close", null).show()
    }

    /** Copies the picked archive into the cache (the engine reads local files), then plans. */
    private fun installFrom(uri: Uri) {
        val ctx = requireContext()
        io(b.root, {
            val name = ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c -> if (c.moveToFirst()) c.getString(0) else null } ?: "archive.zip"
            val safe = name.replace(Regex("[^A-Za-z0-9 ._()-]"), "_").take(120)
            val dir = File(ctx.cacheDir, "imports").apply { mkdirs() }
            dir.listFiles()?.forEach { it.delete() }
            val dest = File(dir, safe)
            ctx.contentResolver.openInputStream(uri)!!.use { input -> dest.outputStream().use { input.copyTo(it) } }
            engine.planLocal(dest.absolutePath, null)
        }) { plan -> InstallPlanActivity.start(ctx, plan) }
    }
}
