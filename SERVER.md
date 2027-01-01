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

## How it is split

| Part | Holds |
| --- | --- |
| `crates/agent` | Drives the agent programs. Both the app and the server use it |
| `crates/workspace` | Files, Git and terminals of a project. Both use this too |
| `crates/protocol` | The messages ([PROTOCOL.md](crates/protocol/PROTOCOL.md)), and the client that reconnects |
| `crates/server` | The server: SQLite records, agent sessions, devices, the command line |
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

## Who gets in

Whoever gets in can run commands as the server's user. So:

- It listens on this computer alone unless told otherwise, and takes only a
  Tailscale address without `--allow-any-address`. The connection itself is not
  encrypted; Tailscale does that, or a proxy with a certificate (`https://…` in
  the app).
- A code pairs one device, once, within ten minutes. Five wrong codes throw away
  every open one.
- Each device has its own random token. The server keeps only its hash, in a
  folder that only its user can read. The app keeps the token in a file that only
  its user can read, not yet in the system's keychain.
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
8. **An Android app.** The protocol has what it needs: pairing, the list of
   threads, steps, approvals and questions.
9. **Alerts on the phone** when an agent asks for something or is done.
10. **A container for each job**, with the keys kept outside of it.
11. **Other things that start work**: webhooks and messages, then memory between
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
