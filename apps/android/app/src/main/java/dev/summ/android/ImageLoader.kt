package dev.summ.android

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import android.widget.ImageView
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Loads GameBanana images through the engine's image cache (gamebanana.com hosts only). */
object ImageLoader {
    private val memory = object : LruCache<String, Bitmap>(24 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap) = value.byteCount
    }

    fun load(owner: LifecycleOwner, url: String?, into: ImageView, maxPx: Int = 640) {
        into.tag = url
        into.setImageDrawable(null)
        if (url == null) return
        memory.get(url)?.let { into.setImageBitmap(it); return }
        owner.lifecycleScope.launch {
            val bmp = withContext(Dispatchers.IO) {
                runCatching {
                    val path = engine.gbImage(url)
                    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                    BitmapFactory.decodeFile(path, bounds)
                    var sample = 1
                    while (bounds.outWidth / (sample * 2) >= maxPx) sample *= 2
                    BitmapFactory.decodeFile(path, BitmapFactory.Options().apply { inSampleSize = sample })
                }.getOrNull()
            }
            if (bmp != null) {
                memory.put(url, bmp)
                if (into.tag == url) into.setImageBitmap(bmp)
            }
        }
    }
}
