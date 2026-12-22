"""Drives the finished BongPlayer.exe on Windows through its own window (used by the build).
Usage: python tools/windows_check.py target/release/bongplayer.exe out-folder"""
import json, math, os, struct, subprocess, sys, time, wave
from playwright.sync_api import sync_playwright

exe, out = sys.argv[1], os.path.abspath(sys.argv[2])
music = os.path.join(out, "Glazba")
os.makedirs(music, exist_ok=True)
for name, hz, bpm in (("Ana Šimić - Ljetna noć", 220, 124), ("Čičak - Žuti đir", 262, 126), ("Đuro - Šuma", 330, 128)):
    with wave.open(os.path.join(music, name + ".wav"), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(22050)
        beat = 60 / bpm
        w.writeframes(b"".join(struct.pack("<h", int(9000 * math.sin(i * hz / 22050 * 6.2832) * 0.4 + 16000 * math.sin(i * 60 / 22050 * 6.2832) * math.exp(-((i / 22050) % beat) * 14))) for i in range(22050 * 60)))
with open(os.path.join(music, "Ana Šimić - Ljetna noć.lrc"), "w", encoding="utf-8") as f:
    f.write("[00:01.00]Svjetla se pale niz rivu\n[00:05.00]a grad još ne zna za san\n[00:30.00]kraj\n")
with open(os.path.join(out, "Petak.m3u"), "wb") as f:
    f.write("#EXTM3U\r\nGlazba\\Čičak - Žuti đir.wav\r\nQ:\\nema\\Izgubljeno.mp3\r\n".encode("cp1250"))

# The policy Microsoft provides for this; the environment variable is ignored for administrators.
for root in ("HKLM", "HKCU"):
    subprocess.run(["reg", "add", root + r"\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments",
                    "/v", "bongplayer.exe", "/t", "REG_SZ", "/d", "--remote-debugging-port=9333", "/f"], capture_output=True)
app = subprocess.Popen([exe])
failed = []
try:
    with sync_playwright() as p:
        for _ in range(60):
            time.sleep(1)
            if app.poll() is not None: sys.exit(f"The program closed by itself ({app.returncode})")
            try: page = p.chromium.connect_over_cdp("http://127.0.0.1:9333").contexts[0].pages[0]; break
            except Exception: pass
        else: sys.exit("The window never appeared")
        problems = []
        page.on("console", lambda m: problems.append(m.text) if m.type == "error" else None)
        page.wait_for_selector(".top", timeout=30000)
        call = lambda **c: page.evaluate("c => window.__TAURI_INTERNALS__.invoke('call', { c }).catch(e => ({ error: String(e) }))", c)
        state = lambda: call(type="state")["state"]
        def check(name, f, wait=20):
            end = time.time() + wait
            ok = False
            while not ok and time.time() < end:
                try: ok = bool(f())
                except Exception: ok = False
                if not ok: time.sleep(0.2)
            print(("ok    " if ok else "FAIL  ") + name, flush=True)
            if not ok: failed.append(name)
        page.screenshot(path=os.path.join(out, "1-first-start.png"))
        call(type="addFolder", path=music)
        check("songs with Croatian names appear in the list", lambda: page.locator(".tr").count() == 3)
        check("and are analysed", lambda: page.locator(".tr .bpm", has_text="124.0").count() == 1, 60)
        page.locator(".tr", has_text="Ljetna noć").dblclick()
        check("a double click loads the deck", lambda: "Ljetna noć" in page.locator(".deck.d0 .name").inner_text())
        page.keyboard.press("Space")
        check("Space plays it", lambda: page.locator(".d0 .transport.playing").count() == 1)
        check("time moves on", lambda: page.locator(".deck.d0 .platter .label span").inner_text() >= "0:02")
        check("the waveform arrives", lambda: page.locator(".wave .hint").count() == 0)
        page.keyboard.press("F5"); check("F5 ducks instead of reloading", lambda: state()["duck"]); page.keyboard.press("F5")
        call(type="importPlaylist", path=os.path.join(out, "Petak.m3u"))
        check("a Windows playlist becomes a crate, missing file in red", lambda: page.locator(".tr").count() == 2 and page.locator(".tr.broken").count() == 1)
        page.locator("aside .place").first.click()
        page.wait_for_timeout(600); page.screenshot(path=os.path.join(out, "2-playing.png"))
        page.get_by_role("tab", name="KARAOKE").click()
        check("lyrics from the .lrc file", lambda: "grad" in page.locator(".lines").inner_text())
        page.screenshot(path=os.path.join(out, "3-karaoke.png"))
        page.get_by_role("tab", name="MIX").click()
        o = state()["output"]
        print("Sound cards here:", [c["name"] for c in o["cards"]], "| playing on:", o["master"], "|", o["problem"])
        if problems: failed.append("messages in the console: " + "; ".join(problems))
finally:
    subprocess.run(["taskkill", "/PID", str(app.pid)], capture_output=True)
    try: print("closed with code", app.wait(15))
    except subprocess.TimeoutExpired: app.kill(); failed.append("did not close when asked")
print("FAILED: " + "; ".join(failed) if failed else "The Windows program works.")
sys.exit(bool(failed))
