"""What the scripts share that use Butler's Android app on a running emulator,
against the real server on this computer with a stand-in agent. They look at
the screen through what Android tells screen readers.

Their pictures are also written into the output, between SHOT and END lines,
for whoever can read the log but not the artifacts.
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
    # The phone's log can hold bytes that are no text.
    errors = "replace" if text else None
    done = subprocess.run(["adb", *args], capture_output=True, text=text, errors=errors, timeout=120)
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


class ServerProcess:
    def __init__(self):
        self.process = None

    def start(self):
        self.process = subprocess.Popen([SERVER, "serve", "--name", "home-server"], env=env)

    def stop(self):
        if self.process:
            self.process.send_signal(signal.SIGTERM)
            self.process.wait(timeout=30)
            self.process = None


server_process = ServerProcess()


def little(project):
    (project / "src").mkdir(parents=True)
    (project / "src/main.rs").write_text("fn main() {}\n")
    subprocess.run(["git", "init", "-q", project], check=True)


def prepare(make=little):
    (work / "bin").mkdir()
    agent = work / "bin/claude"
    agent.write_text(f'#!/bin/sh\nexec node "{ROOT}/scripts/stand-in-claude.mjs" "$@"\n')
    agent.chmod(0o755)
    for name in ("docs-site", "web-shop"):
        project = work / "code" / name
        make(project)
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
        return any(re.search(pattern, words, re.IGNORECASE | re.MULTILINE) for words in self.words if words)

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
    # then Android asks whether to close the app. That can also be one that was
    # busy since the start, which comes back better when it is closed.
    stuck = [node for node in nodes if node.says("isn.t responding")]
    if stuck:
        own = stuck[0].says("^Butler")
        if own:
            global stalls
            stalls += 1
        print(f"{stuck[0]}, load {shell('cat /proc/loadavg')}", flush=True)
        for button in nodes:
            if button.says("^Wait$" if own else "^Close app$"):
                tap_at(*button.center)
                break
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


def swipe(start, end, done, millis=300):
    """Scrolls until `done`. While the emulator stalls, Incular can take the
    start of a swipe for a long press, see IG-033 in INCULAR-GAPS.md."""
    for _ in range(4):
        shell(f"input swipe 360 {start} 360 {end} {millis}")
        time.sleep(2)
        if done(screen()):
            return
        print("the swipe did not scroll, once more", flush=True)
        # Ends the selection.
        tap_at(360, 180)
        time.sleep(1)
    raise AssertionError("it does not scroll")


def tap(pattern, **options):
    node = see(pattern, **options)
    tap_at(*node.center)
    return node


def focus(field=0):
    """Taps one of the fields, counted from the top. Android 14 leaves the
    names of fields out of what this reads."""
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
            time.sleep(1)
            return
        screen()
    raise AssertionError("no keyboard")


ROWS = (("qwertyuiop", 36, 1150), ("asdfghjkl", 72, 1254), ("zxcvbnm", 144, 1358))


def enter(words, field=0):
    """Types on the keyboard's own keys, as thumbs do. Google's keyboard has
    them in these places on this screen."""
    focus(field)
    places = {" ": (362, 1461)}
    for letters, x, y in ROWS:
        places |= {letter: (x + 72 * at, y) for at, letter in enumerate(letters)}
    taps = [places[letter] for letter in words.lower()]
    shell("; ".join(f"input tap {x} {y}" for x, y in taps))
    time.sleep(1)
    until(screen, "the screen does not stand still")
    typed = [node for node in screen() if node.kind == "EditText"][field].words[0]
    assert typed.strip().lower() == words.lower(), f"typed {words!r} and got {typed!r}"


def paste(words, field=0):
    """Digits and signs come as from a keyboard with a cable, which loses a
    letter now and then: see IG-028 in INCULAR-GAPS.md."""
    for _ in range(4):
        focus(field)
        shell("input keyevent KEYCODE_MOVE_END " + "KEYCODE_DEL " * 20)
        write(words)
        time.sleep(1)
        until(screen, "the screen does not stand still")
        typed = [node for node in screen() if node.kind == "EditText"][field].words[0]
        if typed.strip() == words:
            return
        print(f"typed {words!r} with keys and got {typed!r}", flush=True)
    raise AssertionError(f"{words!r} does not arrive")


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
                    "network -e wifi show -e fully true -e level 4", "notifications -e visible false"):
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


def use_phone(what, make=little):
    """Starts the server with projects that `make` fills, runs `what` on the
    phone, and keeps what is needed to understand a failure."""
    prepare(make)
    server_process.start()
    failed = True
    try:
        adb("wait-for-device")
        shell("logcat -c", check=False)
        # The emulator draws with the processor alone, so it gets fewer dots to
        # draw. Everything keeps its size.
        shell("wm size 720x1600; wm density 280")
        settle()
        demo_bar()
        what()
        failed = False
    finally:
        if failed:
            shot("failed", settle=0)
            print("\n".join(map(str, screen())))
        server_process.stop()
        if failed:
            what_happened()
        (folder / "logcat.txt").write_text(shell("logcat -d", check=False))
    print(f"{count} pictures, and everything was where it should be. Stalls: {stalls}")
