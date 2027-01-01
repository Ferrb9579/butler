package io.github.ferrb9579.butler

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock

/** What is up in Android's list of notifications. */
internal object Alerts {
    private const val WAITS = "waits"
    private const val NEWS = "news"
    private const val SERVICE = "service"

    /** Each chat's alert is this one, under the chat's own tag. */
    private const val ALERT = 1
    const val LISTENING = 2
    private const val STOPPED = 3

    /**
     * Android drops changes that come faster than five in a second, and says so only in its log.
     * With many alerts up, locking the phone would then leave some of the names there.
     */
    private const val BETWEEN = 300L
    private val thread by lazy { Handler(HandlerThread("notify").apply { start() }.looper) }
    private val queue = LinkedHashMap<String, Queued>()
    private var nextAt = 0L

    private class Queued(val loud: Boolean, val put: (loud: Boolean) -> Unit)

    /** Only the newest for each key, which stays loud if the one before it was not heard yet. */
    fun soon(key: String, loud: Boolean = false, put: (loud: Boolean) -> Unit) = synchronized(queue) {
        val wasIdle = queue.isEmpty()
        queue[key] = Queued(loud || queue[key]?.loud == true, put)
        if (wasIdle) thread.postAtTime(::putNext, maxOf(nextAt, SystemClock.uptimeMillis()))
    }

    private fun putNext() = synchronized(queue) {
        val (key, next) = queue.entries.firstOrNull() ?: return
        queue.remove(key)
        next.put(next.loud)
        nextAt = SystemClock.uptimeMillis() + BETWEEN
        if (queue.isNotEmpty()) thread.postAtTime(::putNext, nextAt)
    }

    private fun manager(context: Context) = context.getSystemService(NotificationManager::class.java)

    fun areAllowed(context: Context) = manager(context).areNotificationsEnabled()

    private fun makeChannels(context: Context) {
        val waits = NotificationChannel(WAITS, "An agent needs you", NotificationManager.IMPORTANCE_HIGH)
        waits.description = "It waits for an approval or an answer"
        val news = NotificationChannel(NEWS, "An agent is done", NotificationManager.IMPORTANCE_DEFAULT)
        news.description = "Also when it ended with a problem"
        val service = NotificationChannel(SERVICE, "Listening for alerts", NotificationManager.IMPORTANCE_MIN)
        service.description = "Android wants this to be seen while Butler listens. You can turn it off."
        service.setShowBadge(false)
        manager(context).createNotificationChannels(listOf(waits, news, service))
    }

    fun show(
        context: Context,
        server: String,
        thread: String,
        waits: Boolean,
        title: String,
        words: String,
        discreet: String,
        since: Long,
        loud: Boolean,
    ) = soon("$server/$thread", loud) { isLoud ->
        put(context, server, thread, waits, title, words, discreet, since, isLoud)
    }

    private fun put(
        context: Context,
        server: String,
        thread: String,
        waits: Boolean,
        title: String,
        words: String,
        discreet: String,
        since: Long,
        loud: Boolean,
    ) {
        val tag = "$server/$thread"
        val manager = manager(context)
        // One that the user wiped away must not come back because the phone was locked.
        if (!loud && manager.activeNotifications.none { it.tag == tag }) return
        makeChannels(context)
        val open = Intent(context, MainActivity::class.java)
            .setAction(MainActivity.OPEN_CHAT)
            // Makes the intents of two chats different ones.
            .setData(Uri.fromParts("butler", tag, null))
            .putExtra(MainActivity.SERVER, server)
            .putExtra(MainActivity.THREAD, thread)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        val builder = base(context, if (waits) WAITS else NEWS)
            // Each in a group of its own. Else Android folds four of them into one, and a tap on
            // that leads to no chat.
            .setGroup(tag)
            .setContentIntent(PendingIntent.getActivity(context, 0, open, flags))
            .setAutoCancel(true)
            .setOnlyAlertOnce(!loud)
            .setWhen(since)
            .setShowWhen(true)
            .setCategory(if (waits) Notification.CATEGORY_MESSAGE else Notification.CATEGORY_STATUS)
        val hidden = base(context, if (waits) WAITS else NEWS).setContentTitle(discreet).build()
        builder.setContentTitle(title).setVisibility(Notification.VISIBILITY_PRIVATE).setPublicVersion(hidden)
        if (words.isNotEmpty()) builder.setContentText(words)
        manager.notify(tag, ALERT, builder.build())
    }

    fun clear(context: Context, server: String, thread: String) = synchronized(queue) {
        queue.remove("$server/$thread")
        manager(context).cancel("$server/$thread", ALERT)
    }

    /** Nobody would notice that no alerts come any more. A tap opens the app, which then may listen. */
    fun sayStopped(context: Context) {
        makeChannels(context)
        val open = Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val notification = base(context, NEWS)
            .setGroup(SERVICE)
            .setContentTitle("No alerts for now")
            .setContentText("Android stopped Butler in the background. Tap to go on.")
            .setContentIntent(PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE))
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
            .build()
        manager(context).notify(STOPPED, notification)
    }

    fun clearStopped(context: Context) = manager(context).cancel(STOPPED)

    /** What Android wants to be there as long as the service runs. */
    fun listening(context: Context, words: String): Notification {
        makeChannels(context)
        val open = Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val builder = base(context, SERVICE)
        // Else it takes Android ten seconds.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            builder.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
        }
        return builder
            .setGroup(SERVICE)
            .setContentTitle(words)
            .setContentIntent(PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE))
            .setOngoing(true)
            .setShowWhen(false)
            .setVisibility(Notification.VISIBILITY_SECRET)
            .build()
    }

    private fun base(context: Context, channel: String) =
        Notification.Builder(context, channel)
            .setSmallIcon(R.drawable.ic_alert)
            .setColor(context.getColor(R.color.butler_blue))
}
