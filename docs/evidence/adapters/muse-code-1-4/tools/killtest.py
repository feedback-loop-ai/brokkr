#!/usr/bin/env python3
"""killtest.py NAME HOME CWD MODE(pid|pgrp) -- argv : start a turn, after 4 s send SIGTERM to the
muse pid only or to its process group, record the process tree before and after."""
import sys, os, subprocess, time, signal, json
name, home, cwd, mode = sys.argv[1:5]; argv = sys.argv[6:]
MUSE = '/var/tmp/probe-muse/inst/muse-bin-1.4.28-R10562.1'
argv = [MUSE if a == '$MUSE' else a for a in argv]
env = {'PATH': '/usr/bin:/bin', 'HOME': home, 'TMPDIR': home + '/tmp'}
os.makedirs(cwd, exist_ok=True)
def tree():
    return subprocess.run(['ps', '-eo', 'pid,ppid,pgid,sid,args', '--forest'], capture_output=True, text=True).stdout
out = open(f'/var/tmp/probe-muse/rec/{name}.stdout', 'wb'); err = open(f'/var/tmp/probe-muse/rec/{name}.stderr', 'wb')
p = subprocess.Popen(argv, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=err, start_new_session=True)
time.sleep(4)
def mine(t, root):
    rows = []
    for l in t.splitlines()[1:]:
        f = l.split(None, 4)
        rows.append((int(f[0]), int(f[1]), l))
    kids = {root}; changed = True
    while changed:
        changed = False
        for pid, ppid, l in rows:
            if ppid in kids and pid not in kids: kids.add(pid); changed = True
    keep = []
    for pid, ppid, l in rows:
        if pid in kids or ('sleep 25' in l and 'killtest' not in l and 'bash -c source' not in l):
            keep.append(' '.join(l.replace(MUSE, '$MUSE').split()))
    return keep
before = mine(tree(), p.pid)
if mode == 'pid': os.kill(p.pid, signal.SIGTERM)
else: os.killpg(p.pid, signal.SIGTERM)
t0 = time.time()
try: code = p.wait(timeout=30)
except subprocess.TimeoutExpired: os.killpg(p.pid, signal.SIGKILL); code = p.wait()
dt = time.time() - t0
time.sleep(1)
after = mine(tree(), p.pid)
rec = {'argv': ['$MUSE' if a == MUSE else a for a in argv], 'cwd': cwd, 'env': env, 'signal': f'SIGTERM to {mode} after 4 s',
       'exit': code, 'exit_after_signal_s': round(dt, 2), 'processes_before_signal': before, 'processes_1s_after_exit': after}
json.dump(rec, open(f'/var/tmp/probe-muse/rec/{name}.cmd', 'w'), indent=1)
open(f'/var/tmp/probe-muse/rec/{name}.exit', 'w').write(f'{code}\n')
print(json.dumps(rec, indent=1))
