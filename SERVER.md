# Butler's server

`butler-server` runs the agents on a Linux computer of your own. The desktop app
connects to it, and so can other apps later. Work goes on while every app is
closed.

## Set it up

Any Linux computer will do, x86_64 or ARM. Use the download or the container,
then pair the app.

Both are made and tested by the [Server workflow](.github/workflows/server.yml).
Open its latest run on GitHub, signed in, and take the one you want from
Artifacts. `aarch64` is for ARM:

| Artifact | Holds |
| --- | --- |
| `butler-server-linux-x86_64` | The program, which needs nothing else installed, and its systemd service |
| `butler-server-image-x86_64` | The container image |

They come as a `.zip` with a `.tar.gz` in it. GitHub keeps them for 90 days. To
make them yourself, with nothing but Docker:

```sh
docker build --target download --output dist .   # the download, in dist/
docker build -t butler-server .                  # the image
```

### The download

Run these as the user whose agents and projects it should use:

```sh
mkdir -p ~/.local/bin ~/.config/systemd/user
tar -xzf butler-server-linux-x86_64.tar.gz
mv butler-server ~/.local/bin/
mv butler-server.service ~/.config/systemd/user/

# Lets your other devices in. Leave it out to try the server on this computer.
sed -i "s/127.0.0.1/$(tailscale ip -4)/" ~/.config/systemd/user/butler-server.service

systemctl --user enable --now butler-server
loginctl enable-linger                       # keeps it running while you are signed out

~/.local/bin/butler-server project add ~/code/web-shop   # a folder that agents may start in
~/.local/bin/butler-server pair                          # a code for one device
```

The agents must be installed and signed in as the same user. For a newer version,
replace the program and run `systemctl --user restart butler-server`.

### The container

With [`compose.yaml`](compose.yaml) from this repository in the current folder:

```sh
docker load -i butler-server-image-x86_64.tar.gz   # or let the next step build it, in a checkout
echo "BUTLER_ADDRESS=$(tailscale ip -4)" > .env    # leave it out to try it on this computer
docker compose up -d
```

The image has Git, `gh` and ssh, but no agents. They go into the container's home
folder, and you sign in to them there once:

```sh
docker compose exec butler bash

curl -fsSL https://claude.ai/install.sh | bash             # Claude Code
claude                                                     # shows a link to sign in
curl -fsSL https://chatgpt.com/codex/install.sh | sh       # Codex
codex login --device-auth                                  # shows a link and a code

gh auth login && gh auth setup-git                         # for pushing and pull requests
git clone https://github.com/you/web-shop
butler-server project add web-shop
butler-server pair                                         # a code for one device
```

- **Everything that lasts is in the volume `butler`**, which is that home folder:
  the server's records, agents, sign-ins and projects. A new image or container
  goes on where the last one was. `docker compose down -v` deletes it all.
- **Whoever can read the volume can use the sign-ins.** Keep copies of it as safe
  as a password.
- **Codex's code sign-in** has to be switched on first, in ChatGPT's security
  settings.
- **Codex needs four more lines** in `compose.yaml`, which are there to uncomment.
  Without them it cannot make its sandbox, and its commands can fail in every mode
  but Full access. They loosen what Docker holds back. Ubuntu 24.04 and later also
  need `sudo sysctl kernel.apparmor_restrict_unprivileged_userns=0` on the host,
  and the same setting in a file in `/etc/sysctl.d` to keep it.
- **Other programs that projects need** go into an image of your own: start from
  `FROM butler-server`, add `USER root`, install them, and end with `USER butler`.
- **If Docker starts before Tailscale**, the address is not there yet and the
  container stays off. `docker compose up -d` starts it.

### Pair the app

In the app, open Settings > Environments and type the address and the code. A new
thread then has a choice of where it runs, under the message box. Files, changes,
Git, branches and terminals beside such a thread are the server's.

`butler-server devices` lists what has access, and `butler-server revoke ID`
takes it away at once, also from a connected app. In the container, put
`docker compose exec butler` in front.

### The Android app

It needs Android 8 or newer on a 64-bit phone. Open the latest run of the
[Android workflow](.github/workflows/android.yml) on GitHub, signed in, and take
`butler-android` from Artifacts. The `.zip` holds `butler.apk`. Open that on the
phone; Android asks once whether this source may install apps. It is signed with a
debug key, so Android may warn about it, and it is in no store.

A newer one goes over it and keeps the pairing only if both were signed with the
same key. That key is kept between the builds of one branch, until a week passes
without one. Otherwise remove the old app first, and pair again.

To reach the server the phone has to be in the same Tailscale network, with the
Tailscale app on. Then run `butler-server pair` and type the address and the code
in the app.

**Alerts.** The app offers them in the first chat in which an agent works; later
they are under the bell on the first page. The phone then tells when an agent
needs an approval, asks a question, is done or ends with a problem. There is
nothing to set up on the server, which has to be as new as the app. Two things
help them come in time:

- On the app's page for alerts, **Let Butler run in the background**. Android then
  starts it again sooner if it was ended. Some makers, Samsung and Xiaomi among
  them, have a switch of their own for this in the phone's battery settings.
- Keep Tailscale on, as its always-on VPN if the phone has that.

**Files, changes and terminals.** The folder on the first page lists the server's
projects, and the one in a chat opens that chat's project. Folders, text with
colors, pictures and Markdown pages can be read and searched there, and **Changes**
compares them with the last commit or the whole branch. They are for reading; a
terminal can do the rest. **Terminals** are the server's own, the same ones that
the desktop app shows. Above the keyboard is a row of keys that it lacks: tap Ctrl
or Alt for the next key, twice to keep it on. What runs in a terminal goes on with
the app closed. The server should be as new as the app: an older one leaves files
out of the changes in a project that has more than 512.

To build it yourself: Rust with the targets `aarch64-linux-android` and
`x86_64-linux-android`, JDK 17, Gradle 8.9 or newer, the Android SDK with an NDK
in `ANDROID_HOME`, and Incular's command line tool at the revision that
`Cargo.toml` names.

```sh
cargo install --locked --git https://github.com/FabortLabs/incular --rev REVISION incular-cli
cargo incular build android --release -p butler-phone
cargo incular run android -p butler-phone    # on a phone or emulator that adb sees
cargo run -p butler-phone                    # the same app in a window, to work on it
```

## How it is split

| Part | Holds |
| --- | --- |
| `crates/agent` | Drives the agent programs. Both the app and the server use it |
| `crates/workspace` | Files, Git and terminals of a project. Both use this too |
| `crates/protocol` | The messages ([PROTOCOL.md](crates/protocol/PROTOCOL.md)), and the client that reconnects |
| `crates/server` | The server: SQLite records, agent sessions, devices, the command line |
| `crates/phone` | The Android app, which shows a server's chats, files and terminals and runs none of it |
| `crates/markdown` | Reads the agents' Markdown, for both apps |
| `crates/code` | The colors of code, for both apps |
| `crates/terminal` | Draws a terminal and turns keys into what a shell reads, for both apps |
| `butler` | The desktop app. Threads on this computer work as before, without a server |

The window and the agents met in one place already: `Chat` in
`src/agent_chat.rs` sent commands to a session and took its events from a queue.
A server's thread goes through the same place, with steps in place of events.

- **The server's record is the truth.** Each message, event and answer is saved
  as a numbered step before any app is told. An app says which step it saw last
  and gets the rest. The app keeps its own copy to show and search.
- **Requests can be repeated.** The app picks each message's id, saves the
  message, and sends it until the server's steps show it.
- **A restart of the server ends its agents.** A turn that was running is closed
  as interrupted, with a note. The next message resumes the agent's own
  conversation. If the server is killed outright, an agent can live on for a
  moment; systemd ends it too, so run the server as a service.
- **The phone app is written in Rust with Incular**, like the desktop app. It
  uses the same client, steps and Markdown reader, so there is no second version
  of the protocol to keep in line. Its screens are its own: nothing of the
  desktop window is squeezed onto the phone.
- **A phone that is put away lets go.** The app sees to what was asked for, then
  closes the connection. When it is opened again it connects at once and follows
  each chat from the last step it saw. A message that was not confirmed is saved
  and sent again, also after Android ended the app.
- **A phone that is put away still listens for alerts** if the user wants that, on
  a second connection that is made for it. See below.
- **Apps never name a path outside a project.** They pick from the projects added
  on the server, and name files from there.

### Files, Git and terminals

The app's panels ask `crates/workspace` about a folder, and the server answers
with the same functions. So the panels did not need a second version:

- **Each server project has an empty folder in the app's profile** that stands
  for it. `remote.rs` knows which folders those are and sends the question to the
  server instead. A panel that forgets to ask finds an empty folder, never this
  computer's files.
- **A question and its answer are one type** (`calls.rs`). Adding one there gives
  the app, the protocol and the server the same new call.
- **Work is never repeated by itself.** A commit that got lost with the
  connection may have been made. The app says so, and the person looks.
- **The server owns its terminals.** It keeps the last MiB that each one wrote,
  so a terminal goes on while the app is closed and is there again afterwards.
  The shell waits for a slow app, so Ctrl+C always gets through.
- **The window never waits for a server.** A debug build stops if it tries to.

The phone asks the same questions, but keeps nothing of a project: its pages hold
the last answers in memory and ask again when they are opened, when the connection
comes back and when an agent is done.

- **A terminal is replayed, not stored.** The phone keeps the screen of a terminal
  it has open. After a lost connection the server sends what came since. When the
  phone's width changes it asks for everything once more, so that long lines are
  folded for it.
- **A terminal has one size for all devices.** The one that opened it or
  changed its own size last sets it. If that is another one, the phone offers to
  take it back.
- **The keyboard writes into a hidden field**, because Android keyboards send
  finished words and corrections and not keys. `typewriter.rs` turns each edit into
  the keys that would have made it.

### Alerts on the phone

The app keeps one quiet connection to each server itself, in an Android service
that goes on while the app is closed. These were the choices:

| | Comes while the phone sleeps | Battery | To set up | Who learns of it |
| --- | --- | --- | --- | --- |
| **The app's own connection** | Yes, if Android and the phone's maker let the service run | A wake-up every 4 minutes for each server | Nothing | Nobody else |
| A push service of your own (UnifiedPush, for example with ntfy) | The same: its app holds the same kind of connection | The same, shared between apps that use it | A second server and a second app | Nobody else |
| Google's push service | Best: Android makes room for it | Least | A Google account with a Firebase project, its key on the server, and an app built for that project | Google: which phone, and when |

So a push service of your own costs more work and is no more reliable for one
app. Google's would be the better one on phones that end apps eagerly, but it
needs an account and tells an outside company when agents need you. It can be
added later beside this: the server already knows what to tell.

- **The server sends the whole list each time**, not what changed (`/v1/alerts` in
  [PROTOCOL.md](crates/protocol/PROTOCOL.md)). After a lost connection the first
  message sets the phone right, and an alert goes as soon as its chat no longer
  waits, whoever answered.
- **The phone decides what to show** (`crates/phone/src/alerts/desk.rs`): each thing
  once, nothing for the chat on the screen, nothing that the user turned off, and
  nothing for what the user stopped. It remembers that in a file, since Android
  can end the app at any time.
- **A locked phone only says that an agent needs you**, not which chat, unless the
  user wants it to. What the agent wants to run is in no alert at any time; the
  server does not even send it.
- **An alert cannot approve anything.** A command has to be read in full before it
  may run, and an alert has no room for that. A tap opens the chat.
- **Changes to many alerts go out one after another**, because Android drops those
  that come faster than five in a second. With ten up, the last names are gone
  three seconds after the phone was locked.
- **Lost connections are found** by a ping that the server sends every 4 minutes,
  by Android when the network changes or the screen turns on, and otherwise by a
  look every 10 minutes. While the phone lies still, Android can hold that look
  back some more.
- **A device whose access was taken** is cut off at once, and its alerts are taken
  down. Forgetting a server does the same and ends the service.

What to know about it:

- Android shows a silent line for as long as the service runs. It says whether the
  server can be reached. It can be wiped away or turned off.
- **If the phone cannot reach the server, no alert comes**, and nobody else can say
  so. They come when it is back.
- After the phone was restarted, alerts come once it was unlocked.
- If Android ends the app and does not let it start again by itself, an alert says
  so, and a tap on it goes on. Letting Butler run in the background avoids that.
- If the user ends Butler in Android's settings or its list of active apps, alerts
  stop until the app is opened again. Swiping the app away does not stop them.
- A proxy in front of the server must leave a connection alone that is quiet for
  5 minutes. Many close it after one, and then the phone connects anew each time.

## Who gets in

Whoever gets in can run commands as the server's user. So:

- It listens on this computer alone unless told otherwise, and takes only a
  Tailscale address without `--allow-any-address`. The connection itself is not
  encrypted; Tailscale does that, or a proxy with a certificate (`https://…` in
  the app).
- A code pairs one device, once, within ten minutes. Five wrong codes throw away
  every open one.
- Each device has its own random token. The server keeps only its hash, in a
  folder that only its user can read. The desktop app keeps the token in a file
  that only its user can read, not yet in the system's keychain. The Android app
  encrypts it with a key that Android's Keystore makes and never hands out, and
  is left out of Android's backups.
- Every paired device can do everything, removing other devices included.
- A path in a project is opened one name at a time and never through a link, and
  `.git` is refused. Branches are picked from Git's own list, commits by their
  full id, so no name is read as an option.
- A project that is only part of a repository cannot commit or switch the rest.
- Removing a project or a device takes effect at the next request, and ends the
  terminals that belong to it. Work that is already running ends by itself.
- A terminal is the server user's own shell. The limits above keep mistakes
  inside a project; they do not hold back someone who has access.

## What is left

Ranked by what someone who uses it would miss first.

1. **A run with a signed-in agent.** Only stand-in agents were used.
2. **Messages waiting for a busy agent** are kept by the app that typed them, and
   lost if it closes. They belong on the server.
3. **The pull request and issue pages** work for this computer's projects only. A
   server's thread can commit, push and open a pull request.
4. **Web servers that run on the server** are not listed, and their pages not
   opened from the app.
5. **Scheduled tasks** run only in the app. On the server they would run with it
   closed.
6. **Titles, worktrees and accounts** for a server's threads: they are named after
   their first line, work in the project's own folder, and use the agent's usual
   sign-in.
7. **Changes made outside Butler** show up after a refresh, when the agent is
   done, or when the connection comes back. The server does not watch the files.
8. **More on the phone**: editing files, committing and pushing with buttons, the
   list of commits, and pictures in a message.
9. **A container for each job**, with the keys kept outside of it.
10. **Other things that start work**: webhooks and messages, then memory between
    threads.

**The rig crate** calls model APIs with a key, while the agents here are programs
that bring their own sign-in, so nothing in this part uses it. It fits small jobs
that the server would do itself later: titles, a one-line summary for a phone
alert, or deciding whether a webhook needs an agent.

## How it was checked

`cargo test -p butler-server` runs the server, two devices and a stand-in agent
over real connections: catching up, answering on another device, a repeated
message, a restart, pairing and revoking. The window test
`a_server_does_the_work_and_carries_on_while_the_app_is_closed` does the same
through the desktop app, which has no agent of its own there.

`crates/server/tests/projects.rs` is an app in a server's project: reading,
searching and saving files, two people saving the same one, paths and links that
lead outside, changes, commits, branches, and terminals that are left, flooded,
closed and taken away. `a_servers_project_is_worked_on_in_the_panels` does this
through the window, with a closed app and a lost server in between.

`crates/server/tests/installed.rs` installs the image, and the download on
Ubuntu 20.04, Debian 12, Rocky Linux 8 and Alpine, each with nothing else on it. An
app pairs, chats with a stand-in agent, and goes on with the same chat after a
restart, which for the image is a new container. The Server workflow runs it on
x86_64 and ARM, starts the systemd service and `compose.yaml`, and only then keeps
the files.

The Android workflow builds the app, and then
[`scripts/phone-tour.py`](scripts/phone-tour.py) uses it on an Android 14 emulator
with the real server and a stand-in agent, by tapping and by typing on Google's
keyboard. It pairs with a wrong and a right code, starts a chat in a project,
approves, declines and answers questions, reads back while the agent works, stops
it, leaves for 45 seconds, ends the server and starts it again, lets Android end
the app, turns the phone sideways, and forgets the server. Each step checks the
names that a screen reader gets, and takes a picture (`butler-android-tour`).

[`scripts/phone-alerts.py`](scripts/phone-alerts.py) does the same for alerts
(`butler-android-alerts`), with another paired device that starts chats and answers
in them. Android refuses permission and then gives it. An approval, a question, an
end and a problem each bring an alert while the app is put away, a tap opens the
right chat, and an answer elsewhere takes the alert down. Alerts come with the
phone locked, the app swiped away, no network for a while, the server restarted,
the app ended by Android, the service not allowed to go on until the user taps,
and the phone restarted. At the end its access is taken. Three of these are only
like the real thing: Android is told to go into Doze, though the emulator's
processor never sleeps; the app is swiped away and ended by a command; and a
network that goes away is airplane mode.

[`scripts/phone-files.py`](scripts/phone-files.py) reads a project's folders, code,
a picture and a Markdown page, searches, and looks at its changes
(`butler-android-files`, with both themes). In terminals it types on Google's
keyboard with corrections, uses the extra keys, reads back, runs vi, and copies.
While a command counts, the network goes away, the app is put away, and Android
ends it; each time the terminal is there again and further on.

`crates/server/tests/alerts.rs` and the tests in `crates/phone/src/alerts/desk.rs`
cover what is told and what is shown.

Not tried: a real phone, and so neither its battery nor the battery saving of its
maker; Tailscale on one; and a signed-in agent.
