package dev.summ.android.ui

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import androidx.core.view.isVisible
import androidx.fragment.app.Fragment
import androidx.recyclerview.widget.LinearLayoutManager
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import dev.summ.android.Refreshable
import dev.summ.android.SummApplication
import dev.summ.android.databinding.FragmentListBinding
import dev.summ.android.engine
import dev.summ.android.fmtBytes
import dev.summ.android.io
import dev.summ.android.snack
import dev.summ.android.userMessage
import dev.summ.core.EngineEvent
import dev.summ.core.FrameworkCandidate
import dev.summ.core.FrameworkSelection
import dev.summ.core.FrameworkStatus
import dev.summ.core.InstalledState
import dev.summ.core.ResolvedSetup
import dev.summ.core.SetupMode
import dev.summ.core.SupportStatus

fun supportLabel(s: SupportStatus) = when (s) {
    SupportStatus.VERIFIED -> "Verified"
    SupportStatus.REPORTED_WORKING -> "Reported working"
    SupportStatus.EXPERIMENTAL -> "Experimental"
    SupportStatus.INCOMPATIBLE -> "Incompatible"
    SupportStatus.UNKNOWN -> "Unknown"
}

fun supportTone(s: SupportStatus) = when (s) {
    SupportStatus.VERIFIED -> Tone.SUCCESS
    SupportStatus.REPORTED_WORKING -> Tone.INFO
    SupportStatus.EXPERIMENTAL -> Tone.WARNING
    SupportStatus.INCOMPATIBLE -> Tone.DANGER
    SupportStatus.UNKNOWN -> Tone.MUTED
}

fun stateLabel(s: InstalledState) = when (s) {
    InstalledState.NOT_INSTALLED -> "Not installed"
    InstalledState.MANAGED -> "Installed by SUMM"
    InstalledState.UNMANAGED -> "Installed manually"
    InstalledState.PARTIAL -> "Incomplete"
    InstalledState.MODIFIED -> "Changed outside SUMM"
}

/** Framework choice and installation; shared by the Frameworks tab and the setup wizard. */
class FrameworkPicker(private val host: Fragment?, private val activity: androidx.appcompat.app.AppCompatActivity?, private val anchor: () -> View, private val onChanged: () -> Unit) {
    var mode = SetupMode.AUTOMATIC
    val choice = LinkedHashMap<String, String>()
    val extra = ArrayList<String>()
    var resolved: ResolvedSetup? = null
    var status: List<FrameworkStatus> = emptyList()
    var replaceManual = false
    var busy = false
    private val owner get() = host?.viewLifecycleOwner ?: activity!!

    fun load() {
        val m = mode
        val sel = choice.map { FrameworkSelection(it.key, it.value) }
        val ex = extra.toList()
        owner.io(anchor(), { engine.frameworkStatus() to engine.resolveSetup(m, sel, ex) }) { (s, r) -> status = s; resolved = r; onChanged() }
    }

    fun items(ctx: android.content.Context): List<CardItem> {
        val r = resolved ?: return listOf(CardItem("loading", "Checking compatibility…"))
        val out = ArrayList<CardItem>()
        val head = "Smash ${r.gameVersion} · ${r.emulatorBackend} ${r.emulatorVersion ?: "(version unknown)"} · manifest revision ${r.manifestRevision}"
        out += CardItem("head", "Recommended for your setup", subtitle = head,
            detail = (r.blockingIssues.map { "⛔ $it" } + r.warnings.map { "⚠ $it" }).joinToString("\n").ifEmpty { null },
            actions = listOf(
                CardAction(if (mode == SetupMode.AUTOMATIC) "Automatic ✓" else "Automatic") { mode = SetupMode.AUTOMATIC; choice.clear(); extra.clear(); load() },
                CardAction(if (mode == SetupMode.ADVANCED) "Advanced ✓" else "Advanced") { mode = SetupMode.ADVANCED; load() },
            ))
        r.selections.forEach { c ->
            val acts = ArrayList<CardAction>()
            c.evidence.firstOrNull()?.let { url -> acts += CardAction("Evidence") { ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) } }
            if (mode == SetupMode.ADVANCED) {
                val versions = listOf(c) + r.alternatives.filter { it.frameworkId == c.frameworkId && it.version != c.version }
                if (versions.size > 1) acts += CardAction("Version…") { pickVersion(ctx, c, versions) }
                if (!c.recommended) acts += CardAction("Remove", danger = true) { extra.remove(c.frameworkId); choice.remove(c.frameworkId); load() }
            }
            out += CardItem("c${c.frameworkId}", "${c.name} ${c.version}", subtitle = "${c.assetName} · ${fmtBytes(c.size)}",
                detail = (c.notes + listOfNotNull(if (c.sha256 == null) "No pinned checksum — SUMM will not install this release." else null)).joinToString("\n").ifEmpty { null },
                badge = supportLabel(c.status), badgeTone = supportTone(c.status), actions = acts)
        }
        if (mode == SetupMode.ADVANCED) {
            r.alternatives.filter { a -> r.selections.none { it.frameworkId == a.frameworkId } }.distinctBy { it.frameworkId }.forEach { o ->
                out += CardItem("o${o.frameworkId}", "Add ${o.name}", badge = supportLabel(o.status), badgeTone = supportTone(o.status),
                    actions = listOf(CardAction("Add") { if (o.frameworkId !in extra) extra += o.frameworkId; load() }))
            }
        }
        val manual = status.any { it.state == InstalledState.UNMANAGED }
        val storageOk = engine.setupState().storageOk
        val can = r.blockingIssues.isEmpty() && r.selections.isNotEmpty() && storageOk && (!manual || replaceManual) && !busy
        out += CardItem("install", if (busy) "Installing…" else "Install selected frameworks",
            subtitle = if (manual) "Manually installed framework files were found. Replacing them moves them to .summ/replaced (nothing is deleted)." else null,
            toggle = if (manual) replaceManual else null, onToggle = { v -> replaceManual = v; onChanged() },
            actions = listOf(CardAction("Install", primary = true, enabled = can) { install() }))
        return out
    }

    private fun pickVersion(ctx: android.content.Context, c: FrameworkCandidate, versions: List<FrameworkCandidate>) {
        MaterialAlertDialogBuilder(ctx).setTitle(c.name)
            .setItems(versions.map { "${it.version} — ${supportLabel(it.status)}" }.toTypedArray()) { _, i -> choice[c.frameworkId] = versions[i].version; load() }
            .show()
    }

    private fun install() {
        val r = resolved ?: return
        busy = true
        onChanged()
        val replace = replaceManual
        owner.io(anchor(), { engine.installFrameworks(r.selections, replace) }, onError = { e ->
            busy = false; onChanged(); anchor().snack(e.userMessage())
        }) { w ->
            busy = false
            anchor().snack(w.firstOrNull() ?: "Frameworks installed")
            load()
        }
    }
}

class FrameworksFragment : Fragment(), Refreshable {
    private var _b: FragmentListBinding? = null
    private val b get() = _b!!
    private val adapter = CardAdapter()
    private lateinit var picker: FrameworkPicker
    private val listener: (EngineEvent) -> Unit = { e ->
        when (e) {
            is EngineEvent.FrameworksChanged -> refresh()
            is EngineEvent.TaskProgress -> _b?.toolbar?.subtitle = "${e.label}: ${e.message}"
            is EngineEvent.TaskFinished -> _b?.toolbar?.subtitle = null
            else -> {}
        }
    }

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _b = FragmentListBinding.inflate(inflater, container, false)
        return b.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        b.toolbar.title = "Frameworks"
        b.list.layoutManager = LinearLayoutManager(requireContext())
        b.list.adapter = adapter
        b.refresh.setOnRefreshListener { refresh() }
        picker = FrameworkPicker(this, null, { b.root }) { show() }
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
        bb.refresh.isRefreshing = false
        if (engine.setupState().emulator == null) {
            bb.empty.text = getString(dev.summ.android.R.string.no_emulator)
            bb.empty.isVisible = true
            return
        }
        bb.empty.isVisible = false
        picker.load()
    }

    private fun show() {
        val bb = _b ?: return
        val items = ArrayList<CardItem>()
        picker.status.forEach { f ->
            val acts = ArrayList<CardAction>()
            if (f.state == InstalledState.PARTIAL || f.state == InstalledState.MODIFIED) acts += CardAction("Repair") {
                io(bb.root, { engine.repairFramework(f.frameworkId) }) { bb.root.snack("Repaired"); refresh() }
            }
            if (f.state == InstalledState.MANAGED || f.state == InstalledState.PARTIAL || f.state == InstalledState.MODIFIED) acts += CardAction("Uninstall", danger = true) {
                io(bb.root, { engine.uninstallFramework(f.frameworkId) }) { w -> bb.root.snack(w.firstOrNull() ?: "Uninstalled"); refresh() }
            }
            items += CardItem("s${f.frameworkId}", "${f.name}${f.installedVersion?.let { " $it" } ?: ""}", badge = stateLabel(f.state),
                badgeTone = when (f.state) { InstalledState.MANAGED -> Tone.SUCCESS; InstalledState.NOT_INSTALLED -> Tone.MUTED; InstalledState.UNMANAGED -> Tone.INFO; else -> Tone.WARNING },
                detail = (f.notes + if (f.missingFiles.isNotEmpty()) listOf("Missing: ${f.missingFiles.joinToString(", ")}") else emptyList()).joinToString("\n").ifEmpty { null },
                actions = acts)
        }
        items += picker.items(requireContext())
        adapter.submitList(items)
    }
}
