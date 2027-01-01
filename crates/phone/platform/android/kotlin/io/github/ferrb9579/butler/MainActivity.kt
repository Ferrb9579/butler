package io.github.ferrb9579.butler

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.util.Log
import dev.incular.IncularActivity
import java.lang.ref.WeakReference

/** Incular's window, which also opens the chat of an alert and asks Android for what alerts need. */
class MainActivity : IncularActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        Bridge.connect(this)
        here = WeakReference(this)
        // Android repeats an old intent when it brings the app back or the user picks it from the
        // recent apps.
        val again = savedInstanceState != null || intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
        if (!again) openChat(intent)
        super.onCreate(savedInstanceState)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        openChat(intent)
    }

    override fun onResume() {
        super.onResume()
        here = WeakReference(this)
        // The user may come back from Android's settings.
        Bridge.reportAllowed()
    }

    override fun onRequestPermissionsResult(code: Int, permissions: Array<out String>, results: IntArray) {
        super.onRequestPermissionsResult(code, permissions, results)
        Bridge.reportAllowed()
    }

    private fun openChat(intent: Intent) {
        if (intent.action != OPEN_CHAT) return
        val server = intent.getStringExtra(SERVER) ?: return
        val thread = intent.getStringExtra(THREAD) ?: return
        Bridge.open(server, thread)
    }

    companion object {
        const val OPEN_CHAT = "io.github.ferrb9579.butler.OPEN_CHAT"
        const val SERVER = "server"
        const val THREAD = "thread"

        private var here = WeakReference<Activity>(null)

        fun askToAlert() = withActivity {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                it.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 0)
            }
        }

        // Google's store allows this to few apps, and this one is in no store. Android asks the user.
        @SuppressLint("BatteryLife")
        fun askToRunFreely() = withActivity {
            val ask = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS)
            it.startActivity(ask.setData(Uri.fromParts("package", it.packageName, null)))
        }

        fun openSettings() = withActivity {
            val open = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
            it.startActivity(open.putExtra(Settings.EXTRA_APP_PACKAGE, it.packageName))
        }

        private fun withActivity(act: (Activity) -> Unit) {
            val activity = here.get() ?: return
            activity.runOnUiThread {
                try {
                    act(activity)
                } catch (missing: ActivityNotFoundException) {
                    Log.w("ButlerAlerts", "this phone has no such page", missing)
                }
            }
        }
    }
}
