package dev.summ.android

import android.view.View
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.lifecycleScope
import com.google.android.material.snackbar.Snackbar
import dev.summ.engine.SummFfiException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Readable message for engine errors. */
fun Throwable.userMessage(): String = when (this) {
    is SummFfiException.Failed -> detail
    else -> message ?: javaClass.simpleName
}

fun Throwable.kind(): String? = (this as? SummFfiException.Failed)?.kind

/**
 * Runs engine work off the main thread and delivers the result on it. Failures are shown
 * in a snackbar on [anchor] unless [onError] handles them.
 */
fun <T> LifecycleOwner.io(
    anchor: View?,
    work: () -> T,
    onError: ((Throwable) -> Unit)? = null,
    done: (T) -> Unit,
): Job = lifecycleScope.launch {
    val r = withContext(Dispatchers.IO) { runCatching(work) }
    r.onSuccess(done).onFailure { e ->
        if (onError != null) onError(e) else anchor?.let { Snackbar.make(it, e.userMessage(), Snackbar.LENGTH_LONG).show() }
    }
}

fun View.snack(text: String) {
    val bar = Snackbar.make(this, text, if (text.length > 80) 8000 else Snackbar.LENGTH_LONG)
    bar.view.findViewById<android.widget.TextView>(com.google.android.material.R.id.snackbar_text)?.maxLines = 6
    bar.show()
}
