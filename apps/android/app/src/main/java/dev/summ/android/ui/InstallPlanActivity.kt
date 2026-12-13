package dev.summ.android.ui

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.widget.EditText
import android.widget.LinearLayout
import androidx.core.view.isVisible
import com.google.android.material.button.MaterialButton
import com.google.android.material.checkbox.MaterialCheckBox
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import dev.summ.android.BaseActivity
import dev.summ.android.MainActivity
import dev.summ.android.R
import dev.summ.android.databinding.ActivityPageBinding
import dev.summ.android.engine
import dev.summ.android.fmtBytes
import dev.summ.android.io
import dev.summ.android.snack
import dev.summ.core.InstallPlanView
import dev.summ.core.LayoutEntry
import dev.summ.core.LayoutTarget
import dev.summ.core.PlanAction
import dev.summ.core.Severity

/** Shows what an install will change, lets the user fix the layout, and asks to confirm. */
class InstallPlanActivity : BaseActivity() {
    private lateinit var b: ActivityPageBinding
    private lateinit var page: Page
    private var plan: InstallPlanView? = null
    private var layoutEdits: MutableList<LayoutEntry> = mutableListOf()
    private val folderFields = HashMap<String, EditText>()
    private var nameField: EditText? = null
    private var confirmed = false
    private var finished = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        b = ActivityPageBinding.inflate(layoutInflater)
        setContentView(b.root)
        page = Page(b.content)
        b.toolbar.setNavigationIcon(androidx.appcompat.R.drawable.abc_ic_ab_back_material)
        b.toolbar.setNavigationOnClickListener { finish() }
        val p = pending.remove(intent.getStringExtra(EXTRA_PLAN)) ?: run { finish(); return }
        setPlan(p)
    }

    override fun onDestroy() {
        if (isFinishing && !finished) plan?.let { engine.discardPlan(it.planId) }
        super.onDestroy()
    }

    private fun label(t: LayoutTarget) = when (t) {
        LayoutTarget.ARC_MOD -> "ARCropolis mod"
        LayoutTarget.SKYLINE_PLUGIN -> "Plugin"
        LayoutTarget.EXE_FS -> "ExeFS"
        LayoutTarget.ROM_FS -> "RomFS"
        LayoutTarget.SDMC_ROOT -> "SD card root"
        LayoutTarget.IGNORE -> "Ignore"
    }

    private fun setPlan(p: InstallPlanView) {
        plan = p
        layoutEdits = p.layout.toMutableList()
        folderFields.clear()
        confirmed = false
        render()
    }

    private fun render() {
        val p = plan ?: return
        b.toolbar.title = "Install ${p.title}"
        b.toolbar.subtitle = "${p.createCount} new, ${p.replaceCount} replaced, ${p.removeCount} removed · ${fmtBytes(p.totalBytes)}"
        page.clear()
        nameField = TextInputEditText(this).apply { hint = "Mod name (leave empty to keep)" }
        page.add(TextInputLayout(this).apply { addView(nameField) })
        p.warnings.forEach { page.text("⚠ $it", tone = Tone.WARNING) }
        if (p.needsLayoutReview) page.text("Some content was not recognized. Choose where each highlighted group goes, then apply the layout.", tone = Tone.WARNING)
        if (p.conflicts.isNotEmpty()) {
            page.heading("Conflicts")
            p.conflicts.forEach { c ->
                page.card(CardItem("c${c.subject}", c.subject, detail = c.explanation,
                    badge = c.severity.name.lowercase(), badgeTone = when (c.severity) { Severity.ERROR -> Tone.DANGER; Severity.WARNING -> Tone.WARNING; Severity.INFO -> Tone.MUTED }))
            }
        }
        page.heading("Layout")
        layoutEdits.forEachIndexed { i, g ->
            val src = g.source.substringAfter(':').ifEmpty { "(archive root)" }
            val card = page.card(CardItem("g$i", src, subtitle = "${g.fileCount} file(s), ${fmtBytes(g.bytes)} → ${label(g.target)}", detail = g.note, highlight = !g.confident,
                actions = listOf(CardAction("Change destination") { pickTarget(i) })))
            if (g.target == LayoutTarget.ARC_MOD) {
                val field = folderFields.getOrPut(g.source) { TextInputEditText(this).apply { setText(g.destination) } }
                (field.parent as? LinearLayout)?.removeView(field)
                (field.parent as? TextInputLayout)?.removeView(field)
                page.add(TextInputLayout(this).apply { hint = "Folder in ultimate/mods"; addView(field) })
            }
            card.isFocusable = false
        }
        page.buttons(CardAction("Apply layout changes") { relayout() })
        page.heading("Files")
        page.muted(p.files.take(400).joinToString("\n") { f ->
            val a = when (f.action) { PlanAction.CREATE -> "new"; PlanAction.REPLACE -> "replace"; PlanAction.REMOVE -> "remove"; PlanAction.SKIP -> "skip"; else -> "" }
            "$a  ${f.dest}${f.reason?.let { "  ($it)" } ?: ""}"
        } + if (p.files.size > 400) "\n… and ${p.files.size - 400} more" else "").typeface = android.graphics.Typeface.MONOSPACE

        b.bottomBar.removeAllViews()
        b.bottomBar.isVisible = true
        val install = MaterialButton(this).apply { text = "Install" }
        fun refreshEnabled() {
            install.isEnabled = p.createCount + p.replaceCount > 0uL && (!p.requiresConfirmation || confirmed)
        }
        if (p.requiresConfirmation) {
            b.bottomBar.addView(MaterialCheckBox(this).apply {
                text = "Replace the files listed (originals are kept)"
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
                setOnCheckedChangeListener { _, v -> confirmed = v; refreshEnabled() }
            })
        }
        install.setOnClickListener { execute() }
        refreshEnabled()
        b.bottomBar.addView(install)
    }

    private fun collect(): List<LayoutEntry> = layoutEdits.map { g ->
        val v = folderFields[g.source]?.text?.toString()?.trim().orEmpty()
        if (g.target == LayoutTarget.ARC_MOD && v.isNotEmpty()) g.copy(destination = v) else g
    }

    private fun pickTarget(i: Int) {
        val targets = LayoutTarget.entries
        MaterialAlertDialogBuilder(this).setTitle("Destination").setItems(targets.map { label(it) }.toTypedArray()) { _, t ->
            layoutEdits = collect().toMutableList()
            layoutEdits[i] = layoutEdits[i].copy(target = targets[t], confident = true)
            render()
        }.show()
    }

    private fun relayout() {
        val p = plan ?: return
        val name = nameField?.text?.toString()?.trim()?.ifEmpty { null }
        val layout = collect()
        io(b.root, { engine.relayout(p.planId, layout, name) }) { setPlan(it) }
    }

    private fun execute() {
        val p = plan ?: return
        b.bottomBar.isEnabled = false
        val ok = confirmed
        io(b.root, { engine.executePlan(p.planId, ok) }) { r ->
            finished = true
            Companion.lastWarnings = r.warnings
            startActivity(Intent(this, MainActivity::class.java).putExtra(MainActivity.EXTRA_SECTION, R.id.nav_mods).addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP))
            finish()
        }
    }

    companion object {
        private const val EXTRA_PLAN = "plan"
        private val pending = HashMap<String, InstallPlanView>()
        var lastWarnings: List<String> = emptyList()

        fun start(ctx: Context, plan: InstallPlanView) {
            pending[plan.planId] = plan
            ctx.startActivity(Intent(ctx, InstallPlanActivity::class.java).putExtra(EXTRA_PLAN, plan.planId))
        }
    }
}
