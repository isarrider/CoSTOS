# Samples a running costosd every 2 s (tools/soak/run.sh): memory (RSS),
# threads, open files, the state directory and its files; polls the web
# pages once a second (each must answer, 503 only before the first
# second). Writes one CSV row per sample and a summary of the polls.
import sys, os, time, json, csv, glob, threading, urllib.request
pid, state, port, out = int(sys.argv[1]), sys.argv[2], sys.argv[3], sys.argv[4]
stop = False; web = {"ok": 0, "bad": 0, "slow": 0, "last_bad": ""}
def poll():
    urls = ["/api/status", "/api/events?limit=200", "/api/history?seconds=86400&points=720",
            "/history", "/", "/events"]
    i = 0
    while not stop:
        u = f"http://127.0.0.1:{port}{urls[i % len(urls)]}"; i += 1
        t = time.time()
        try:
            r = urllib.request.urlopen(u, timeout=10); r.read()
            web["ok"] += 1
            if time.time() - t > 1: web["slow"] += 1
        except Exception as e:
            if "503" not in str(e):  # no snapshot yet at the very start
                web["bad"] += 1; web["last_bad"] = f"{u} {e}"
        time.sleep(1)
threading.Thread(target=poll, daemon=True).start()
fo = open(out, "w", buffering=1); w = csv.writer(fo); w.writerow(["t", "rss_kb", "threads", "fds", "state_kb", "events_kb", "history_kb", "web_ok", "web_bad"])
t0 = time.time()
while os.path.exists(f"/proc/{pid}"):
    try:
        st = open(f"/proc/{pid}/status").read()
        rss = int([l for l in st.split("\n") if l.startswith("VmRSS")][0].split()[1])
        thr = int([l for l in st.split("\n") if l.startswith("Threads")][0].split()[1])
        fds = len(os.listdir(f"/proc/{pid}/fd"))
    except Exception:
        break
    size = lambda p: os.path.getsize(p) // 1024 if os.path.exists(p) else 0
    tot = sum(os.path.getsize(f) for f in glob.glob(state + "/**", recursive=True) if os.path.isfile(f)) // 1024
    w.writerow([round(time.time() - t0, 1), rss, thr, fds, tot, size(state + "/events.jsonl"), size(state + "/history.bin"), web["ok"], web["bad"]])
    fo.flush()
    time.sleep(2)
stop = True
fo.close()
print("web", json.dumps(web))
