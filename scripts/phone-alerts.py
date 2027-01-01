#!/usr/bin/env python3
"""Checks the alerts of Butler's Android app on a running emulator, against the
real server on this computer with a stand-in agent: with the app put away,
swiped away, ended by Android, the phone locked, asleep, without a network and
restarted.

    scripts/phone-alerts.py <apk> <folder for the pictures>
"""

import time

from phone_emulator import *

PIN = "1234"
token = None
# Those that more than one part is about.
chats = {}


def other(*args):
    """Another device of the same user."""
    done = subprocess.run(
        ["node", ROOT / "scripts/other-device.mjs", *args],
        env={**env, "BUTLER_TOKEN": token or ""}, capture_output=True, text=True, timeout=60,
    )
    assert done.returncode == 0, f"other device: {args} {done.stdout} {done.stderr}"
    return done.stdout.strip()


# What Android has in its list of notifications.

def alerts():
    """The title and words of each alert of a chat, by the chat's thread."""
    keys = [line.strip() for line in shell("cmd notification list").splitlines() if f"|{APP}|1|" in line]
    if not keys:
        return {}
    records = re.split(r"(?=NotificationRecord\()", shell("dumpsys notification --noredact"))
    found = {}
    for key in keys:
        tag = key.split("|")[3]
        record = next((it for it in records if tag in it and "android.title=" in it), "")

        def extra(name):
            words = re.search(rf"android\.{name}=String \((.*)\)", record)
            return words[1] if words else ""

        found[tag.split("/")[1]] = (extra("title"), extra("text"))
    return found


def alerted(thread, title, seconds=20):
    """Waits for an alert and says how long it took."""
    start = time.monotonic()
    until(lambda: re.search(title, alerts().get(thread, ("",))[0]),
          f"no alert {title!r} for {thread}, but {alerts()}", seconds)
    print(f"alert {alerts()[thread]} after at most {time.monotonic() - start:.1f} s", flush=True)
    return alerts()[thread]


def words_become(thread, pattern, seconds=20):
    until(lambda: re.search(pattern, " ".join(alerts().get(thread, ()))),
          f"{pattern!r} does not come, but {alerts()}", seconds)


def taken_down(thread, seconds=20):
    until(lambda: thread not in alerts(), f"the alert of {thread} stays: {alerts()}", seconds)


def quiet(thread, seconds=5):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        assert thread not in alerts(), f"an alert that nobody wants: {alerts()}"
        time.sleep(0.5)


def listens(wanted=True, seconds=40):
    def right():
        return ("isForeground=true" in shell(f"dumpsys activity services {APP}")) == wanted

    until(right, f"the service should{'' if wanted else ' not'} run", seconds)


def connected(seconds=60):
    """The line that stands there while the service runs says how it is."""
    def right():
        return "Listening to home-server" in shell("dumpsys notification --noredact")

    try:
        until(right, "", seconds)
    except AssertionError:
        said = re.findall(r"android\.title=.*", shell("dumpsys notification --noredact"))
        raise AssertionError(f"the phone does not find the server, but: {said}") from None


def home():
    shell("input keyevent KEYCODE_HOME")
    time.sleep(2)


def open_shade():
    shell("cmd statusbar expand-notifications")
    time.sleep(2)


def close_shade():
    shell("cmd statusbar collapse")
    time.sleep(1)


def is_locked():
    return "showing=true" in shell("dumpsys window policy")


def lock():
    shell("input keyevent KEYCODE_SLEEP")
    # Android waits some seconds before it locks.
    until(is_locked, "the phone does not lock", 20)
    time.sleep(1)


def light_up():
    shell("input keyevent KEYCODE_WAKEUP")
    time.sleep(2)


def unlock():
    light_up()
    if not is_locked():
        return
    shell("wm dismiss-keyguard")
    time.sleep(2)
    if is_locked():
        shell(f"input text {PIN}")
        shell("input keyevent KEYCODE_ENTER")
    until(lambda: not is_locked(), "the phone stays locked")
    time.sleep(1)


def first_time():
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
    listens(False)

    step("Offers alerts when an agent starts to work, and Android refuses")
    tap("New chat")
    see("What.s next")
    tap("docs-site")
    see("Where should it run")
    tap("web-shop")
    gone("Where should it run")
    enter("Keep going")
    hide_keyboard()
    send = see("^Send$").center
    tap_at(*send)
    # While words stream in, Android does not say what is on the screen. The
    # offer stands still above the message box.
    time.sleep(5)
    shot("offer", settle=0)
    tap_at(*send)
    see("You stopped this")


def says_no():
    """Turns alerts on, and says no to Android."""
    back()
    tap("^Alerts$")
    see("Alerts on this phone")
    shot("alerts-off")
    tap("^Alerts on this phone$")
    see("Don.t allow")
    shot("android-asks")
    tap("Don.t allow")
    see("does not let Butler")
    shot("android-said-no")
    listens(False)
    back()
    see("New chat")


def allows():
    """Android allows it after all."""
    tap("^Alerts$")
    shell(f"pm grant {APP} android.permission.POST_NOTIFICATIONS")
    tap("Open Android.s settings")
    time.sleep(3)
    back()
    see("Listening to home-server", seconds=60)
    listens()
    shot("alerts-on")


def in_the_background():
    """An agent needs an approval while the app is put away."""
    home()
    shell("settings put global heads_up_notifications_enabled 1")
    chats["queue"] = other("start", "web-shop", "Fix the queue loop")
    title, words = alerted(chats["queue"], "Fix the queue loop")
    shot("needs-an-approval")
    assert words == "Needs your approval · web-shop", words
    chats["docs"] = other("start", "docs-site", "Ask me first how the guide should look")
    alerted(chats["docs"], "Ask me first")
    done = other("start", "docs-site", "Just finish the search index")
    assert "Is done" in alerted(done, "Just finish")[1]
    broken = other("start", "web-shop", "Break down the old cache")
    assert "Ended with a problem" in alerted(broken, "Break down")[1]
    time.sleep(6)
    open_shade()
    shot("all-alerts")


def a_tap():
    """A tap opens the right chat, which is then quiet."""
    tap("Fix the queue loop")
    see("Run this command")
    taken_down(chats["queue"])
    shot("opened-from-an-alert")
    assert chats["docs"] in alerts(), "another chat's alert went away"
    tap("^Approve$")
    see("What changed")
    quiet(chats["queue"])


def elsewhere():
    """Answered on another device, the alert goes."""
    home()
    old = other("start", "web-shop", "Clean up the notes")
    alerted(old, "Clean up")
    other("approve", old)
    words_become(old, "Is done")
    other("say", old, "Take 30 seconds")
    taken_down(old)


def locked():
    """The phone is locked."""
    shell(f"locksettings set-pin {PIN}")
    words_become(chats["docs"], "Has a question")
    lock()
    words_become(chats["docs"], "An agent has a question for you")
    secret = other("start", "web-shop", "Rename the secret project")
    title, words = alerted(secret, "An agent needs your approval")
    assert words == "", words
    light_up()
    shot("locked")
    unlock()
    words_become(secret, "Rename the secret project")
    home()


def swiped_away():
    """The app is swiped away."""
    before = running()
    # What the list of recent apps does when the app is swiped out of it.
    for task in re.findall(rf"Task\{{\w+ #(\d+) type=standard [^\n]*{APP}", shell("dumpsys activity activities")):
        shell(f"am stack remove {task}")
    time.sleep(3)
    activities = shell("dumpsys activity activities")
    assert not re.search(rf"ActivityRecord\{{[^\n]*{APP}/", activities), "the app is still open"
    listens()
    print(f"process {before} before, {running()} after", flush=True)
    swiped = other("start", "web-shop", "Sort the imports")
    alerted(swiped, "Sort the imports")
    open_shade()
    tap("Sort the imports")
    see("Run this command", seconds=60)
    shot("opened-after-swiping-away")
    home()


def asleep():
    """The phone lies still: Doze."""
    shell("dumpsys battery unplug")
    lock()
    shell("dumpsys deviceidle force-idle deep")
    state = shell("dumpsys deviceidle get deep").strip()
    assert state == "IDLE", state
    time.sleep(20)
    asleep = other("start", "web-shop", "Work while the phone sleeps")
    alerted(asleep, "An agent needs your approval", seconds=60)
    assert shell("dumpsys deviceidle get deep").strip() == "IDLE", "the phone woke up"
    shell("dumpsys deviceidle unforce")
    shell("dumpsys battery reset")
    unlock()
    home()


def without_network():
    """The network goes and comes back."""
    shell("cmd connectivity airplane-mode enable")
    time.sleep(5)
    chats["offline"] = other("start", "web-shop", "Work without the phone")
    quiet(chats["offline"])
    shell("cmd connectivity airplane-mode disable")
    alerted(chats["offline"], "Work without the phone", seconds=90)


def server_restarts():
    """The server restarts."""
    lost = other("start", "docs-site", "Take 200 seconds for the guide")
    connected()
    server_process.stop()
    until(lambda: "Can't reach home-server" in shell("dumpsys notification --noredact"),
          "the phone does not say that the server is gone", 90)
    server_process.start()
    shell("input keyevent KEYCODE_SLEEP")
    unlock()
    alerted(lost, "Take 200 seconds", seconds=60)
    words_become(lost, "Stopped when the server restarted")
    # Their agents ended, so nothing waits in them any more.
    words_become(chats["offline"], "Stopped when the server restarted")


def end_app():
    before = running()
    shell(f"kill -9 {before}")
    until(lambda: running() not in ("", before), "Android does not start the app again", 120)


def ended_by_android():
    """Android ends the app, which goes on by itself."""
    adb("root")
    adb("wait-for-device")
    time.sleep(3)
    end_app()
    listens()
    connected()
    chats["ended"] = other("start", "web-shop", "Work after Android cleaned up")
    alerted(chats["ended"], "Work after Android cleaned up")
    # By now so many are up that Android would drop some of the changes if they came all at once.
    assert len(alerts()) > 7, alerts()
    shell("input keyevent KEYCODE_SLEEP")
    until(lambda: all(title.startswith("An agent ") for title, _ in alerts().values()),
          "names stay on the locked phone", 20)
    unlock()
    until(lambda: not any(title.startswith("An agent ") for title, _ in alerts().values()),
          "the names do not come back", 20)


def not_let():
    """Android does not let the app go on, which says so."""
    shell(f"am stopservice -n {APP}/.Listening", check=False)
    listens(False)
    shell(f"am broadcast -n {APP}/.Starter -a {APP}.LOOK")
    time.sleep(3)
    open_shade()
    see("No alerts for now")
    shot("stopped-by-android")
    tap("No alerts for now")
    see("^(Alerts|Chats)$", seconds=60)
    listens()
    connected()


def set_free():
    """The user lets it run in the background."""
    launch()
    see("^(Alerts|Chats)$", seconds=60)
    if not any(node.says("^Chats$") for node in screen()):
        back()
    see("^Chats$")
    tap("^Alerts$")
    tap("Let Butler run in the background")
    see("^Allow$")
    shot("android-asks-about-battery")
    tap("^Allow$")
    gone("Let Butler run")
    shot("alerts-set-up")
    home()
    shell(f"am stopservice -n {APP}/.Listening", check=False)
    listens(False)
    shell(f"am broadcast -n {APP}/.Starter -a {APP}.LOOK")
    listens()
    connected()


def phone_restarts():
    """The phone restarts."""
    print(shell(f"dumpsys batterystats {APP} | grep -iE 'butler:alerts|time on battery' | head", check=False))
    shell("locksettings clear --old " + PIN)
    adb("reboot")
    adb("wait-for-device")
    until(lambda: shell("getprop sys.boot_completed", check=False).strip() == "1", "the phone does not start", 240)
    listens(seconds=120)
    connected(seconds=120)
    alerted(chats["ended"], "needs your approval|Work after Android", seconds=60)
    calm()
    light_up()
    shell("wm dismiss-keyguard")
    demo_bar()


def wishes():
    """Only what the user wants."""
    launch()
    see("Needs you", seconds=90)
    tap("^Alerts$")
    see("Is done")
    shell("input swipe 360 1300 360 700 400")
    tap("^Is done$")
    time.sleep(2)
    home()
    unwanted = other("start", "docs-site", "Just finish the links")
    quiet(unwanted, 8)
    shell("cmd uimode night yes")
    launch()
    see("Is done")
    shot("alerts-on-dark")
    shell("cmd uimode night no")


def without_access():
    """The phone loses its access."""
    home()
    assert chats["ended"] in alerts(), alerts()
    phone = next(line for line in server("devices").splitlines() if "Other device" not in line and "-" in line)
    device = re.search(r"[0-9a-f]{8}-[0-9a-f-]{27}", phone)[0]
    server("revoke", device)
    taken_down(chats["ended"])
    launch()
    see("no access|no longer has access")
    shot("no-access")
    back()
    tap("^Servers$")
    tap("10.0.2.2")
    tap("^Forget this server$")
    see("Forget .*\\?")
    tap("^Forget this server$")
    see("Connect to your server")
    listens(False)
    assert not alerts(), alerts()


def recover():
    """Whatever went wrong, the next part starts from the home screen."""
    shell("dumpsys deviceidle unforce; dumpsys battery reset; cmd connectivity airplane-mode disable", check=False)
    shell("cmd uimode night no", check=False)
    if not server_process.process:
        server_process.start()
    close_shade()
    unlock()
    home()


def tour():
    global token
    first_time()
    token = other("pair", server("pair").splitlines()[0])
    wrong = []
    parts = (
        says_no, allows, in_the_background, a_tap, elsewhere, locked, swiped_away, asleep,
        without_network, server_restarts, ended_by_android, not_let, set_free, phone_restarts, wishes, without_access,
    )
    for part in parts:
        step(part.__doc__)
        try:
            part()
        except (AssertionError, KeyError, RuntimeError) as problem:
            # The others are worth knowing too.
            wrong.append(part.__name__)
            print(f"WRONG in {part.__name__}: {problem!r}"[:4000], flush=True)
            shot(f"wrong-{part.__name__}", settle=0)
            print(shell("logcat -d -v time | grep -E 'ButlerAlerts|[Ee]nqueue rate|/Incular|butler.*died|Background started FGS|FATAL' | cut -c1-300 | tail -30", check=False))
            recover()
    assert not wrong, wrong


use_phone(tour)
