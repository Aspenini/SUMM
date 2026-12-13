package dev.summ.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.core.content.ContextCompat
import androidx.core.view.isVisible
import androidx.fragment.app.Fragment
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import dev.summ.android.databinding.ActivityMainBinding
import dev.summ.android.ui.DiscoverFragment
import dev.summ.android.ui.DownloadsFragment
import dev.summ.android.ui.FrameworksFragment
import dev.summ.android.ui.ModsFragment
import dev.summ.android.ui.MoreFragment
import dev.summ.android.ui.SetupActivity

class MainActivity : BaseActivity() {
    private lateinit var b: ActivityMainBinding
    private val order = listOf(R.id.nav_discover, R.id.nav_mods, R.id.nav_downloads, R.id.nav_frameworks, R.id.nav_more)
    private var current = R.id.nav_discover

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        b = ActivityMainBinding.inflate(layoutInflater)
        setContentView(b.root)
        val app = SummApplication.instance
        if (!app.ready) {
            MaterialAlertDialogBuilder(this).setTitle("SUMM could not start").setMessage(app.startupError).setPositiveButton("Close") { _, _ -> finish() }.setCancelable(false).show()
            return
        }
        val wide = resources.configuration.screenWidthDp >= 600
        b.rail.isVisible = wide
        b.bottom.isVisible = !wide
        b.rail.setOnItemSelectedListener { show(it.itemId); true }
        b.bottom.setOnItemSelectedListener { show(it.itemId); true }

        current = savedInstanceState?.getInt("section") ?: intent.getIntExtra(EXTRA_SECTION, R.id.nav_discover)
        select(current)
        if (savedInstanceState == null && !engine.setupState().completed) {
            startActivity(Intent(this, SetupActivity::class.java))
        }
        if (Build.VERSION.SDK_INT >= 33 && ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (intent.hasExtra(EXTRA_SECTION)) select(intent.getIntExtra(EXTRA_SECTION, R.id.nav_discover))
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putInt("section", current)
    }

    fun select(id: Int) {
        b.rail.selectedItemId = id
        b.bottom.selectedItemId = id
        show(id)
    }

    private fun show(id: Int) {
        val tag = "s$id"
        if (current == id && supportFragmentManager.findFragmentByTag(tag) != null) return
        current = id
        val f = supportFragmentManager.findFragmentByTag(tag) ?: when (id) {
            R.id.nav_mods -> ModsFragment()
            R.id.nav_downloads -> DownloadsFragment()
            R.id.nav_frameworks -> FrameworksFragment()
            R.id.nav_more -> MoreFragment()
            else -> DiscoverFragment()
        }
        supportFragmentManager.beginTransaction().replace(R.id.container, f, tag).commit()
    }

    private val currentFragment: Fragment? get() = supportFragmentManager.findFragmentById(R.id.container)

    override fun onSectionKey(next: Boolean): Boolean {
        val i = order.indexOf(current).coerceAtLeast(0)
        select(order[(i + if (next) 1 else order.size - 1) % order.size])
        return true
    }

    override fun onSearchKey(): Boolean {
        select(R.id.nav_discover)
        (currentFragment as? DiscoverFragment)?.focusSearch()
        return true
    }

    override fun onRefreshKey(): Boolean {
        (currentFragment as? Refreshable)?.refresh()
        return true
    }

    companion object {
        const val EXTRA_SECTION = "section"
    }
}

interface Refreshable {
    fun refresh()
}
