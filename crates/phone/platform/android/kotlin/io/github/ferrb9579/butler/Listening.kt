package io.github.ferrb9579.butler

import android.app.AlarmManager
import android.app.KeyguardManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log

/**
 * Keeps the app's process there, so that Rust can listen to the servers while nobody looks at the
 * app. It tells Rust what the phone does meanwhile; the connections themselves are Rust's.
 */
class Listening : Service() {
    private val power by lazy { getSystemService(PowerManager::class.java) }
    private val network by lazy { getSystemService(ConnectivityManager::class.java) }

    /** Ends by itself after the time that each use gives. */
    private val awake by lazy {
        power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "butler:alerts").apply { setReferenceCounted(false) }
    }

    private val networkChanges = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) = Bridge.nudge()
    }

    private val screenChanges = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            when (intent.action) {
                // The lock itself can come seconds later, and nothing would say so.
                Intent.ACTION_SCREEN_OFF -> {
                    // For as long as it takes to change the words of all that is up.
                    stayAwake(5_000)
                    Bridge.locked(true)
                }
                Intent.ACTION_USER_PRESENT -> Bridge.locked(false)
                Intent.ACTION_SCREEN_ON -> {
                    if (!isLocked()) Bridge.locked(false)
                    Bridge.nudge()
                }
            }
        }
    }

    /** Puts up the line that Android wants to see while the service runs, or changes it. */
    private fun stand(words: String) {
        val notification = Alerts.listening(this, words)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(Alerts.LISTENING, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(Alerts.LISTENING, notification)
        }
    }

    private fun isLocked() = getSystemService(KeyguardManager::class.java).isKeyguardLocked

    override fun onCreate() {
        super.onCreate()
        try {
            stand("Connecting")
        } catch (refused: IllegalStateException) {
            // Android brought the service back at a moment when it lets no app do this. The next
            // look at it, or opening the app, tries again.
            Log.w(TAG, "may not listen now", refused)
            Alerts.sayStopped(this)
            lookLater(this)
            stopSelf()
            return
        }
        here = this
        Alerts.clearStopped(this)
        Bridge.connect(this)
        network.registerDefaultNetworkCallback(networkChanges)
        registerReceiver(
            screenChanges,
            IntentFilter().apply {
                addAction(Intent.ACTION_SCREEN_OFF)
                addAction(Intent.ACTION_SCREEN_ON)
                addAction(Intent.ACTION_USER_PRESENT)
            },
        )
        Bridge.locked(!power.isInteractive || isLocked())
        lookLater(this)
        Log.i(TAG, "listening")
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (here !== this) return START_NOT_STICKY
        Bridge.begin(intent?.action == Intent.ACTION_BOOT_COMPLETED)
        return START_STICKY
    }

    override fun onDestroy() {
        if (here === this) {
            here = null
            network.unregisterNetworkCallback(networkChanges)
            unregisterReceiver(screenChanges)
            Bridge.end()
            if (awake.isHeld) awake.release()
            Log.i(TAG, "no longer listening")
        }
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        private const val TAG = "ButlerAlerts"

        /** As long as Rust waits at most. Android allows no more often while the phone lies still. */
        private const val LOOK_EVERY = 10 * 60 * 1000L

        @Volatile private var here: Listening? = null

        val isRunning get() = here != null

        fun runsFreely(context: Context) =
            context.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName)

        fun run(context: Context, on: Boolean, reason: String? = null) {
            val service = Intent(context, Listening::class.java).setAction(reason)
            if (!on) {
                context.getSystemService(AlarmManager::class.java).cancel(look(context))
                Alerts.clearStopped(context)
                context.stopService(service)
                return
            }
            try {
                context.startForegroundService(service)
            } catch (refused: IllegalStateException) {
                Log.w(TAG, "may not start now", refused)
                Alerts.sayStopped(context)
                lookLater(context)
            }
        }

        fun say(words: String) = Alerts.soon("listening") {
            try {
                here?.stand(words)
            } catch (refused: IllegalStateException) {
                Log.w(TAG, "may not change the line", refused)
            }
        }

        fun stayAwake(millis: Long) {
            here?.awake?.acquire(millis)
        }

        private fun look(context: Context): PendingIntent {
            val intent = Intent(context, Starter::class.java).setAction(Starter.LOOK)
            return PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
        }

        /** The clock of a sleeping phone's programs stands still, but this one goes on. */
        fun lookLater(context: Context) {
            context.getSystemService(AlarmManager::class.java).setAndAllowWhileIdle(
                AlarmManager.ELAPSED_REALTIME_WAKEUP,
                SystemClock.elapsedRealtime() + LOOK_EVERY,
                look(context),
            )
        }
    }
}
