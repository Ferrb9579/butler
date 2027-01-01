//! The way to this app's Kotlin and back, `Bridge.kt`. Nothing is decided
//! here.
#![expect(
    unsafe_code,
    reason = "Android finds these functions by their exported names"
)]

use super::{
    Place,
    desk::Card,
    watch::{self, Allowed},
};
use crate::phone;
use android_native_keyring_store::AndroidContext;
use butler_protocol::{ServerId, ThreadId};
use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JClass, JObject, JString, JValueOwned},
    sys::jboolean,
};
use std::{path::PathBuf, sync::OnceLock, time::Duration};

struct Bridge {
    vm: JavaVM,
    class: GlobalRef,
    context: AndroidContext,
}

static BRIDGE: OnceLock<Bridge> = OnceLock::new();

/// What keeps the tokens safe needs this.
pub fn context() -> Option<AndroidContext> {
    Some(BRIDGE.get()?.context.clone())
}

// Called by Kotlin.

/// Always first, by whichever part of the app Android starts.
#[unsafe(no_mangle)]
extern "system" fn Java_io_github_ferrb9579_butler_Bridge_connect(
    mut env: JNIEnv<'_>,
    class: JClass<'_>,
    context: JObject<'_>,
    files: JString<'_>,
) {
    if BRIDGE.get().is_some() {
        return;
    }
    let bridge = (|| -> Result<Bridge, Box<dyn std::error::Error>> {
        let files: String = env.get_string(&files)?.into();
        // The same folder that Incular would name once there is a window.
        incular::platform::set_application_data_root(PathBuf::from(files));
        Ok(Bridge {
            vm: env.get_java_vm()?,
            class: env.new_global_ref(&class)?,
            context: AndroidContext::new(&mut env, &context)?,
        })
    })();
    match bridge {
        Ok(bridge) => _ = BRIDGE.set(bridge),
        Err(problem) => {
            let _ = env.throw_new("java/lang/IllegalStateException", problem.to_string());
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_ferrb9579_butler_Bridge_allowed(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    alerts: jboolean,
    runs_freely: jboolean,
) {
    watch::set_allowed(Allowed {
        alerts: alerts != 0,
        runs_freely: runs_freely != 0,
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_ferrb9579_butler_Bridge_begin(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    restarted: jboolean,
) {
    watch::begin(restarted != 0);
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_ferrb9579_butler_Bridge_end(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    watch::end();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_ferrb9579_butler_Bridge_nudge(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    watch::nudge();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_ferrb9579_butler_Bridge_locked(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    locked: jboolean,
) {
    watch::lock(locked != 0);
}

/// An alert was tapped. Another app could send this too, so it opens a chat
/// that the user has and does nothing else.
#[unsafe(no_mangle)]
extern "system" fn Java_io_github_ferrb9579_butler_Bridge_open(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    server: JString<'_>,
    thread: JString<'_>,
) {
    let mut read =
        |text: &JString<'_>| -> Option<String> { Some(env.get_string(text).ok()?.into()) };
    let place = (|| {
        Some(Place {
            server: ServerId(read(&server)?.parse().ok()?),
            thread: ThreadId(read(&thread)?.parse().ok()?),
        })
    })();
    if let Some(place) = place {
        phone::open_from_alert(place);
    }
}

// Calls into Kotlin.

enum Argument<'a> {
    Text(&'a str),
    Flag(bool),
    Number(i64),
}
use Argument::{Flag, Number, Text};

/// Calls one of the functions that `Bridge.kt` has for this.
fn call(name: &str, arguments: &[Argument<'_>]) {
    let Some(bridge) = BRIDGE.get() else { return };
    let kinds = arguments.iter().map(|argument| match argument {
        Text(_) => "Ljava/lang/String;",
        Flag(_) => "Z",
        Number(_) => "J",
    });
    let signature = format!("({})V", kinds.collect::<String>());
    let done = (|| -> jni::errors::Result<()> {
        // Android's own threads are attached already; the alerts' one stays so.
        let mut env = bridge.vm.attach_current_thread_permanently()?;
        env.with_local_frame(16, |env| {
            let values = arguments
                .iter()
                .map(|argument| {
                    Ok(match argument {
                        Text(text) => JValueOwned::Object(env.new_string(text)?.into()),
                        Flag(flag) => JValueOwned::Bool((*flag).into()),
                        Number(number) => JValueOwned::Long(*number),
                    })
                })
                .collect::<jni::errors::Result<Vec<_>>>()?;
            let values: Vec<_> = values.iter().map(JValueOwned::borrow).collect();
            let class = <&JClass<'_>>::from(bridge.class.as_obj());
            let called = env.call_static_method(class, name, signature, &values);
            if env.exception_check()? {
                env.exception_describe()?;
                env.exception_clear()?;
            }
            called.map(|_| ())
        })
    })();
    if let Err(problem) = done {
        eprintln!("could not call {name}: {problem}");
    }
}

pub fn show(card: &Card) {
    call(
        "show",
        &[
            Text(&card.place.server.to_string()),
            Text(&card.place.thread.to_string()),
            Flag(card.waits),
            Text(&card.title),
            Text(&card.words),
            Text(card.discreet),
            Number(card.since_millis.try_into().unwrap_or(i64::MAX)),
            Flag(card.loud),
        ],
    );
}

pub fn clear(place: Place) {
    let Place { server, thread } = place;
    call(
        "clear",
        &[Text(&server.to_string()), Text(&thread.to_string())],
    );
}

/// Starts or ends the service, which answers with `begin` or `end`.
pub fn run(on: bool) {
    call("run", &[Flag(on)]);
}

/// The line that is up as long as the service runs.
pub fn say(words: &str) {
    call("say", &[Text(words)]);
}

pub fn stay_awake(time: Duration) {
    call(
        "stayAwake",
        &[Number(time.as_millis().try_into().unwrap_or(i64::MAX))],
    );
}

/// Into Android's log. Names of chats and servers do not belong there.
pub fn log(words: &str) {
    call("log", &[Text(words)]);
}

pub fn ask_to_alert() {
    call("askToAlert", &[]);
}

pub fn ask_to_run_freely() {
    call("askToRunFreely", &[]);
}

pub fn open_settings() {
    call("openSettings", &[]);
}
