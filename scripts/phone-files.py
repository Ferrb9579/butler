#!/usr/bin/env python3
"""Looks at a project's files and changes and uses its terminals with Butler's
Android app on a running emulator, against the real server on this computer.
Every new page is pictured with the light and the dark theme.

    scripts/phone-files.py <apk> <folder for the pictures>
"""

import time

import phone_project
from phone_emulator import *

env.update(phone_project.home(work / "home"))
SHOP = work / "code/web-shop"
# Where Google's keyboard has its other keys on this screen.
SPACE, ENTER, ERASE = (362, 1461), (668, 1461), (668, 1358)


def both(name, settle=1.0):
    shot(name, settle)
    shell("cmd uimode night yes")
    shot(f"{name}-dark", settle=2.5)
    shell("cmd uimode night no")
    time.sleep(1.5)


def open_project(part):
    """From a fresh start, so that no part depends on the one before."""
    shell(f"am force-stop {APP}")
    launch()
    tap("^Projects$", seconds=60)
    tap("^web-shop")
    tap(f"^{part}$")
    time.sleep(1)


def on_screen(pattern, seconds=20):
    """What a terminal shows, whose rows can come as several pieces."""
    until(lambda: any(node.says(pattern) for node in screen()), f"no {pattern!r} in the terminal", seconds)


def file_says(name, seconds=15):
    file = SHOP / name
    until(file.exists, f"{name} was not written", seconds)
    time.sleep(0.3)
    return file.read_text()


def thumbs(words):
    """Taps the keys of the keyboard on the screen."""
    places = {" ": SPACE, "\n": ENTER, "\b": ERASE}
    for letters, x, y in ROWS:
        places |= {letter: (x + 72 * at, y) for at, letter in enumerate(letters)}
    shell("; ".join("input tap {} {}".format(*places[letter]) for letter in words))
    time.sleep(1)


def run(command):
    """Types as a keyboard with a cable does and presses Enter. That way loses
    a letter now and then (IG-028), so the line is read first."""
    for _ in range(5):
        write(command)
        time.sleep(1)
        if any(node.says(re.escape(command.split()[0])) and node.says(re.escape(command[-12:])) for node in screen()):
            tap_at(*ENTER)
            time.sleep(1)
            return
        print(f"{command!r} does not show, once more", flush=True)
        tap("^Control C$")
        time.sleep(1)
    raise AssertionError(f"{command!r} does not arrive")


def pair():
    step("Pairs")
    adb("install", "-r", str(apk))
    calm()
    launch()
    see("Connect to your server", seconds=60)
    calm()
    demo_bar()
    paste("10.0.2.2:4100")
    paste(server("pair").splitlines()[0], field=1)
    hide_keyboard()
    tap("^Pair this phone$")
    see("No chats yet")


def files():
    """Looks through folders and files."""
    time.sleep(3)
    see("No chats yet")
    shot("chats-with-projects")
    tap("^Projects$")
    see("^web-shop")
    both("projects")
    tap("^web-shop")
    see("README")
    both("files")
    tap("^src$")
    see("queue.rs")
    both("folder")
    tap("^queue.rs$")
    see("VecDeque")
    both("file")
    tap("^Keep long lines in one row$")
    shot("file-without-wrapping")
    tap("^Wrap long lines$")
    swipe(1200, 500, lambda nodes: not any(node.says("Jobs that wait for a worker") for node in nodes))
    shot("file-further-down")
    back()
    back()
    tap("^assets$")
    tap("^logo.png$")
    time.sleep(3)
    both("picture")
    back()
    back()
    tap("^README.md$")
    see("A small shop")
    both("page")
    tap("Show as it was written")
    see("^# Web shop|# Web shop")
    shot("page-as-written")
    back()
    tap("^data$")
    tap("^prices.csv$")
    see("The first part")
    shot("large-file")


def search():
    """Finds files by name and by what is in them."""
    open_project("Files")
    tap("^Search the files$")
    until(keyboard_shows, "no keyboard")
    time.sleep(1.5)
    shot("search")
    enter("cart")
    see("cart.ts")
    both("search-names")
    tap("^Text$")
    see("grid|export type|[.]cart")
    both("search-text")
    hide_keyboard()
    back()
    tap("^Search the files$")
    enter("price")
    tap("^Text$")
    hide_keyboard()
    tap("name: string")
    see("What the whole cart costs")
    shot("found-line")


def changes():
    """Shows what changed."""
    open_project("Changes")
    see("5 files")
    both("changes")
    tap("^queue.rs, src")
    see("An empty queue ends the run")
    both("change")
    back()
    tap("old_mailer.rs")
    see("Nothing uses this")
    shot("deleted-file")
    back()
    tap("logo.png")
    see("holds more than text")
    shot("changed-picture")
    back()
    tap("^Whole branch$")
    see("orders.rs")
    shot("whole-branch")
    # An agent writes, and the phone looks again.
    (SHOP / "web/new.ts").write_text("export {};\n")
    tap("^Refresh$")
    see("new.ts")
    (SHOP / "web/new.ts").unlink()


def typing():
    """Types in a terminal with the keyboard on the screen."""
    open_project("Terminals")
    see("No open terminals")
    shot("no-terminals")
    tap("^New terminal$")
    until(keyboard_shows, "no keyboard")
    time.sleep(2)
    both("terminal")
    thumbs("touch hallo\b\blo")
    shot("typing")
    thumbs(" two\n")
    assert file_says("hallo") == "" and file_says("two") == "", "other files"
    thumbs("rm hallo two\n")
    until(lambda: not (SHOP / "two").exists(), "the files stay")
    thumbs("cat rea")
    tap("^Control C$")
    thumbs("ls\n")
    on_screen("README")
    both("output")
    write("cat REA")
    time.sleep(1)
    tap("^Tab$")
    on_screen("README.md")
    tap("^Control C$")
    tap("^Up$")
    time.sleep(1)
    shot("earlier-command")
    tap("^Control C$")
    time.sleep(0.5)
    tap("^Control$")
    see("Control, for the next key")
    shot("control-held")
    thumbs("l")
    time.sleep(1)
    shot("cleared-with-control-l")
    write("touch cable")
    time.sleep(1)
    shell("input keyevent KEYCODE_ENTER")
    time.sleep(1)
    made = [file.name for file in SHOP.iterdir() if "b" in file.name and file.stat().st_size == 0]
    assert made, "Enter on a keyboard with a cable does nothing"
    for name in made:
        (SHOP / name).unlink()
    run("git log --oneline --graph")
    on_screen("Sell things")
    run("git diff --stat")
    hide_keyboard()
    both("colors")


def paging():
    """Reads back, sends arrows to a full-screen program and copies."""
    open_project("Terminals")
    tap("^Terminal 1")
    time.sleep(2)
    assert not keyboard_shows(), "the keyboard comes unasked"
    tap_at(360, 700)
    until(keyboard_shows, "no keyboard after a tap")
    time.sleep(1)
    run("seq 500")
    on_screen("^500$")
    hide_keyboard()
    swipe(500, 1200, lambda nodes: not any(node.says("^500$") for node in nodes))
    shot("reading-back")
    tap_at(360, 700)
    until(keyboard_shows, "no keyboard after a tap")
    time.sleep(1)
    run("vi src/queue.rs")
    hide_keyboard()
    on_screen("Jobs that wait")
    shot("full-screen-program")
    swipe(1200, 400, lambda nodes: not any(node.says("Jobs that wait for a worker") for node in nodes))
    shot("full-screen-program-scrolled")
    tap("^Escape$")
    tap_at(360, 700)
    until(keyboard_shows, "no keyboard after a tap")
    time.sleep(1)
    for _ in range(4):
        write(":q!")
        time.sleep(1)
        tap_at(*ENTER)
        time.sleep(1)
        if any(node.says("vi src/queue.rs") for node in screen()):
            break
        tap("^Escape$")
    else:
        raise AssertionError("vi stays")
    hide_keyboard()
    tap("^More$")
    see("^Select text$")
    both("terminal-menu")
    tap("^Larger text$")
    tap("^Larger text$")
    shot("larger-text")
    tap("^Smaller text$")
    tap("^Smaller text$")
    tap("^Select text$")
    see("Hold a word to start")
    shot("select-text")
    shell("input swipe 200 900 200 900 1200")
    shot("selected-text")


def lost():
    """Loses the network while a command runs, and the phone ends the app."""
    open_project("Terminals")
    tap("^New terminal$")
    until(keyboard_shows, "no keyboard")
    time.sleep(2)
    run("for i in {1..900}; do echo step $i; sleep 1; done")
    on_screen("^step 3$")
    hide_keyboard()
    shell("cmd connectivity airplane-mode enable")
    see("Can't reach|Connecting|No network|Reconnect", seconds=90)
    both("connection-lost")
    shell("cmd connectivity airplane-mode disable")
    gone("Can't reach|Connecting|No network|Reconnect", seconds=90)
    time.sleep(2)

    def newest():
        steps = [int(at) for node in screen() for words in node.words for at in re.findall(r"^step (\d+)", words, re.MULTILINE)]
        return max(steps, default=0)

    first = newest()
    assert first > 15, f"only step {first}"
    time.sleep(3)
    assert newest() > first, "it does not go on"
    shot("connection-back")

    step("Puts the app away")
    before = running()
    shell("input keyevent KEYCODE_HOME")
    time.sleep(20)
    launch()
    time.sleep(3)
    assert running() == before, "the app was started again"
    second = newest()
    assert second > first + 20, f"step {second} after {first}"
    shot("back-to-the-terminal", settle=0)

    step("Opens it again after Android ended it")
    open_project("Terminals")
    see("Terminal 2")
    both("terminals")
    tap("^Terminal 2")
    time.sleep(3)
    third = newest()
    assert third > second, f"step {third} after {second}"
    shot("open-again")
    tap("^Control C$")
    time.sleep(1)
    rest = newest()
    time.sleep(3)
    assert newest() == rest, "Control C does not stop it"

    step("Closes a terminal")
    tap("^More$")
    tap("^Close the terminal$")
    see("What runs in it ends")
    shot("close-the-terminal")
    tap("^Close$")
    see("^New terminal$")
    gone("Terminal 2")
    shell("cmd connectivity airplane-mode disable")


def from_chat():
    """Goes from a chat to its files."""
    shell(f"am force-stop {APP}")
    launch()
    tap("^New chat$", seconds=60)
    see("What.s next")
    if not any(node.says("^Project: web-shop") for node in screen()):
        tap("^Project: ")
        see("Where should it run")
        tap("^web-shop")
        gone("Where should it run")
    enter("Fix the queue loop")
    tap("^Send$")
    see("Run this command")
    hide_keyboard()
    tap("^Approve$")
    see("What changed")
    both("chat")
    tap("^Files, changes and terminals$")
    see("^Changes$")
    shot("from-a-chat")
    back()
    see("What changed")


def sideways():
    """Turns sideways."""
    open_project("Terminals")
    tap("^Terminal 1")
    time.sleep(2)
    shell("settings put system accelerometer_rotation 0; settings put system user_rotation 1")
    time.sleep(3)
    shot("sideways")
    shell("settings put system user_rotation 0")
    time.sleep(2)


def recover():
    """Whatever went wrong, the next part starts afresh."""
    shell("cmd connectivity airplane-mode disable; cmd uimode night no; settings put system user_rotation 0", check=False)
    time.sleep(3)


def tour():
    pair()
    wrong = []
    for part in (files, search, changes, typing, paging, lost, from_chat, sideways):
        step(part.__doc__)
        try:
            part()
        except (AssertionError, KeyError, RuntimeError) as problem:
            # The others are worth knowing too.
            wrong.append(part.__name__)
            print(f"WRONG in {part.__name__}: {problem!r}"[:4000], flush=True)
            shot(f"wrong-{part.__name__}", settle=0)
            print("\n".join(map(str, screen()))[:6000])
            recover()
    assert not wrong, wrong


use_phone(tour, lambda project: phone_project.fill(project, env))
