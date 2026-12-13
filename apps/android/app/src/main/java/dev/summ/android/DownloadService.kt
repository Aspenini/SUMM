package dev.summ.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import dev.summ.core.DownloadState
import dev.summ.core.EngineEvent

/** Keeps downloads running while SUMM is in the background and shows their progress. */
class DownloadService : Service() {
    private val listener: (EngineEvent) -> Unit = { e -> if (e is EngineEvent.DownloadChanged) update() }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CHANNEL, getString(R.string.downloads_channel), NotificationManager.IMPORTANCE_LOW))
        val type = if (Build.VERSION.SDK_INT >= 29) ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC else 0
        ServiceCompat.startForeground(this, ID, build(), type)
        SummApplication.instance.addListener(listener)
        update()
    }

    override fun onDestroy() {
        SummApplication.instance.removeListener(listener)
        running = false
        super.onDestroy()
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        // Android 15 limits dataSync services; stop cleanly. Downloads resume later.
        stopSelf()
    }

    private fun build(): Notification {
        val active = engine.downloads().filter { it.state == DownloadState.RUNNING || it.state == DownloadState.QUEUED || it.state == DownloadState.VERIFYING }
        val done = active.sumOf { it.bytesDone.toLong() }
        val total = active.sumOf { (it.bytesTotal ?: 0uL).toLong() }
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java).putExtra(MainActivity.EXTRA_SECTION, R.id.nav_downloads), PendingIntent.FLAG_IMMUTABLE)
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_downloads)
            .setContentTitle(if (active.size == 1) active[0].label else "Downloading ${active.size} files")
            .setContentText(if (total > 0) "${fmtBytes(done)} of ${fmtBytes(total)}" else fmtBytes(done))
            .setProgress(100, if (total > 0) (done * 100 / total).toInt() else 0, total <= 0)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(open)
            .build()
    }

    private fun update() {
        val active = engine.downloads().any { it.state == DownloadState.RUNNING || it.state == DownloadState.QUEUED || it.state == DownloadState.VERIFYING }
        if (!active) {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
            stopSelf()
            return
        }
        getSystemService(NotificationManager::class.java).notify(ID, build())
    }

    companion object {
        private const val CHANNEL = "downloads"
        private const val ID = 1
        @Volatile private var running = false

        fun ensureRunning(context: Context) {
            if (running) return
            running = true
            try {
                ContextCompat.startForegroundService(context, Intent(context, DownloadService::class.java))
            } catch (e: Exception) {
                // Starting from the background is not allowed on newer Android versions;
                // downloads still continue while the app is open.
                running = false
            }
        }
    }
}
