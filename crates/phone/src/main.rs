//! Butler on a phone: the chats, files and terminals of the user's own
//! servers. The agents, the projects and the record of every chat stay there.

mod alerts;
mod conversation;
mod look;
mod markdown;
mod pages;
mod phone;
mod reading;
mod saved;
mod shelf;
mod shell;
mod typewriter;
mod vault;

use incular::{platform::AppLifecycleListenerOptions, prelude::*};
use phone::Phone;

fn main() {
    let mut options = WindowOptions::new("Butler");
    // Only for the window on a computer.
    options.initial_logical_size = Size::new(412.0, 892.0);
    let root = pages::Root::new();
    let build = root.clone();
    let mut app = Application::new_with_options(options, move |context| build.view(context))
        .expect("the first frame holds nothing that can fail");
    let phone = Phone::open(app.tokio_handle(), app.dispatcher());
    root.fill(phone.clone());
    let (resting, waking, resuming) = (phone.clone(), phone.clone(), phone);
    app.on_app_lifecycle(AppLifecycleListenerOptions {
        on_hide: Some(Box::new(move || resting.rest())),
        on_show: Some(Box::new(move || waking.wake())),
        // A new window of an app that went on without one only resumes.
        on_resume: Some(Box::new(move || resuming.wake())),
        ..AppLifecycleListenerOptions::default()
    });
    incular::run(app).expect("the phone can show the app");
}
