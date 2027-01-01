package io.github.ferrb9579.butler

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** Starts listening again after the phone was off or the app was updated, and looks in now and then. */
class Starter : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            LOOK -> if (Listening.isRunning) {
                Listening.stayAwake(5_000)
                Bridge.nudge()
                Listening.lookLater(context)
            } else {
                Listening.run(context, true)
            }
            // The service ends itself at once if the user wants no alerts.
            Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED ->
                Listening.run(context, true, intent.action)
        }
    }

    companion object {
        const val LOOK = "io.github.ferrb9579.butler.LOOK"
    }
}
