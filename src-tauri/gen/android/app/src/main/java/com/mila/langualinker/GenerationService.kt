package com.mila.langualinker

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
import android.util.Log
import androidx.core.app.NotificationCompat

/**
 * Foreground service shown while the AI generation queue runs (Rust `LlmService` runner, see
 * `src-tauri/src/native.rs` `background_work`). It does no work itself: the ongoing notification
 * tells the learner that associations are being generated in the background, and the foreground
 * state keeps the process alive while the app is in the background (on-device generation takes
 * a minute or more per request). Tapping it opens the queue screen.
 */
class GenerationService : Service() {
  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    val waiting = intent?.getIntExtra(EXTRA_WAITING, 0) ?: 0
    val notification = build(this, waiting)
    try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
      } else {
        startForeground(NOTIFICATION_ID, notification)
      }
    } catch (error: Exception) {
      // Android 12+ refuses a start from the background; the queue still runs while it can.
      Log.w(TAG, "foreground service refused: ${error.javaClass.simpleName}")
      stopSelf()
    }
    // Never restarted by the system: the queue resumes when the app starts again.
    return START_NOT_STICKY
  }

  override fun onTimeout(startId: Int, fgsType: Int) {
    // Android 15 limits dataSync services to six hours a day.
    stopSelf()
  }

  companion object {
    private const val TAG = "GenerationService"
    private const val CHANNEL_ID = "ai-generation"
    private const val NOTIFICATION_ID = 16_001
    private const val EXTRA_WAITING = "waiting"
    /** Read by `NativePlugin.capture`: the screen a tap on the notification opens. */
    const val EXTRA_URL = "com.mila.langualinker.url"
    const val QUEUE_URL = "langualinker://app/settings/ai-queue"

    @Volatile
    private var running = false

    /** Starts or updates the service (`active`) or stops it. Safe from any thread. */
    fun update(context: Context, active: Boolean, waiting: Int) {
      val app = context.applicationContext
      val intent = Intent(app, GenerationService::class.java)
      if (!active) {
        if (running) app.stopService(intent)
        running = false
        return
      }
      intent.putExtra(EXTRA_WAITING, waiting)
      try {
        if (running) {
          // Already in the foreground: only the text changes.
          val manager = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
          manager.notify(NOTIFICATION_ID, build(app, waiting))
        } else {
          app.startForegroundService(intent)
          running = true
        }
      } catch (error: Exception) {
        Log.w(TAG, "foreground service not started: ${error.javaClass.simpleName}")
        running = false
      }
    }

    private fun build(context: Context, waiting: Int): Notification {
      val manager = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
      if (manager.getNotificationChannel(CHANNEL_ID) == null) {
        val channel = NotificationChannel(
          CHANNEL_ID,
          context.getString(R.string.generation_channel),
          NotificationManager.IMPORTANCE_LOW,
        )
        channel.setShowBadge(false)
        manager.createNotificationChannel(channel)
      }
      val open = Intent(context, MainActivity::class.java)
        .setAction(Intent.ACTION_VIEW)
        .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        .putExtra(EXTRA_URL, QUEUE_URL)
      val tap = PendingIntent.getActivity(
        context,
        NOTIFICATION_ID,
        open,
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )
      val text = if (waiting > 0) {
        context.resources.getQuantityString(R.plurals.generation_waiting, waiting, waiting)
      } else {
        context.getString(R.string.generation_last)
      }
      return NotificationCompat.Builder(context, CHANNEL_ID)
        .setSmallIcon(R.drawable.ic_stat_generating)
        .setContentTitle(context.getString(R.string.generation_title))
        .setContentText(text)
        .setContentIntent(tap)
        .setOngoing(true)
        .setOnlyAlertOnce(true)
        .setSilent(true)
        .setProgress(0, 0, true)
        .setCategory(NotificationCompat.CATEGORY_PROGRESS)
        .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
        .build()
    }
  }
}
