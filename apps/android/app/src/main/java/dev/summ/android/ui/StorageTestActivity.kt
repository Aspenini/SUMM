package dev.summ.android.ui

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.DocumentsContract
import androidx.activity.result.contract.ActivityResultContracts
import dev.summ.android.BaseActivity
import dev.summ.android.SummApplication
import dev.summ.android.databinding.ActivityPageBinding
import dev.summ.android.engine
import dev.summ.android.io

/**
 * Storage proof of concept: grant a folder (for example Eden's data folder through its
 * document provider) and run create / write / read / rename / move / delete inside a
 * scratch folder `.summ-selftest`, using the same storage code the installer uses.
 */
class StorageTestActivity : BaseActivity() {
    private lateinit var b: ActivityPageBinding
    private lateinit var page: Page

    private val treePicker = registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri -> uri?.let { run(it) } }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        b = ActivityPageBinding.inflate(layoutInflater)
        setContentView(b.root)
        page = Page(b.content)
        b.toolbar.title = "Storage test"
        b.toolbar.setNavigationIcon(androidx.appcompat.R.drawable.abc_ic_ab_back_material)
        b.toolbar.setNavigationOnClickListener { finish() }
        render(emptyList())
    }

    private fun render(lines: List<String>) {
        page.clear()
        page.muted("Choose a folder. SUMM creates .summ-selftest inside it, runs every file operation the installer needs, and removes it again. Nothing else in the folder is touched.")
        val targets = engine.androidTargets()
        page.buttons(
            CardAction("Eden data folder", primary = true) {
                val t = targets.first()
                treePicker.launch(DocumentsContract.buildDocumentUri(t.documentsAuthority, t.rootDocumentId))
            },
            CardAction("Other folder…") { treePicker.launch(null) },
        )
        lines.forEach { l -> page.text(l, tone = when { l.startsWith("OK") -> Tone.SUCCESS; l.startsWith("FAIL") -> Tone.DANGER; else -> Tone.MUTED }).typeface = android.graphics.Typeface.MONOSPACE }
    }

    private fun run(uri: Uri) {
        runCatching { contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION) }
        render(listOf("Running…"))
        io(b.root, { engine.storageSelfTest(uri.toString(), SummApplication.instance.bridge) }) { render(listOf("Tree: $uri") + it) }
    }
}
