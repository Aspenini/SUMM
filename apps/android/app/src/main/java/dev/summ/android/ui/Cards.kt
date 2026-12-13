package dev.summ.android.ui

import android.content.Context
import android.content.res.ColorStateList
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.view.isVisible
import androidx.recyclerview.widget.DiffUtil
import androidx.recyclerview.widget.ListAdapter
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.button.MaterialButton
import com.google.android.material.color.MaterialColors
import dev.summ.android.R
import dev.summ.android.databinding.ItemCardBinding

data class CardAction(val label: String, val primary: Boolean = false, val danger: Boolean = false, val enabled: Boolean = true, val run: () -> Unit)

enum class Tone { NORMAL, MUTED, SUCCESS, WARNING, DANGER, INFO }

data class CardItem(
    val id: String,
    val title: String,
    val subtitle: String? = null,
    val detail: String? = null,
    val badge: String? = null,
    val badgeTone: Tone = Tone.MUTED,
    val toggle: Boolean? = null,
    val onToggle: ((Boolean) -> Unit)? = null,
    val progress: Int? = null,
    val actions: List<CardAction> = emptyList(),
    val highlight: Boolean = false,
    val onClick: (() -> Unit)? = null,
) {
    // Callbacks are not compared; the visible content is.
    fun sameContent(o: CardItem) = id == o.id && title == o.title && subtitle == o.subtitle && detail == o.detail && badge == o.badge &&
        toggle == o.toggle && progress == o.progress && highlight == o.highlight && actions.map { it.label to it.enabled } == o.actions.map { it.label to it.enabled }
}

fun toneColor(ctx: Context, tone: Tone): Int = when (tone) {
    Tone.NORMAL -> MaterialColors.getColor(ctx, com.google.android.material.R.attr.colorOnSurface, 0)
    Tone.MUTED -> MaterialColors.getColor(ctx, com.google.android.material.R.attr.colorOnSurfaceVariant, 0)
    Tone.SUCCESS -> ctx.getColor(R.color.summ_success)
    Tone.WARNING -> ctx.getColor(R.color.summ_warning)
    Tone.DANGER -> MaterialColors.getColor(ctx, androidx.appcompat.R.attr.colorError, 0)
    Tone.INFO -> ctx.getColor(R.color.summ_info)
}

fun actionButton(ctx: Context, a: CardAction): MaterialButton {
    val style = if (a.primary) com.google.android.material.R.attr.materialButtonStyle else com.google.android.material.R.attr.materialButtonOutlinedStyle
    return MaterialButton(ctx, null, style).apply {
        text = a.label
        isEnabled = a.enabled
        if (a.danger && !a.primary) setTextColor(toneColor(ctx, Tone.DANGER))
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { marginEnd = (8 * ctx.resources.displayMetrics.density).toInt() }
        setOnClickListener { a.run() }
    }
}

fun bindCard(b: ItemCardBinding, item: CardItem) {
    val ctx = b.root.context
    b.title.text = item.title
    b.subtitle.text = item.subtitle
    b.subtitle.isVisible = !item.subtitle.isNullOrEmpty()
    b.detail.text = item.detail
    b.detail.isVisible = !item.detail.isNullOrEmpty()
    b.badge.text = item.badge
    b.badge.isVisible = item.badge != null
    b.badge.setTextColor(toneColor(ctx, item.badgeTone))
    // Cards share view IDs, so Android must not restore switch state by ID after recreate():
    // the engine is the source of truth.
    b.toggle.isSaveEnabled = false
    b.toggle.setOnCheckedChangeListener(null)
    b.toggle.isVisible = item.toggle != null
    b.toggle.isChecked = item.toggle == true
    b.toggle.setOnCheckedChangeListener { _, v -> item.onToggle?.invoke(v) }
    b.progress.isVisible = item.progress != null
    item.progress?.let { b.progress.setProgressCompat(it, true) }
    b.actions.removeAllViews()
    item.actions.forEach { b.actions.addView(actionButton(ctx, it)) }
    b.actionsScroll.isVisible = item.actions.isNotEmpty()
    b.root.strokeWidth = if (item.highlight) (2 * ctx.resources.displayMetrics.density).toInt() else (1 * ctx.resources.displayMetrics.density).toInt()
    if (item.highlight) b.root.setStrokeColor(ColorStateList.valueOf(MaterialColors.getColor(ctx, androidx.appcompat.R.attr.colorPrimary, 0)))
    else b.root.setStrokeColor(ctx.getColorStateList(R.color.card_stroke))
    b.root.isClickable = item.onClick != null
    b.root.isFocusable = item.onClick != null || item.actions.isEmpty()
    b.root.setOnClickListener(item.onClick?.let { c -> View.OnClickListener { c() } })
}

class CardAdapter : ListAdapter<CardItem, CardAdapter.VH>(object : DiffUtil.ItemCallback<CardItem>() {
    override fun areItemsTheSame(a: CardItem, b: CardItem) = a.id == b.id
    override fun areContentsTheSame(a: CardItem, b: CardItem) = a.sameContent(b)
}) {
    class VH(val b: ItemCardBinding) : RecyclerView.ViewHolder(b.root)

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int) = VH(ItemCardBinding.inflate(LayoutInflater.from(parent.context), parent, false))
    override fun onBindViewHolder(holder: VH, position: Int) = bindCard(holder.b, getItem(position))
}

/** Builders for the scrollable detail pages. */
class Page(private val root: LinearLayout) {
    private val ctx = root.context
    private val dp = ctx.resources.displayMetrics.density

    fun clear() = root.removeAllViews()

    fun heading(text: String): TextView = text(text, com.google.android.material.R.attr.textAppearanceTitleLarge).apply { setPadding(0, (16 * dp).toInt(), 0, (4 * dp).toInt()) }

    fun text(text: CharSequence, appearance: Int = com.google.android.material.R.attr.textAppearanceBodyMedium, tone: Tone = Tone.NORMAL): TextView {
        val tv = TextView(ctx)
        val a = ctx.obtainStyledAttributes(intArrayOf(appearance))
        val res = a.getResourceId(0, 0)
        a.recycle()
        if (res != 0) tv.setTextAppearance(res)
        tv.text = text
        if (tone != Tone.NORMAL) tv.setTextColor(toneColor(ctx, tone))
        tv.setPadding(0, (2 * dp).toInt(), 0, (2 * dp).toInt())
        root.addView(tv)
        return tv
    }

    fun muted(text: CharSequence) = text(text, com.google.android.material.R.attr.textAppearanceBodySmall, Tone.MUTED)

    fun card(item: CardItem): View {
        val b = ItemCardBinding.inflate(LayoutInflater.from(ctx), root, false)
        bindCard(b, item)
        root.addView(b.root)
        return b.root
    }

    fun buttons(vararg actions: CardAction): LinearLayout {
        val row = LinearLayout(ctx).apply { orientation = LinearLayout.HORIZONTAL; setPadding(0, (6 * dp).toInt(), 0, (6 * dp).toInt()) }
        actions.forEach { row.addView(actionButton(ctx, it)) }
        // Scrolls sideways when the buttons do not fit (phones, large font sizes).
        root.addView(android.widget.HorizontalScrollView(ctx).apply { isHorizontalScrollBarEnabled = false; isFillViewport = false; addView(row) })
        return row
    }

    fun add(v: View): View {
        root.addView(v)
        return v
    }
}
