#!/usr/bin/env python3
"""Uses Butler's Android app on a running emulator, against the real server on
this computer with a stand-in agent. Every step checks what is on the screen,
through what Android tells screen readers, and takes a picture.

    scripts/phone-tour.py <apk> <folder for the pictures>

The pictures are also written into the output, between SHOT and END lines, for
whoever can read the log but not the artifacts.
"""

import base64
import os
import pathlib
import re
import signal
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ElementTree

APP = "io.github.ferrb9579.butler"
ROOT = pathlib.Path(__file__).resolve().parent.parent
SERVER = ROOT / "target/debug/butler-server"
apk, folder = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
folder.mkdir(parents=True, exist_ok=True)
work = pathlib.Path(tempfile.mkdtemp(prefix="butler-tour-"))


def adb(*args, check=True, text=True):
    done = subprocess.run(["adb", *args], capture_output=True, text=text, timeout=120)
    if check and done.returncode:
        raise RuntimeError(f"adb {args}: {done.stdout} {done.stderr}")
    return done.stdout


def shell(command, check=True):
    return adb("shell", command, check=check)


# The server.

env = {
    **os.environ,
    "PATH": f"{work / 'bin'}:{os.environ['PATH']}",
    "BUTLER_SERVER_DATA": str(work / "data"),
}


def server(*args):
    return subprocess.run(
        [SERVER, *args], env=env, capture_output=True, text=True, check=True, timeout=30
    ).stdout


def serve():
    return subprocess.Popen([SERVER, "serve", "--name", "home-server"], env=env)


def prepare():
    (work / "bin").mkdir()
    agent = work / "bin/claude"
    agent.write_text(f'#!/bin/sh\nexec node "{ROOT}/scripts/stand-in-claude.mjs" "$@"\n')
    agent.chmod(0o755)
    for name in ("docs-site", "web-shop"):
        project = work / "code" / name
        (project / "src").mkdir(parents=True)
        (project / "src/main.rs").write_text("fn main() {}\n")
        subprocess.run(["git", "init", "-q", project], check=True)
        server("project", "add", str(project))


# The screen.

class Node:
    def __init__(self, element):
        self.words = [element.get(name) or "" for name in ("text", "content-desc", "hint")]
        self.kind = (element.get("class") or "").rsplit(".", 1)[-1]
        self.enabled = element.get("enabled") == "true"
        edges = [int(edge) for edge in re.findall(r"-?\d+", element.get("bounds") or "0 0 0 0")]
        self.center = ((edges[0] + edges[2]) // 2, (edges[1] + edges[3]) // 2)
        self.area = (edges[2] - edges[0]) * (edges[3] - edges[1])

    def says(self, pattern):
        return any(re.search(pattern, words) for words in self.words if words)

    def __repr__(self):
        words = " | ".join(words for words in self.words if words)
        return f"{self.kind} {self.center} {'' if self.enabled else 'off '}{words!r}"


stalls = 0


def screen():
    """What is on the screen, or nothing while it will not stand still."""
    shell("rm -f /sdcard/screen.xml", check=False)
    shell("uiautomator dump /sdcard/screen.xml", check=False)
    found = shell("cat /sdcard/screen.xml", check=False)
    if "<hierarchy" not in found:
        return []
    nodes = [Node(element) for element in ElementTree.fromstring(found).iter("node")]
    # The whole emulator can stall for seconds while it starts something, and
    # then Android asks whether to close the app.
    wait = [node for node in nodes if node.says("^Wait$")]
    if wait and any(node.says("isn.t responding") for node in nodes):
        global stalls
        stalls += 1
        print(f"Android found the app slow to answer, load {shell('cat /proc/loadavg')}", flush=True)
        tap_at(*wait[0].center)
        time.sleep(3)
        return []
    return nodes


def see(pattern, seconds=30, kind=None):
    end = time.monotonic() + seconds
    while True:
        nodes = screen()
        fits = [n for n in nodes if n.says(pattern) and (kind is None or n.kind == kind)]
        if fits:
            return min(fits, key=lambda node: node.area)
        if time.monotonic() > end:
            raise AssertionError(f"no {pattern!r} on the screen, but:\n" + "\n".join(map(str, nodes)))
        time.sleep(0.5)


def gone(pattern, seconds=30):
    def went():
        nodes = screen()
        return nodes and not any(node.says(pattern) for node in nodes)

    until(went, f"{pattern!r} is still on the screen", seconds)


def tap_at(x, y):
    shell(f"input tap {x} {y}")


def tap(pattern, **options):
    node = see(pattern, **options)
    tap_at(*node.center)
    return node


def enter(words, field=0):
    """Taps one of the fields, counted from the top, and types into it. Android
    14 leaves the names of fields out of what this reads."""
    end = time.monotonic() + 30
    while True:
        fields = [node for node in screen() if node.kind == "EditText" and node.enabled]
        if len(fields) > field:
            break
        assert time.monotonic() < end, "no field to type in"
        time.sleep(0.5)
    tap_at(*fields[field].center)
    for _ in range(20):
        if keyboard_shows():
            break
        screen()
    assert keyboard_shows(), "no keyboard"
    if not words:
        return
    write(words)
    for slowly in (False, True):
        until(lambda: screen(), "the screen does not stand still")
        typed = [node for node in screen() if node.kind == "EditText"][field].words[0]
        if typed.strip() == words or words.startswith("10."):
            return
        # The keyboard itself loses letters while the emulator is busy.
        print(f"typed {words!r} and got {typed!r}", flush=True)
        assert not slowly, "letters are lost even when typed slowly"
        shell("input keyevent KEYCODE_MOVE_END " + "KEYCODE_DEL " * (len(words) + 5))
        for letter in words:
            write(letter)
            time.sleep(0.15)


def write(words):
    shell("input text '" + words.replace(" ", "%s") + "'")


def back():
    shell("input keyevent KEYCODE_BACK")


def keyboard_shows():
    return "mInputShown=true" in shell("dumpsys input_method")


def until(check, what, seconds=20):
    end = time.monotonic() + seconds
    while not check():
        assert time.monotonic() < end, what
        time.sleep(0.3)


def hide_keyboard():
    if keyboard_shows():
        back()
        until(lambda: not keyboard_shows(), "the keyboard stays")


count = 0


def shot(name, settle=1.0):
    global count
    count += 1
    time.sleep(settle)
    picture = adb("exec-out", "screencap", "-p", text=False)
    name = f"{count:02}-{name}.png"
    (folder / name).write_bytes(picture)
    lines = base64.b64encode(picture).decode()
    print(f"SHOT {name}")
    for at in range(0, len(lines), 8000):
        print(lines[at : at + 8000])
    print(f"END {name}", flush=True)


def step(words):
    print(f"== {time.strftime('%H:%M:%S')} {words}", flush=True)


def launch():
    shell(f"am start -W -n {APP}/dev.incular.IncularActivity")


def running():
    return shell(f"pidof {APP}", check=False).strip()


def fast_typing(where):
    words, right = "the quick brown fox jumps over the lazy dog", 0
    for _ in range(5):
        fields = [node for node in screen() if node.kind == "EditText"]
        if not fields:
            print(f"no field in {where}")
            return
        tap_at(*fields[0].center)
        time.sleep(1)
        write(words)
        time.sleep(1.5)
        typed = [node for node in screen() if node.kind == "EditText"]
        right += bool(typed) and typed[0].words[0].strip().lower() == words
        shell("input keyevent KEYCODE_MOVE_END " + "KEYCODE_DEL " * 50)
    print(f"{where} got {right} of 5 fast sentences whole", flush=True)
    hide_keyboard()


# What is tried.

def tour():
    step("Opens for the first time")
    adb("install", "-r", str(apk))
    calm()
    launch()
    see("Connect to your server", seconds=60)
    calm()
    demo_bar()
    shot("first-start")

    step("A wrong code is refused")
    enter("10.0.2.2:4100")
    shot("typing-the-address")
    enter("ABCD-2345", field=1)
    hide_keyboard()
    tap("^Pair this phone$")
    see("code", seconds=20)
    shot("wrong-code")

    step("Pairs")
    code = server("pair").splitlines()[0]
    enter("", field=1)
    shell("input keyevent KEYCODE_MOVE_END " + "KEYCODE_DEL " * 12)
    write(code)
    hide_keyboard()
    tap("^Pair this phone$")
    see("No chats yet")
    shot("paired")

    step("Starts a chat in a project")
    tap("New chat")
    see("What.s next")
    shot("new-chat")
    tap("docs-site", kind=None)
    see("Where should it run")
    shot("choosing-the-project")
    tap("web-shop")
    gone("Where should it run")
    see("web-shop")
    tap("Medium. ")
    see("What it may do")
    shot("choosing-the-model")
    back()
    gone("What it may do")
    enter("Fix the queue loop")
    shot("typing-a-message")
    send = tap("^Send$").center

    step("Approves a command")
    see("Run this command")
    hide_keyboard()
    shot("approval")
    tap("^Approve$")
    see("What changed")
    shot("answer")
    tap("Worked for")
    see("cargo test")
    shot("what-it-did")
    tap("Worked for")
    tap("To the newest") if any(node.says("To the newest") for node in screen()) else None

    step("Answers questions")
    enter("Ask me first")
    tap("^Send$")
    see("Where should the queue keep its jobs")
    hide_keyboard()
    tap("SQLite file")
    shot("question")
    tap("^Next$")
    see("Which checks")
    tap("Disk space")
    tap("Duplicates")
    shot("question-with-several-answers")
    tap("^Answer$")
    see("SQLite file, Disk space, Duplicates")

    step("Follows a run and stops it")
    enter("Keep going")
    hide_keyboard()
    send = see("^Send$").center
    tap_at(*send)
    time.sleep(6)
    shot("working", settle=0)
    shell("input swipe 360 600 360 1100 300")
    time.sleep(3)
    shot("reading-back-while-it-works", settle=0)
    tap_at(*send)
    see("You stopped this")
    tap("To the newest")
    shot("stopped")

    step("Carries on while the app is in the background")
    enter("Keep going")
    hide_keyboard()
    tap_at(*see("^Send$").center)
    time.sleep(3)
    before = running()
    shell("input keyevent KEYCODE_HOME")
    time.sleep(45)
    launch()
    time.sleep(3)
    assert running() == before, "the app was started again"
    shot("back-after-45-seconds", settle=0)
    tap_at(*send)
    see("You stopped this")
    assert see(r"Checked job (1[5-9]\d|[2-9]\d\d) ", seconds=5), "the work did not go on"

    step("Declines, with the dark theme")
    shell("cmd uimode night yes")
    time.sleep(2)
    enter("Clean up")
    tap("^Send$")
    see("Run this command")
    hide_keyboard()
    shot("dark-approval")
    back()
    see("Needs you")
    shot("dark-chats")
    tap("Fix the queue loop")
    tap("^Decline$")
    see("What changed")
    shot("dark-answer")
    shell("cmd uimode night no")
    back()

    step("Fast typing, here and in Android's own settings")
    tap("Fix the queue loop")
    fast_typing("Butler")
    back()
    shell("am start -W -a android.settings.APP_SEARCH_SETTINGS")
    time.sleep(3)
    fast_typing("Settings")
    launch()
    see("Fix the queue loop")

    step("Loses the server and finds it again")
    global serving
    serving.send_signal(signal.SIGTERM)
    serving.wait(timeout=30)
    see("Can't reach", seconds=60)
    shot("server-gone")
    tap("Fix the queue loop")
    enter("Ask me first again")
    tap("^Send$")
    hide_keyboard()
    time.sleep(2)
    shot("message-waits")
    serving = serve()
    see("Where should the queue keep its jobs", seconds=60)
    shot("message-went-after-all")
    tap("Stop the agent")
    see("You stopped this")

    step("Is still paired after Android ended it")
    shell(f"am force-stop {APP}")
    launch()
    see("Fix the queue loop", seconds=60)
    see("Earlier")
    shot("chats")

    step("Turns sideways")
    shell("settings put system accelerometer_rotation 0; settings put system user_rotation 1")
    time.sleep(3)
    tap("Fix the queue loop")
    shot("sideways")
    shell("settings put system user_rotation 0")
    time.sleep(2)
    back()

    step("Shows the server's devices and forgets the server")
    tap("^Servers$")
    see("Connected")
    shot("servers")
    tap("10.0.2.2")
    see("This phone")
    shot("server")
    tap("^Forget this server$")
    see("Forget .*\\?")
    shot("forget-the-server")
    tap("^Forget")
    see("Connect to your server")

    step("Back leaves the app")
    back()
    until(lambda: APP not in shell("dumpsys window | grep mCurrentFocus"), "the app stays")


def what_happened():
    log = shell("logcat -d", check=False).splitlines()
    about = re.compile(rf"ActivityManager.*(ANR|CPU|Load|%)|{APP}|dev\.incular|RustStdoutStderr|DEBUG|AndroidRuntime")
    print("\n".join(line[:400] for line in log if about.search(line))[-30000:])
    adb("root", check=False)
    adb("wait-for-device")
    trace = shell("cat /data/anr/anr_* < /dev/null", check=False)
    for part in trace.split("\n\n"):
        if re.search(r'^"(main|incular|butler|.*[Rr]ender)', part) or "Cmd line" in part:
            print(part[:4000])


def demo_bar():
    """The pictures should show the app, and not the time of the run."""
    shell("settings put global sysui_demo_allowed 1")
    for command in ("enter", "clock -e hhmm 0900", "battery -e level 100 -e plugged false",
                    "network -e wifi show -e level 4 -e mobile hide", "notifications -e visible false"):
        shell(f"am broadcast -a com.android.systemui.demo -e command {command}", check=False)


def calm():
    for _ in range(40):
        load = float(shell("cat /proc/loadavg").split()[0])
        if load < 2.5:
            break
        time.sleep(5)
    return load


def settle():
    """A phone that just started is busy for minutes, and this one has four
    small processors."""
    shell("settings put global heads_up_notifications_enabled 0")
    load = calm()
    step(f"The emulator is ready, its load is {load}")


prepare()
serving = serve()
failed = True
try:
    adb("wait-for-device")
    shell("logcat -c", check=False)
    # The emulator draws with the processor alone, so it gets fewer dots to
    # draw. Everything keeps its size.
    shell("wm size 720x1600; wm density 280")
    settle()
    demo_bar()
    tour()
    failed = False
finally:
    if failed:
        shot("failed", settle=0)
        print("\n".join(map(str, screen())))
    serving.send_signal(signal.SIGTERM)
    if failed:
        what_happened()
    (folder / "logcat.txt").write_text(shell("logcat -d", check=False))
print(f"{count} pictures, and everything was where it should be. Stalls: {stalls}")
