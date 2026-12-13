package dev.summ.android.ui

import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.provider.DocumentsContract
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.view.isVisible
import com.google.android.material.button.MaterialButton
import dev.summ.android.BaseActivity
import dev.summ.android.databinding.ActivityPageBinding
import dev.summ.android.engine
import dev.summ.android.io
import dev.summ.android.snack
import dev.summ.core.EmulatorInstall
import dev.summ.core.StorageLocation
import dev.summ.engine.AndroidTargetInfo

/** First-run wizard and emulator setup: emulator access, game version, frameworks. */
class SetupActivity : BaseActivity() {
    private lateinit var b: ActivityPageBinding
    private lateinit var page: Page
    private var step = 0
    private var pendingTarget: AndroidTargetInfo? = null
    private lateinit var picker: FrameworkPicker

    private val treePicker = registerForActivityResult(object : ActivityResultContracts.OpenDocumentTree() {
        override fun createIntent(context: android.content.Context, input: Uri?): Intent =
            super.createIntent(context, input).addFlags(Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION or Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
    }) { uri -> uri?.let { granted(it) } }

    private val steps = listOf("Welcome", "Emulator", "Game version", "Frameworks")

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        b = ActivityPageBinding.inflate(layoutInflater)
        setContentView(b.root)
        page = Page(b.content)
        picker = FrameworkPicker(null, this, { b.root }) { render() }
        step = savedInstanceState?.getInt("step") ?: if (engine.setupState().completed) 1 else 0
        render()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putInt("step", step)
    }

    private fun installedVersion(pkg: String): String? = try {
        packageManager.getPackageInfo(pkg, 0).versionName ?: ""
    } catch (_: PackageManager.NameNotFoundException) {
        null
    }

    private fun render() {
        b.toolbar.title = "Setup · ${steps[step]}"
        b.toolbar.subtitle = "Step ${step + 1} of ${steps.size}"
        page.clear()
        when (step) {
            0 -> welcome()
            1 -> emulator()
            2 -> gameVersion()
            else -> frameworks()
        }
        b.bottomBar.removeAllViews()
        b.bottomBar.isVisible = true
        val state = engine.setupState()
        b.bottomBar.addView(MaterialButton(this, null, com.google.android.material.R.attr.materialButtonOutlinedStyle).apply {
            text = "Skip setup"; setOnClickListener { finishSetup() }
        })
        if (step > 0) b.bottomBar.addView(MaterialButton(this, null, com.google.android.material.R.attr.materialButtonOutlinedStyle).apply {
            text = "Back"; setOnClickListener { step--; render() }
        })
        val last = step == steps.size - 1
        b.bottomBar.addView(MaterialButton(this).apply {
            text = if (last) "Finish" else "Next"
            isEnabled = when (step) { 1 -> state.emulator != null && state.storageOk; 2 -> state.gameVersion != null; else -> true }
            setOnClickListener {
                if (last) finishSetup() else {
                    step++
                    if (step == 3) picker.load()
                    render()
                }
            }
        })
    }

    private fun welcome() {
        page.text("Welcome to SUMM", com.google.android.material.R.attr.textAppearanceHeadlineSmall)
        page.text("SUMM installs mods and mod frameworks into your emulator's virtual SD card, tracks every file it writes, and can undo any change. It never touches your saves, keys, firmware or emulator settings.")
        page.muted("You need your own legally dumped copy of Super Smash Bros. Ultimate and an emulator already set up to run it. SUMM does not provide game files, firmware or keys.")
        page.muted("SUMM uses Android's folder access permission for the emulator's data; no root, Shizuku or ADB is needed.")
        page.card(CardItem("auto", "Automatic", subtitle = "Picks framework versions known to work with your game version.", highlight = picker.mode == dev.summ.core.SetupMode.AUTOMATIC,
            onClick = { picker.mode = dev.summ.core.SetupMode.AUTOMATIC; render() }))
        page.card(CardItem("adv", "Advanced", subtitle = "Choose each framework version yourself, with its compatibility status shown.", highlight = picker.mode == dev.summ.core.SetupMode.ADVANCED,
            onClick = { picker.mode = dev.summ.core.SetupMode.ADVANCED; render() }))
    }

    private fun emulator() {
        val state = engine.setupState()
        state.emulator?.let { e ->
            page.card(CardItem("current", "${e.displayName} ${e.version ?: ""}".trim(), subtitle = "In use · ${location(e)}", detail = state.storageMessage,
                badge = if (state.storageOk) "Writable" else "Not writable", badgeTone = if (state.storageOk) Tone.SUCCESS else Tone.DANGER, highlight = true))
        }
        page.heading("Installed emulators")
        val targets = engine.androidTargets()
        var any = false
        targets.forEach { t ->
            val v = installedVersion(t.`package`) ?: return@forEach
            any = true
            page.card(CardItem("t${t.`package`}", "Eden (${t.variant})", subtitle = "${t.`package`}${if (v.isNotEmpty()) " · $v" else ""}",
                detail = "Opens Eden's data folder in the system picker. Tap \"Use this folder\" there.",
                actions = listOf(CardAction("Grant access", primary = true) { grant(t) })))
        }
        if (!any) page.muted("No supported emulator was found on this device. Install Eden, start it once, then come back.")
        page.heading("Other location")
        page.muted("If your emulator keeps its SD card in shared storage, choose that folder (the one containing sdmc, or the SD card folder itself).")
        page.buttons(CardAction("Choose folder…") { pendingTarget = null; treePicker.launch(null) })
        engine.emulatorNotes().takeIf { it.isNotEmpty() }?.let { notes -> page.heading("Notes"); notes.forEach { page.muted(it) } }
        page.heading("Before you start")
        engine.setupInstructions("eden").forEach { page.muted("• $it") }
    }

    private fun location(e: EmulatorInstall) = when (val s = e.sdmc) {
        is StorageLocation.AndroidTree -> "granted folder${if (s.sdmcSubpath.isNotEmpty()) " / ${s.sdmcSubpath}" else ""}"
        is StorageLocation.LocalPath -> s.path
        StorageLocation.Unset -> "SD card location unknown"
    }

    private fun grant(t: AndroidTargetInfo) {
        pendingTarget = t
        treePicker.launch(DocumentsContract.buildDocumentUri(t.documentsAuthority, t.rootDocumentId))
    }

    private fun granted(uri: Uri) {
        try {
            contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
        } catch (e: SecurityException) {
            b.root.snack("Android did not allow keeping access to this folder: ${e.message}")
            return
        }
        val target = pendingTarget
        val pkg = target?.`package` ?: engine.androidTargets().firstOrNull { installedVersion(it.`package`) != null }?.`package` ?: "dev.eden.eden_emulator"
        val version = installedVersion(pkg)?.ifEmpty { null }
        val backend = target?.backendId ?: "eden"
        io(b.root, {
            val inst = engine.emulatorFromAndroidTree(backend, pkg, uri.toString(), version)
            engine.setActiveEmulator(inst)
        }) { s ->
            b.root.snack(if (s.storageOk) "Emulator selected" else (s.storageMessage ?: "The folder is not writable"))
            render()
        }
    }

    private fun gameVersion() {
        val state = engine.setupState()
        val det = runCatching { engine.gameVersion() }
        det.onSuccess { d ->
            if (d.version != null) page.text("Detected Smash Ultimate ${d.version} (${d.source})")
            else page.text("Game version not detected: ${d.detail}", tone = Tone.WARNING)
            if (d.detail.isNotEmpty() && d.version != null) page.muted(d.detail)
        }.onFailure { page.text("Game version not detected.", tone = Tone.WARNING) }
        page.muted("If this is wrong, pick the installed version (Eden shows it in the game's properties).")
        engine.knownGameVersions().forEach { v ->
            page.card(CardItem("v$v", v, highlight = state.gameVersion == v, onClick = {
                io(b.root, { engine.setGameVersion(v) }) { render() }
            }))
        }
        page.buttons(CardAction("Detect automatically") { io(b.root, { engine.setGameVersion(null) }) { render() } })
    }

    private fun frameworks() {
        page.muted("ARCropolis loads mods from ultimate/mods and needs a code loader (Skyline or Ozone). You can skip this and install frameworks later.")
        picker.items(this).forEach { page.card(it) }
    }

    private fun finishSetup() {
        io(b.root, { engine.completeSetup() }) { finish() }
    }
}
