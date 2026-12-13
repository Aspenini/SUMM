package dev.summ.android.ui

import android.content.Intent
import android.os.Bundle
import dev.summ.android.BaseActivity
import dev.summ.android.databinding.ActivityPageBinding
import dev.summ.android.engine
import dev.summ.android.fmtDate
import dev.summ.android.io
import dev.summ.core.DiagLevel

class DiagnosticsActivity : BaseActivity() {
    private lateinit var b: ActivityPageBinding
    private lateinit var page: Page

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        b = ActivityPageBinding.inflate(layoutInflater)
        setContentView(b.root)
        page = Page(b.content)
        b.toolbar.title = "Diagnostics"
        b.toolbar.setNavigationIcon(androidx.appcompat.R.drawable.abc_ic_ab_back_material)
        b.toolbar.setNavigationOnClickListener { finish() }
        b.toolbar.menu.add("Share report").setOnMenuItemClickListener {
            io(b.root, { engine.exportDiagnostics() }) { text ->
                startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text), "Share diagnostics"))
            }
            true
        }
        load()
    }

    private fun load() {
        page.clear()
        page.muted("Collecting…")
        io(b.root, { engine.diagnostics() }) { r ->
            page.clear()
            b.toolbar.subtitle = "Generated ${fmtDate(r.generatedAt)}"
            page.muted("The shared report replaces your user name and folders, and leaves out keys, credentials, e-mail addresses and URL query strings.")
            page.text(r.runtimeNote, tone = Tone.WARNING)
            var cat = ""
            r.items.forEach { i ->
                if (i.category != cat) { cat = i.category; page.heading(cat) }
                val (label, tone) = when (i.level) {
                    DiagLevel.OK -> "OK" to Tone.SUCCESS
                    DiagLevel.INFO -> "Info" to Tone.MUTED
                    DiagLevel.WARNING -> "Warning" to Tone.WARNING
                    DiagLevel.ERROR -> "Error" to Tone.DANGER
                }
                page.card(CardItem(i.title, i.title, detail = i.detail.ifEmpty { null }, badge = label, badgeTone = tone))
            }
        }
    }
}
