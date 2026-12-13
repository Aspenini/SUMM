package dev.summ.android.ui

import android.content.Intent
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import androidx.core.view.isVisible
import androidx.fragment.app.Fragment
import androidx.recyclerview.widget.DiffUtil
import androidx.recyclerview.widget.GridLayoutManager
import androidx.recyclerview.widget.ListAdapter
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.chip.Chip
import dev.summ.android.ImageLoader
import dev.summ.android.Refreshable
import dev.summ.android.databinding.FragmentDiscoverBinding
import dev.summ.android.databinding.ItemModBinding
import dev.summ.android.engine
import dev.summ.android.fmtDate
import dev.summ.android.io
import dev.summ.android.userMessage
import dev.summ.core.ContentVisibility
import dev.summ.core.GbCategory
import dev.summ.core.GbFeed
import dev.summ.core.GbModSummary
import dev.summ.core.MatureFilter
import dev.summ.engine.CategorySort

class DiscoverFragment : Fragment(), Refreshable {
    private var _b: FragmentDiscoverBinding? = null
    private val b get() = _b!!
    private val adapter = ModGridAdapter(this) { open(it) }

    private var feed = GbFeed.FEATURED
    private var category: GbCategory? = null
    private var query: String? = null
    private var page = 1u
    private var complete = false
    private var loading = false
    private val items = ArrayList<GbModSummary>()

    private val feeds = listOf(
        GbFeed.FEATURED to "Featured", GbFeed.TRENDING to "Trending", GbFeed.LATEST to "Latest", GbFeed.UPDATED to "Updated",
        GbFeed.POPULAR to "Most downloaded", GbFeed.MOST_LIKED to "Most liked", GbFeed.MOST_VIEWED to "Most viewed",
    )

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _b = FragmentDiscoverBinding.inflate(inflater, container, false)
        return b.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        val span = (resources.configuration.screenWidthDp / 180).coerceIn(2, 6)
        val lm = GridLayoutManager(requireContext(), span)
        b.grid.layoutManager = lm
        b.grid.adapter = adapter
        b.grid.addOnScrollListener(object : RecyclerView.OnScrollListener() {
            override fun onScrolled(rv: RecyclerView, dx: Int, dy: Int) {
                if (!loading && !complete && lm.findLastVisibleItemPosition() >= items.size - span * 2) load(append = true)
            }
        })
        feeds.forEach { (f, label) ->
            b.feeds.addView(Chip(requireContext()).apply {
                text = label
                isCheckable = true
                isChecked = f == feed && query == null && category == null
                setOnClickListener {
                    feed = f; query = null; category = null
                    b.categories.clearCheck()
                    load(append = false)
                }
            })
        }
        b.search.setOnEditorActionListener { v, actionId, _ ->
            if (actionId == EditorInfo.IME_ACTION_SEARCH) {
                val q = v.text?.toString()?.trim().orEmpty()
                if (q.length >= 2) {
                    query = q; category = null
                    b.feeds.clearCheck(); b.categories.clearCheck()
                    load(append = false)
                }
                true
            } else false
        }
        b.refresh.setOnRefreshListener { load(append = false) }
        io(b.root, { engine.gbCategories() }) { cats ->
            cats.forEach { c ->
                b.categories.addView(Chip(requireContext()).apply {
                    text = "${c.name} (${c.itemCount})"
                    isCheckable = true
                    setOnClickListener {
                        category = c; query = null
                        b.feeds.clearCheck()
                        load(append = false)
                    }
                })
            }
        }
        load(append = false)
    }

    override fun onDestroyView() {
        _b = null
        super.onDestroyView()
    }

    fun focusSearch() {
        _b?.search?.requestFocus()
    }

    override fun refresh() = load(append = false)

    private fun load(append: Boolean) {
        if (loading) return
        loading = true
        if (!append) { page = 1u; complete = false }
        val p = page
        val f = feed; val q = query; val c = category
        b.refresh.isRefreshing = !append
        b.status.text = when (engine.settings().matureFilter) {
            MatureFilter.HIDE -> "Content GameBanana marks as mature is hidden (Settings)."
            MatureFilter.BLUR -> "Mature content is shown with hidden previews."
            MatureFilter.SHOW -> "Mature content is shown."
        }
        io(b.root, {
            when {
                q != null -> engine.gbSearch(q, p)
                c != null -> engine.gbCategory(c.id, CategorySort.UPDATED, p)
                else -> engine.gbFeed(f, p)
            }
        }, onError = { e ->
            loading = false
            _b?.refresh?.isRefreshing = false
            _b?.status?.text = e.userMessage()
        }) { result ->
            loading = false
            _b ?: return@io
            b.refresh.isRefreshing = false
            if (!append) items.clear()
            items.addAll(result.items.filter { n -> items.none { it.id == n.id } })
            complete = result.isComplete || result.items.isEmpty()
            page = p + 1u
            adapter.submitList(items.toList())
            if (items.isEmpty()) b.status.text = "Nothing to show here."
        }
    }

    private fun open(m: GbModSummary) {
        startActivity(Intent(requireContext(), ModDetailActivity::class.java).putExtra(ModDetailActivity.EXTRA_ID, m.id.toLong()))
    }
}

class ModGridAdapter(private val owner: Fragment, private val onOpen: (GbModSummary) -> Unit) :
    ListAdapter<GbModSummary, ModGridAdapter.VH>(object : DiffUtil.ItemCallback<GbModSummary>() {
        override fun areItemsTheSame(a: GbModSummary, b: GbModSummary) = a.id == b.id
        override fun areContentsTheSame(a: GbModSummary, b: GbModSummary) = a == b
    }) {
    class VH(val b: ItemModBinding) : RecyclerView.ViewHolder(b.root)

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int) = VH(ItemModBinding.inflate(LayoutInflater.from(parent.context), parent, false))

    override fun onBindViewHolder(holder: VH, position: Int) {
        val m = getItem(position)
        val hidePreview = m.visibility != ContentVisibility.SHOW && engine.settings().matureFilter != MatureFilter.SHOW
        holder.b.title.text = m.name
        holder.b.subtitle.text = buildString {
            append("by ${m.submitter}")
            listOfNotNull(m.rootCategory, m.subCategory).joinToString(" › ").takeIf { it.isNotEmpty() }?.let { append("\n$it") }
            append("\n♥ ${m.likes}")
            if (m.dateUpdated > 0) append(" · ${fmtDate(m.dateUpdated)}")
        }
        holder.b.warning.isVisible = hidePreview
        ImageLoader.load(owner.viewLifecycleOwner, if (hidePreview) null else m.thumbnailUrl, holder.b.image, 480)
        holder.b.root.setOnClickListener { onOpen(m) }
    }
}
