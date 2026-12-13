package dev.summ.android.ui

import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import androidx.core.view.isVisible
import androidx.fragment.app.Fragment
import androidx.recyclerview.widget.LinearLayoutManager
import dev.summ.android.Refreshable
import dev.summ.android.SummApplication
import dev.summ.android.databinding.FragmentListBinding
import dev.summ.android.engine
import dev.summ.android.fmtBytes
import dev.summ.android.io
import dev.summ.core.DownloadState
import dev.summ.core.DownloadView
import dev.summ.core.EngineEvent

class DownloadsFragment : Fragment(), Refreshable {
    private var _b: FragmentListBinding? = null
    private val b get() = _b!!
    private val adapter = CardAdapter()
    private var downloads: MutableList<DownloadView> = mutableListOf()
    private val listener: (EngineEvent) -> Unit = { e ->
        if (e is EngineEvent.DownloadChanged) {
            val i = downloads.indexOfFirst { it.id == e.download.id }
            if (i >= 0) downloads[i] = e.download else downloads.add(0, e.download)
            show()
        }
    }

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _b = FragmentListBinding.inflate(inflater, container, false)
        return b.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        b.toolbar.title = "Downloads"
        b.toolbar.subtitle = "Checked against GameBanana's MD5 or a pinned SHA-256. Nothing downloaded is run."
        b.list.layoutManager = LinearLayoutManager(requireContext())
        b.list.adapter = adapter
        b.list.itemAnimator = null
        b.refresh.setOnRefreshListener { refresh() }
        b.toolbar.menu.add("Clear failed and cancelled").setOnMenuItemClickListener {
            val ids = downloads.filter { it.state == DownloadState.FAILED || it.state == DownloadState.CANCELLED }.map { it.id }
            io(b.root, { ids.forEach { engine.removeDownload(it, true) } }) { refresh() }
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
        downloads = engine.downloads().toMutableList()
        _b?.refresh?.isRefreshing = false
        show()
    }

    private fun show() {
        val bb = _b ?: return
        val installed = runCatching { engine.mods() }.getOrDefault(emptyList())
        adapter.submitList(downloads.map { d -> item(d, installed.any { it.gbFileId != null && it.gbFileId == d.gbFileId }) })
        bb.empty.isVisible = downloads.isEmpty()
        bb.empty.text = "No downloads yet."
    }

    private fun item(d: DownloadView, installed: Boolean): CardItem {
        val total = d.bytesTotal
        val pct = if (total != null && total > 0uL) (d.bytesDone.toDouble() / total.toDouble() * 100).toInt().coerceIn(0, 100) else 0
        val progressText = if (total != null) "${fmtBytes(d.bytesDone)} of ${fmtBytes(total)}" else fmtBytes(d.bytesDone)
        val speed = if (d.state == DownloadState.RUNNING && d.speedBps > 0uL) " · ${fmtBytes(d.speedBps)}/s${d.etaSeconds?.let { " · ${it / 60u}m ${it % 60u}s left" } ?: ""}" else ""
        val actions = ArrayList<CardAction>()
        val bb = b
        when (d.state) {
            DownloadState.RUNNING, DownloadState.QUEUED -> actions += CardAction("Pause") { io(bb.root, { engine.pauseDownload(d.id) }) {} }
            DownloadState.PAUSED, DownloadState.FAILED, DownloadState.CANCELLED ->
                actions += CardAction(if (d.state == DownloadState.PAUSED) "Resume" else "Retry") { io(bb.root, { engine.resumeDownload(d.id) }) {} }
            // Framework release assets (no GameBanana source) are installed from Frameworks.
            DownloadState.COMPLETED -> if (d.gbModId != null) actions += CardAction(if (installed) "Install again" else "Install", primary = true, enabled = engine.setupState().emulator != null) {
                io(bb.root, { engine.planDownload(d.id) }) { plan -> InstallPlanActivity.start(requireContext(), plan) }
            }
            DownloadState.VERIFYING -> {}
        }
        if (d.state == DownloadState.COMPLETED || d.state == DownloadState.FAILED || d.state == DownloadState.CANCELLED) {
            actions += CardAction("Remove", danger = true) { io(bb.root, { engine.removeDownload(d.id, true) }) { refresh() } }
        } else {
            actions += CardAction("Cancel", danger = true) { io(bb.root, { engine.cancelDownload(d.id) }) {} }
        }
        val (label, tone) = when (d.state) {
            DownloadState.QUEUED -> "Queued" to Tone.MUTED
            DownloadState.RUNNING -> "Downloading" to Tone.INFO
            DownloadState.PAUSED -> "Paused" to Tone.MUTED
            DownloadState.VERIFYING -> "Verifying" to Tone.INFO
            DownloadState.COMPLETED -> "Completed" to Tone.SUCCESS
            DownloadState.FAILED -> "Failed" to Tone.DANGER
            DownloadState.CANCELLED -> "Cancelled" to Tone.MUTED
        }
        return CardItem(
            id = d.id, title = d.label, subtitle = "${d.fileName} · $progressText$speed",
            detail = listOfNotNull(d.error, if (d.attempts > 1u && d.state != DownloadState.COMPLETED) "Attempt ${d.attempts}" else null).joinToString("\n").ifEmpty { null },
            badge = label, badgeTone = tone,
            progress = if (d.state == DownloadState.RUNNING || d.state == DownloadState.PAUSED || d.state == DownloadState.VERIFYING) pct else null,
            actions = actions,
        )
    }
}
