package dev.summ.android.ui

import android.content.Intent
import android.graphics.Typeface
import android.net.Uri
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.method.LinkMovementMethod
import android.text.style.BackgroundColorSpan
import android.text.style.ClickableSpan
import android.text.style.StrikethroughSpan
import android.text.style.StyleSpan
import android.text.style.TypefaceSpan
import android.text.style.UnderlineSpan
import android.view.View
import android.widget.ImageView
import android.widget.LinearLayout
import androidx.lifecycle.LifecycleOwner
import com.google.android.material.color.MaterialColors
import dev.summ.android.ImageLoader
import dev.summ.core.RichBlock
import dev.summ.core.RichSpan

/** Renders sanitized GameBanana descriptions with native text spans (no WebView). */
object RichText {
    fun spans(view: View, list: List<RichSpan>): CharSequence {
        val sb = SpannableStringBuilder()
        val muted = MaterialColors.getColor(view, com.google.android.material.R.attr.colorSurfaceContainerHighest)
        for (s in list) {
            val start = sb.length
            sb.append(s.text)
            val end = sb.length
            if (start == end) continue
            if (s.bold && s.italic) sb.setSpan(StyleSpan(Typeface.BOLD_ITALIC), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            else if (s.bold) sb.setSpan(StyleSpan(Typeface.BOLD), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            else if (s.italic) sb.setSpan(StyleSpan(Typeface.ITALIC), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (s.underline) sb.setSpan(UnderlineSpan(), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (s.strike) sb.setSpan(StrikethroughSpan(), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (s.code) {
                sb.setSpan(TypefaceSpan("monospace"), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                sb.setSpan(BackgroundColorSpan(muted), start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
            s.link?.let { url ->
                sb.setSpan(object : ClickableSpan() {
                    override fun onClick(widget: View) {
                        widget.context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                    }
                }, start, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
        }
        return sb
    }

    fun render(page: Page, root: LinearLayout, owner: LifecycleOwner, blocks: List<RichBlock>, showImages: Boolean) {
        for (b in blocks) {
            when (b) {
                is RichBlock.Heading -> page.text(spans(root, b.spans), if (b.level.toInt() <= 2) com.google.android.material.R.attr.textAppearanceTitleMedium else com.google.android.material.R.attr.textAppearanceTitleSmall)
                is RichBlock.Paragraph -> page.text(spans(root, b.spans)).movementMethod = LinkMovementMethod.getInstance()
                is RichBlock.ListItem -> {
                    val marker = if (b.ordered) "${b.index}. " else "• "
                    val indent = "    ".repeat(b.depth.toInt())
                    page.text(SpannableStringBuilder(indent + marker).append(spans(root, b.spans))).movementMethod = LinkMovementMethod.getInstance()
                }
                is RichBlock.Quote -> page.text(spans(root, b.spans), tone = Tone.MUTED).apply { setPadding(32, paddingTop, 0, paddingBottom) }
                is RichBlock.Code -> page.text(b.text).typeface = Typeface.MONOSPACE
                is RichBlock.Rule -> page.muted("────────")
                is RichBlock.Image -> {
                    val gb = b.url.startsWith("https://images.gamebanana.com/") || b.url.startsWith("https://gamebanana.com/")
                    if (showImages && gb) {
                        val iv = ImageView(root.context).apply {
                            adjustViewBounds = true
                            contentDescription = b.alt
                            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT)
                        }
                        page.add(iv)
                        ImageLoader.load(owner, b.url, iv, 1080)
                    } else {
                        page.muted("[image${b.alt?.let { ": $it" } ?: ""}]${if (gb) "" else " (external, not loaded)"}")
                    }
                }
            }
        }
    }
}
