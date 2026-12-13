package dev.summ.android.ui

import android.content.Intent
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import androidx.fragment.app.Fragment
import androidx.recyclerview.widget.LinearLayoutManager
import dev.summ.android.databinding.FragmentListBinding
import dev.summ.android.engine

class MoreFragment : Fragment() {
    private var _b: FragmentListBinding? = null

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _b = FragmentListBinding.inflate(inflater, container, false)
        return _b!!.root
    }

    override fun onResume() {
        super.onResume()
        val b = _b ?: return
        b.toolbar.title = "More"
        b.refresh.isEnabled = false
        b.list.layoutManager = LinearLayoutManager(requireContext())
        val adapter = CardAdapter()
        b.list.adapter = adapter
        val s = engine.setupState()
        val emu = s.emulator?.let { listOfNotNull(listOfNotNull(it.displayName, it.version).joinToString(" "), s.gameVersion?.let { v -> "Smash $v" } ?: "game version unknown").joinToString(" · ") } ?: "No emulator selected"
        fun go(c: Class<*>) = startActivity(Intent(requireContext(), c))
        adapter.submitList(listOf(
            CardItem("setup", "Emulator Setup", subtitle = emu, detail = s.storageMessage.takeIf { !s.storageOk && s.emulator != null }, onClick = { go(SetupActivity::class.java) }),
            CardItem("profiles", "Profiles", subtitle = "Switch between sets of enabled mods", onClick = { go(ProfilesActivity::class.java) }),
            CardItem("settings", "Settings", subtitle = "Theme, mature content, downloads, compatibility manifest", onClick = { go(SettingsActivity::class.java) }),
            CardItem("diag", "Diagnostics", subtitle = "Check the setup and export a sanitized report", onClick = { go(DiagnosticsActivity::class.java) }),
            CardItem("storage", "Storage test", subtitle = "Check that SUMM can read and write a folder you grant", onClick = { go(StorageTestActivity::class.java) }),
        ))
    }

    override fun onDestroyView() {
        _b = null
        super.onDestroyView()
    }
}
