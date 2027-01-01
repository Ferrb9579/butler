package io.github.ferrb9579.butler

import android.content.Context
import android.util.Log

/**
 * The way to Rust and back: `src/alerts/android.rs` has the other side. Rust decides what is told
 * and when. It can call from any thread, and nothing here calls back before it returns.
 */
object Bridge {
    init {
        // The same library that the window loads, which then finds it loaded.
        System.loadLibrary("incular_app")
    }

    private lateinit var context: Context

    /** Always first, by whichever part of the app Android starts. */
    fun connect(context: Context) {
        this.context = context.applicationContext
        connect(this.context, this.context.filesDir.absolutePath)
        reportAllowed()
    }

    /** Tells Rust what Android lets the app do. The user can change it in Android's settings. */
    fun reportAllowed() = allowed(Alerts.areAllowed(context), Listening.runsFreely(context))

    // In Rust.

    @JvmStatic private external fun connect(context: Context, files: String)

    @JvmStatic private external fun allowed(alerts: Boolean, runsFreely: Boolean)

    /** The service runs. [restarted] after the phone was off. */
    @JvmStatic external fun begin(restarted: Boolean)

    @JvmStatic external fun end()

    /** Look whether the servers are still there. */
    @JvmStatic external fun nudge()

    @JvmStatic external fun locked(locked: Boolean)

    /** The alert of this chat was tapped. */
    @JvmStatic external fun open(server: String, thread: String)

    // Called by Rust.

    @JvmStatic
    fun show(
        server: String,
        thread: String,
        waits: Boolean,
        title: String,
        words: String,
        discreet: String,
        since: Long,
        loud: Boolean,
    ) = Alerts.show(context, server, thread, waits, title, words, discreet, since, loud)

    @JvmStatic fun clear(server: String, thread: String) = Alerts.clear(context, server, thread)

    @JvmStatic fun run(on: Boolean) = Listening.run(context, on)

    @JvmStatic fun say(words: String) = Listening.say(words)

    @JvmStatic fun stayAwake(millis: Long) = Listening.stayAwake(millis)

    @JvmStatic fun log(words: String) {
        Log.i("ButlerAlerts", words)
    }

    @JvmStatic fun askToAlert() = MainActivity.askToAlert()

    @JvmStatic fun askToRunFreely() = MainActivity.askToRunFreely()

    @JvmStatic fun openSettings() = MainActivity.openSettings()
}
