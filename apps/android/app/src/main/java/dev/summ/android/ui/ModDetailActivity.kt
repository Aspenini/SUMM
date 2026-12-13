package dev.summ.android.ui

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.HorizontalScrollView
import android.widget.ImageView
import android.widget.LinearLayout
import dev.summ.android.BaseActivity
import dev.summ.android.ImageLoader
import dev.summ.android.databinding.ActivityPageBinding
import dev.summ.android.engine
import dev.summ.android.fmtBytes
import dev.summ.android.fmtDate
import dev.summ.android.io
import dev.summ.android.snack
import dev.summ.core.ContentVisibility
import dev.summ.core.GbModDetails
import dev.summ.core.InstalledState
import dev.summ.core.MatureFilter
import dev.summ.core.RequirementTarget

/** A GameBanana submission: files, requirements, description, permissions and credits. */
class ModDetailActivity : BaseActivity() {
    private lateinit var b: ActivityPageBinding
    private lateinit var page: Page
    private var details: GbModDetails? = null
    private var revealed = false
    private var listingFor: ULong? = null
    private var listing: List<String> = emptyList()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        b = ActivityPageBinding.inflate(layoutInflater)
        setContentView(b.root)
        page = Page(b.content)
        b.toolbar.setNavigationIcon(androidx.appcompat.R.drawable.abc_ic_ab_back_material)
        b.toolbar.setNavigationOnClickListener { finish() }
        load(intent.getLongExtra(EXTRA_ID, 0).toULong())
    }

    private fun load(id: ULong) {
        page.clear()
        page.muted("Loading…")
        io(b.root, { engine.gbMod(id) }) { d ->
            details = d
            revealed = d.summary.visibility == ContentVisibility.SHOW || engine.settings().matureFilter == MatureFilter.SHOW
            render()
        }
    }

    private fun render() {
        val d = details ?: return
        val s = d.summary
        b.toolbar.title = s.name
        page.clear()
        page.muted(listOfNotNull("by ${s.submitter}", listOfNotNull(s.rootCategory, s.subCategory).joinToString(" › ").ifEmpty { null }, "updated ${fmtDate(s.dateUpdated)}", s.version?.let { "version $it" }).joinToString(" · "))
        page.buttons(CardAction("Open on GameBanana") { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(s.profileUrl))) })
        if (!revealed) {
            page.card(CardItem("warn", "GameBanana shows a content warning for this submission.", actions = listOf(CardAction("Show previews") { revealed = true; render() })))
        }
        val installed = runCatching { engine.mods() }.getOrDefault(emptyList()).firstOrNull { it.gbModId == s.id }
        installed?.let { page.card(CardItem("inst", "Installed${it.version?.let { v -> " (version $v)" } ?: ""}", subtitle = if (it.updateAvailable) "An update is available" else null)) }

        if (revealed && d.screenshots.isNotEmpty()) {
            val row = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
            d.screenshots.take(8).forEach { url ->
                val iv = ImageView(this).apply {
                    adjustViewBounds = true
                    layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, (160 * resources.displayMetrics.density).toInt()).apply { marginEnd = 12 }
                    isFocusable = true
                }
                row.addView(iv)
                ImageLoader.load(this, url, iv, 720)
            }
            page.add(HorizontalScrollView(this).apply { addView(row) })
        }

        page.heading("Files")
        if (d.isWithheld || d.isTrashed) page.text("This submission is withheld or trashed on GameBanana and cannot be downloaded.", tone = Tone.DANGER)
        val all = d.files + d.archivedFiles
        if (all.isEmpty() && !(d.isWithheld || d.isTrashed)) page.muted("This submission has no downloadable files.")
        all.forEach { f ->
            val flagged = f.antivirusResult?.let { it.isNotEmpty() && !it.equals("clean", true) } == true
            page.card(CardItem(
                id = "f${f.id}",
                title = f.fileName,
                subtitle = "${fmtBytes(f.size)} · added ${fmtDate(f.dateAdded)} · ${f.downloadCount} downloads${f.version?.let { " · version $it" } ?: ""}${if (f.isArchived) " · archived" else ""}",
                detail = listOfNotNull(f.description, if (flagged) "Flagged by GameBanana's antivirus scan — download blocked." else null,
                    if (listingFor == f.id) listing.take(300).joinToString("\n") else null).joinToString("\n").ifEmpty { null },
                actions = listOf(
                    CardAction("Download", primary = true, enabled = !flagged && !d.isWithheld && !d.isTrashed) { download(s.id, f.id) },
                    CardAction(if (listingFor == f.id) "Hide contents" else "Contents") {
                        if (listingFor == f.id) { listingFor = null; render() }
                        else io(b.root, { engine.gbFileListing(f.id) }) { l -> listingFor = f.id; listing = l; render() }
                    },
                ),
            ))
        }

        if (d.requirements.isNotEmpty()) {
            page.heading("Requirements")
            val fw = runCatching { engine.frameworkStatus() }.getOrDefault(emptyList())
            val mods = runCatching { engine.mods() }.getOrDefault(emptyList())
            d.requirements.forEach { r ->
                val (state, action) = when (val t = r.target) {
                    is RequirementTarget.Framework -> {
                        val ok = fw.any { it.frameworkId == t.frameworkId && it.state != InstalledState.NOT_INSTALLED }
                        (if (ok) "Framework · installed" else "Framework · install it in Frameworks") to null
                    }
                    is RequirementTarget.GameBananaMod -> {
                        val ok = mods.any { it.gbModId == t.modId }
                        (if (ok) "Mod · installed" else "GameBanana mod") to CardAction("Open") {
                            startActivity(Intent(this, ModDetailActivity::class.java).putExtra(EXTRA_ID, t.modId.toLong()))
                        }
                    }
                    RequirementTarget.External -> "External" to r.url?.let { u -> CardAction("Open link") { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(u))) } }
                }
                page.card(CardItem("r${r.name}", r.name, subtitle = state, actions = listOfNotNull(action)))
            }
        }

        page.heading("Description")
        RichText.render(page, b.content, this, d.description, revealed)
        if (d.licenseSummary.isNotEmpty()) {
            page.heading("Permissions")
            d.licenseSummary.forEach { page.muted(it) }
        }
        if (d.credits.isNotEmpty()) {
            page.heading("Credits")
            d.credits.forEach { c -> page.muted("${c.group} — ${c.name}${c.role?.let { " ($it)" } ?: ""}") }
        }
    }

    private fun download(modId: ULong, fileId: ULong) {
        io(b.root, { engine.downloadGbFile(modId, fileId) }) { d -> b.root.snack("Downloading ${d.fileName} — install it from Downloads") }
    }

    companion object {
        const val EXTRA_ID = "gb_mod_id"
    }
}
