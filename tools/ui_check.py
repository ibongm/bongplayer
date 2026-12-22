"""Uses the interface with a real mouse and keyboard, against the real program.

  npm run build
  cargo run --release -p bp-core --example serve -- <empty data folder>
  python tools/ui_check.py <folder with at least 6 songs> <folder with a sound>

Needs `pip install playwright` and Chrome."""
import json, sys, time, glob, urllib.error, urllib.request
from playwright.sync_api import sync_playwright

URL = "http://127.0.0.1:5180"
songs = sorted(f for f in glob.glob(sys.argv[1] + "/*.mp3") if "Neispravna" not in f)
sound = sorted(glob.glob(sys.argv[2] + "/*.wav"))[0]
bad = []

def call(**c):
    r = urllib.request.Request(URL + "/call", json.dumps(c).encode())
    try: return json.load(urllib.request.urlopen(r))
    except urllib.error.HTTPError as e: return {"error": e.read().decode()}
def state(): return call(type="state")["state"]
def queue(): return [q["path"] for q in call(type="state")["queue"]]
def check(name, f, wait=3.0):
    end = time.time() + wait
    while True:
        try: ok = f()
        except Exception as e: ok = False; err = e
        if ok or time.time() > end: break
        page.wait_for_timeout(60)
    print(("ok    " if ok else "FAIL  ") + name)
    if not ok: bad.append(name)

with sync_playwright() as p:
    b = p.chromium.launch(channel="chrome", args=["--no-sandbox"])
    page = b.new_page(viewport={"width": 1600, "height": 900})
    page.on("pageerror", lambda e: bad.append(f"page error: {e}"))
    page.add_init_script("window.__born = Math.random()")
    for d in (0, 1): call(type="unload", deck=d, force=True)
    for d in (0, 1):
        call(type="pfl", deck=d, on=False); call(type="filter", deck=d, value=0)
        for i in range(3): call(type="eq", deck=d, band=i, value=0); call(type="kill", deck=d, band=i, on=False)
    call(type="automix", on=False); call(type="queueClear"); call(type="shiftLock", on=True); call(type="addFolder", path=sys.argv[1])
    page.goto(URL); page.wait_for_timeout(1500)
    born = page.evaluate("window.__born")
    row = lambda i: page.locator(".tr").nth(i)
    playing = lambda d: page.locator(f".d{d} .transport.playing").count() == 1
    def drag(a, to, steps=12, mod=None):
        x = a.bounding_box(); y = to.bounding_box() if hasattr(to, "bounding_box") else to
        page.mouse.move(x["x"] + 40, x["y"] + x["height"] / 2); page.mouse.down()
        page.mouse.move(y["x"] + y["width"] / 2, y["y"] + y.get("dy", y["height"] / 2), steps=steps)
        page.wait_for_timeout(60); page.mouse.up(); page.wait_for_timeout(80)

    t0, t1 = row(0).locator(".title").inner_text(), row(1).locator(".title").inner_text()
    drag(row(0), page.locator(".deck.d0"))
    check("drag a track to deck A", lambda: state()["decks"][0]["track"]["title"] == t0)
    drag(row(1), page.locator(".wave.w1"))
    check("drag a track to the waveform of deck B", lambda: state()["decks"][1]["track"]["title"] == t1)
    page.locator(".deck.d0 .letter").click(); page.keyboard.press("Space")
    check("Space plays the active deck", lambda: playing(0) and not playing(1))
    page.locator(".deck.d0 .overview").click(position={"x": 300, "y": 10}); page.wait_for_timeout(200)
    page.locator(".deck.d0 .pad").nth(1).click()
    check("a hot cue is set by clicking an empty pad", lambda: state()["decks"][0]["cues"][1] is not None)
    at = state()["decks"][0]["cues"][1]; page.wait_for_timeout(700)
    now = lambda: page.locator(".deck.d0 .platter .label span").inner_text()
    before = now(); call(type="seek", deck=0, to=5); page.wait_for_timeout(200)
    page.locator(".deck.d0 .pad").nth(1).click()
    check("the pad jumps back", lambda: before[:3] == now()[:3] and now() != "0:05")
    page.locator(".deck.d0 .pad").nth(1).click(button="right")
    check("right-click removes it", lambda: state()["decks"][0]["cues"][1] is None)
    page.locator(".deck.d0 .loops .btn", has_text="4").first.click()
    check("beat loop", lambda: state()["decks"][0]["loopOn"])
    page.locator(".deck.d0 .loops .wide").click()
    check("leave the loop", lambda: not state()["decks"][0]["loopOn"])

    page.keyboard.press("F5"); check("F5 ducks and does not reload", lambda: state()["duck"] and page.evaluate("window.__born") == born)
    page.keyboard.press("F5"); check("F5 again brings it back", lambda: not state()["duck"])
    page.keyboard.press("Control+r"); page.wait_for_timeout(200)
    check("Ctrl+R does not reload", lambda: page.evaluate("window.__born") == born)
    page.keyboard.down("F2"); check("F2 held previews deck B", lambda: playing(1))
    page.keyboard.up("F2"); check("and stops when released", lambda: not playing(1))
    page.keyboard.press("Shift+F1"); check("Shift+F1 is headphones A", lambda: state()["decks"][0]["pfl"])

    row(3).dblclick(); check("double click loads the free deck", lambda: state()["decks"][1]["track"]["title"] == row(3).locator(".title").inner_text())
    drag(row(4), page.locator(".deck.d0"))
    check("Shift Lock protects the playing deck", lambda: page.locator(".toasts").inner_text().find("Hold Shift") >= 0 and state()["decks"][0]["track"]["title"] == t0)
    page.keyboard.down("Shift"); row(4).hover(); row(4).locator(".quick .a").click(); page.keyboard.up("Shift")
    check("Shift replaces it anyway", lambda: state()["decks"][0]["track"]["title"] == row(4).locator(".title").inner_text())

    page.locator(".channel.c0 .kill").nth(2).click(); check("kill switch", lambda: state()["decks"][0]["kill"][0])
    k = page.locator(".channel.c0 .knob").nth(1).bounding_box()
    page.mouse.move(k["x"] + 20, k["y"] + 20); page.mouse.down(); page.mouse.move(k["x"] + 20, k["y"] + 60, steps=6); page.mouse.up(); page.wait_for_timeout(100)
    check("knob drag", lambda: -0.7 < state()["decks"][0]["eq"][2] < -0.4)
    page.mouse.dblclick(k["x"] + 20, k["y"] + 20); check("knob double-click resets", lambda: state()["decks"][0]["eq"][2] == 0)
    x = page.locator(".xfader").bounding_box()
    page.mouse.click(x["x"] + x["width"] - 45, x["y"] + 15)
    check("crossfader follows the mouse", lambda: float(page.locator(".xfader").get_attribute("aria-valuenow")) > 0.95)

    call(type="sampleSet", slot=0, path=sound); page.wait_for_timeout(400)
    page.locator(".sample").nth(0).click(); check("sampler pad plays", lambda: page.locator(".sample.on").count() == 1)
    page.wait_for_timeout(1200); page.keyboard.press("Alt+1"); check("Alt+1 plays it too", lambda: page.locator(".sample.on").count() == 1)

    row(0).click(); page.keyboard.down("Shift"); row(2).click(); page.keyboard.up("Shift")
    check("Shift+click selects a range", lambda: page.locator(".tr.sel").count() == 3)
    drag(row(1), page.locator(".automix ol"))
    check("drag three tracks to Automix", lambda: len(queue()) == 3)
    q = queue(); first = page.locator("[data-qi]").nth(0).bounding_box(); first["dy"] = 3
    drag(page.locator("[data-qi]").nth(2), first)
    check("reorder the queue", lambda: queue() == [q[2], q[0], q[1]])
    call(type="crateCreate", name="Test"); page.wait_for_selector('aside [data-drop^="crate"]')
    crate = page.locator('aside [data-drop^="crate"]', has_text="Test").first
    drag(row(1), crate); check("drag to a crate", lambda: crate.locator("i").inner_text() == "3")
    crate.click(); check("open the crate", lambda: page.locator(".tr").count() == 3)
    page.locator(".tr").nth(0).click(); page.keyboard.press("Delete"); check("Delete removes from the crate", lambda: page.locator(".tr").count() == 2)
    crate.click(button="right"); page.get_by_role("menuitem", name="Delete crate").click()
    check("Shift Lock protects crates", lambda: "delete a crate" in page.locator(".toasts").inner_text())
    page.locator("aside .place").first.click()

    page.keyboard.press("Control+f"); page.keyboard.type("cekam vlak")
    check("search without accents", lambda: page.locator(".tr").count() == 1)
    page.keyboard.press("Space"); check("Space in the search box types", lambda: page.locator("input[type=search]").input_value().endswith(" "))
    page.keyboard.press("Escape")

    for d in (0, 1): call(type="unload", deck=d, force=True)
    page.wait_for_timeout(200); page.keyboard.press("F9")
    check("F9 starts Automix", lambda: state()["automix"]["on"] and (playing(0) or playing(1)), 6)
    check("and prepares the next deck", lambda: state()["automix"]["next"] is not None and all(d["track"] for d in state()["decks"]), 6)
    page.get_by_role("button", name="Next now").click()
    check("Next now mixes into the other deck", lambda: playing(1) and not playing(0), 9)
    page.keyboard.press("F9"); check("F9 stops Automix, music goes on", lambda: not state()["automix"]["on"] and playing(1))

    lrc = next(s for s in songs if glob.glob(glob.escape(s[:-4]) + ".lrc"))
    call(type="load", deck=0, path=lrc, force=True); page.wait_for_timeout(500); call(type="pause", deck=1); call(type="crossfader", value=0); call(type="play", deck=0)
    page.get_by_role("tab", name="KARAOKE").click(); page.wait_for_timeout(400)
    line = page.locator(".lines button").last; words = line.inner_text(); line.click()
    check("click a lyric line to jump there", lambda: page.locator(".lines .now").inner_text() == words)
    page.get_by_role("tab", name="MIX").click()
    b.close()
print("\nFAILED: " + "; ".join(bad) if bad else "\nEverything works.")
sys.exit(bool(bad))
