package dev.summ.android.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.os.Bundle
import android.provider.OpenableColumns
import androidx.activity.result.contract.ActivityResultContracts
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import dev.summ.android.BaseActivity
import dev.summ.android.databinding.ActivityPageBinding
import dev.summ.android.engine
import dev.summ.android.fmtDate
import dev.summ.android.io
import dev.summ.android.snack
import dev.summ.core.ProfileImportResult

class ProfilesActivity : BaseActivity() {
    private lateinit var b: ActivityPageBinding
    private lateinit var page: Page
    private var lastImport: ProfileImportResult? = null
    private var exportId: String? = null

    private val importFile = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri ?: return@registerForActivityResult
        io(b.root, {
            val size = contentResolver.query(uri, arrayOf(OpenableColumns.SIZE), null, null, null)?.use { c -> if (c.moveToFirst()) c.getLong(0) else 0 } ?: 0
            require(size <= 4L * 1024 * 1024) { "The profile file is too large" }
            val json = contentResolver.openInputStream(uri)!!.bufferedReader().use { it.readText() }
            engine.importProfile(json)
        }) { r -> imported(r) }
    }

    private val exportFile = registerForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        val id = exportId ?: return@registerForActivityResult
        uri ?: return@registerForActivityResult
        io(b.root, {
            val json = engine.exportProfile(id)
            contentResolver.openOutputStream(uri, "wt")!!.use { it.write(json.toByteArray()) }
        }) { b.root.snack("Profile saved") }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        b = ActivityPageBinding.inflate(layoutInflater)
        setContentView(b.root)
        page = Page(b.content)
        b.toolbar.title = "Profiles"
        b.toolbar.setNavigationIcon(androidx.appcompat.R.drawable.abc_ic_ab_back_material)
        b.toolbar.setNavigationOnClickListener { finish() }
        render()
    }

    private fun render() {
        page.clear()
        if (engine.setupState().emulator == null) {
            page.muted(getString(dev.summ.android.R.string.no_emulator)); return
        }
        page.muted("Applying a profile only enables and disables mods; nothing is deleted. With an ARCropolis workspace name, applying also writes and activates that workspace.")
        val name = TextInputEditText(this)
        val ws = TextInputEditText(this)
        page.add(TextInputLayout(this).apply { hint = "New profile name"; addView(name) })
        page.add(TextInputLayout(this).apply { hint = "ARCropolis workspace (optional)"; addView(ws) })
        page.buttons(
            CardAction("Create from enabled mods", primary = true) {
                val n = name.text?.toString()?.trim().orEmpty()
                if (n.isEmpty()) { b.root.snack("Enter a profile name"); return@CardAction }
                val w = ws.text?.toString()?.trim()?.ifEmpty { null }
                io(b.root, { engine.createProfile(n, null, w) }) { render() }
            },
            CardAction("Import…") { importFile.launch(arrayOf("application/json", "text/plain", "application/octet-stream")) },
            CardAction("Paste") {
                val clip = getSystemService(ClipboardManager::class.java).primaryClip?.getItemAt(0)?.coerceToText(this)?.toString().orEmpty()
                io(b.root, { engine.importProfile(clip) }) { r -> imported(r) }
            },
        )
        val mods = runCatching { engine.mods() }.getOrDefault(emptyList())
        io(b.root, { engine.profiles() }) { profiles ->
            if (profiles.isEmpty()) page.muted("No profiles yet.")
            profiles.forEach { p ->
                val names = p.modIds.map { id -> mods.firstOrNull { it.id == id }?.name ?: "(missing mod)" }
                page.card(CardItem(p.id, p.name + if (p.active) " (active)" else "",
                    subtitle = "${p.modIds.size} mod(s)${p.arcWorkspace?.let { " · workspace \"$it\"" } ?: ""} · updated ${fmtDate(p.updatedAt)}",
                    detail = names.joinToString(", ").ifEmpty { null }, highlight = p.active,
                    actions = listOf(
                        CardAction("Apply", primary = true) {
                            io(b.root, { engine.applyProfile(p.id) }) { r ->
                                b.root.snack("Applied: ${r.enabled.size} enabled, ${r.disabled.size} disabled${r.warnings.firstOrNull()?.let { " — $it" } ?: ""}")
                                render()
                            }
                        },
                        CardAction("Save current") {
                            val v = p.copy(modIds = mods.filter { it.enabled }.map { it.id })
                            io(b.root, { engine.updateProfile(v) }) { render() }
                        },
                        CardAction("Copy") {
                            io(b.root, { engine.exportProfile(p.id) }) { json ->
                                getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("SUMM profile", json))
                                b.root.snack("Copied to the clipboard")
                            }
                        },
                        CardAction("Export…") { exportId = p.id; exportFile.launch("${p.name}.summ.json") },
                        CardAction("Delete", danger = true) {
                            MaterialAlertDialogBuilder(this).setTitle("Delete ${p.name}?").setMessage("Mods stay installed.")
                                .setNegativeButton("Cancel", null).setPositiveButton("Delete") { _, _ -> io(b.root, { engine.deleteProfile(p.id) }) { render() } }.show()
                        },
                    )))
            }
            lastImport?.takeIf { it.missing.isNotEmpty() }?.let { r ->
                page.heading("Not installed (from ${r.profile.name})")
                r.missing.forEach { m ->
                    page.card(CardItem("m${m.name}", m.name, subtitle = if (m.gbModId == null) "Not from GameBanana — install it manually" else null,
                        actions = listOfNotNull(m.gbModId?.let { id -> CardAction("Find on GameBanana") {
                            startActivity(Intent(this, ModDetailActivity::class.java).putExtra(ModDetailActivity.EXTRA_ID, id.toLong()))
                        } })))
                }
            }
        }
    }

    private fun imported(r: ProfileImportResult) {
        lastImport = r
        b.root.snack("Imported ${r.profile.name}${if (r.missing.isNotEmpty()) " — ${r.missing.size} mod(s) not installed" else ""}")
        render()
    }
}
