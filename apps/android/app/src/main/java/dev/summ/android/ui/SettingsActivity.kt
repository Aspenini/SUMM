package dev.summ.android.ui

import android.content.Intent
import android.os.Bundle
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import dev.summ.android.BaseActivity
import dev.summ.android.BuildConfig
import dev.summ.android.databinding.ActivityPageBinding
import dev.summ.android.engine
import dev.summ.android.io
import dev.summ.android.snack
import dev.summ.android.userMessage
import dev.summ.core.AppSettings
import dev.summ.core.MatureFilter
import dev.summ.core.ThemeMode

class SettingsActivity : BaseActivity() {
    private lateinit var b: ActivityPageBinding
    private lateinit var page: Page

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        b = ActivityPageBinding.inflate(layoutInflater)
        setContentView(b.root)
        page = Page(b.content)
        b.toolbar.title = "Settings"
        b.toolbar.setNavigationIcon(androidx.appcompat.R.drawable.abc_ic_ab_back_material)
        b.toolbar.setNavigationOnClickListener { finish() }
        render()
    }

    private fun save(s: AppSettings) {
        try {
            val themeChanged = s.theme != engine.settings().theme
            engine.setSettings(s)
            if (themeChanged) { applyTheme(s.theme); recreate(); return }
        } catch (e: Exception) {
            b.root.snack(e.userMessage())
        }
        render()
    }

    private fun <T> choose(title: String, options: List<Pair<T, String>>, current: T, apply: (T) -> Unit) {
        MaterialAlertDialogBuilder(this).setTitle(title)
            .setSingleChoiceItems(options.map { it.second }.toTypedArray(), options.indexOfFirst { it.first == current }) { d, i -> d.dismiss(); apply(options[i].first) }
            .show()
    }

    private fun render() {
        val s = engine.settings()
        page.clear()
        val themes = listOf(ThemeMode.SYSTEM to "System", ThemeMode.LIGHT to "Light", ThemeMode.DARK to "Dark", ThemeMode.OLED to "OLED black")
        page.card(CardItem("theme", "Theme", subtitle = themes.first { it.first == s.theme }.second, onClick = { choose("Theme", themes, s.theme) { save(s.copy(theme = it)) } }))
        val mature = listOf(MatureFilter.HIDE to "Hide", MatureFilter.BLUR to "Hide previews", MatureFilter.SHOW to "Show")
        page.card(CardItem("mature", "Mature content", subtitle = "${mature.first { it.first == s.matureFilter }.second} — follows GameBanana's content warnings",
            onClick = { choose("Mature content", mature, s.matureFilter) { save(s.copy(matureFilter = it)) } }))
        page.card(CardItem("conc", "Parallel downloads", subtitle = "${s.maxConcurrentDownloads}", onClick = {
            choose("Parallel downloads", (1..6).map { it.toUInt() to "$it" }, s.maxConcurrentDownloads) { save(s.copy(maxConcurrentDownloads = it)) }
        }))
        page.card(CardItem("keep", "Keep finished downloads", subtitle = "${s.keepCompletedDownloadsDays} days", onClick = {
            choose("Keep finished downloads", listOf(1, 3, 7, 14, 30, 90).map { it.toUInt() to "$it days" }, s.keepCompletedDownloadsDays) { save(s.copy(keepCompletedDownloadsDays = it)) }
        }))
        page.card(CardItem("upd", "Check for mod updates", subtitle = "Compare installed GameBanana mods with their latest files", toggle = s.checkModUpdates, onToggle = { save(s.copy(checkModUpdates = it)) }))
        page.card(CardItem("exp", "Offer experimental frameworks", subtitle = "Show framework versions whose compatibility is not confirmed", toggle = s.allowExperimental, onToggle = { save(s.copy(allowExperimental = it)) }))
        page.card(CardItem("bundled", "Skip loaders bundled in mods", subtitle = "Leave out Skyline/Ozone/ARCropolis copies included in mod archives", toggle = s.skipBundledLoaders, onToggle = { save(s.copy(skipBundledLoaders = it)) }))

        page.heading("Compatibility manifest")
        page.muted("Revision ${engine.manifestRevision()} · ${engine.manifestSource()}")
        page.muted("Optional: an HTTPS folder that serves newer frameworks.json, compatibility.json and emulators.json. Older revisions are refused.")
        val url = TextInputEditText(this).apply { setText(s.remoteManifestUrl.orEmpty()) }
        page.add(TextInputLayout(this).apply { hint = "Manifest URL"; addView(url) })
        page.buttons(
            CardAction("Save") { save(s.copy(remoteManifestUrl = url.text?.toString()?.trim()?.ifEmpty { null })) },
            CardAction("Update now") { io(b.root, { engine.refreshManifests() }) { r -> b.root.snack("Compatibility manifest at revision $r"); render() } },
        )
        page.heading("Maintenance")
        page.buttons(
            CardAction("Clean up cache") { io(b.root, { engine.cleanup() }) { b.root.snack(it) } },
            CardAction("Run setup again", danger = true) { io(b.root, { engine.resetSetup() }) { startActivity(Intent(this, SetupActivity::class.java)) } },
        )
        page.muted("Controllers: D-pad or left stick moves focus, A selects, B goes back, L1/R1 switch sections, Y searches, X refreshes.")
        page.muted("SUMM ${BuildConfig.VERSION_NAME} — not affiliated with Nintendo, GameBanana or any emulator project.")
    }
}
