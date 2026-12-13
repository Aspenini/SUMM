package dev.summ.android

import android.app.Application
import android.os.Handler
import android.os.Looper
import dev.summ.core.DownloadState
import dev.summ.core.EngineEvent
import dev.summ.engine.EngineListener
import dev.summ.engine.SummEngine
import java.util.concurrent.CopyOnWriteArraySet

/** Holds the shared engine (the same Rust backend the desktop app uses). */
class SummApplication : Application() {
    lateinit var engine: SummEngine
        private set
    lateinit var bridge: SafBridgeImpl
        private set
    var startupError: String? = null
        private set

    private val main = Handler(Looper.getMainLooper())
    private val listeners = CopyOnWriteArraySet<(EngineEvent) -> Unit>()

    override fun onCreate() {
        super.onCreate()
        instance = this
        bridge = SafBridgeImpl(contentResolver)
        try {
            engine = SummEngine(filesDir.resolve("summ").absolutePath, cacheDir.resolve("summ").absolutePath, bridge)
            engine.setListener(object : EngineListener {
                override fun onEvent(event: EngineEvent) {
                    main.post { dispatch(event) }
                }
            })
        } catch (e: Exception) {
            startupError = e.userMessage()
        }
    }

    val ready: Boolean get() = this::engine.isInitialized

    private fun dispatch(event: EngineEvent) {
        if (event is EngineEvent.DownloadChanged) {
            val s = event.download.state
            if (s == DownloadState.QUEUED || s == DownloadState.RUNNING || s == DownloadState.VERIFYING) {
                DownloadService.ensureRunning(this)
            }
        }
        listeners.forEach { it(event) }
    }

    fun addListener(l: (EngineEvent) -> Unit) = listeners.add(l)
    fun removeListener(l: (EngineEvent) -> Unit) = listeners.remove(l)

    companion object {
        lateinit var instance: SummApplication
            private set
    }
}

val engine: SummEngine get() = SummApplication.instance.engine
