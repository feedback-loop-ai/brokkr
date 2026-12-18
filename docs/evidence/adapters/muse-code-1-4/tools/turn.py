#!/usr/bin/env python3
"""Record one muse turn byte for byte.

turn.py NAME [--home H] [--cwd D] [--env K=V]... [--env-secret K]... [--stdin none|open|FILE]
        [--timeout S] [--host-env] -- argv...

Writes rec/NAME.cmd, .stdout, .stderr, .exit. Runs under env -i with HOME=H, PATH=/usr/bin:/bin,
TMPDIR=H/tmp unless --host-env. The muse binary path is written as $MUSE in .cmd.
"""
import os, subprocess, sys, time, signal, json

LAB = '/var/tmp/probe-muse'
MUSE = LAB + '/inst/muse-bin-1.4.28-R10562.1'
REC = LAB + '/rec'

def muse_pids():
    out = subprocess.run(['ps', '-eo', 'pid,ppid,pgid,etimes,args'], capture_output=True, text=True).stdout
    rows = []
    for line in out.splitlines()[1:]:
        if 'muse-bin' in line and 'turn.py' not in line and 'ps -eo' not in line:
            rows.append(line.strip())
    return rows

def main():
    a = sys.argv[1:]
    name = a.pop(0)
    home = None; cwd = LAB; envs = []; secret = []; stdin = 'none'; timeout = 300; host_env = False
    while a and a[0] != '--':
        k = a.pop(0)
        if k == '--home': home = a.pop(0)
        elif k == '--cwd': cwd = a.pop(0)
        elif k == '--env': envs.append(a.pop(0))
        elif k == '--env-secret': secret.append(a.pop(0))
        elif k == '--stdin': stdin = a.pop(0)
        elif k == '--timeout': timeout = int(a.pop(0))
        elif k == '--host-env': host_env = True
        else: sys.exit('unknown opt ' + k)
    a.pop(0)
    argv = [MUSE if x == '$MUSE' else x for x in a]
    if host_env:
        env = dict(os.environ)
    else:
        env = {'PATH': '/usr/bin:/bin'}
        if home:
            env['HOME'] = home
            env['TMPDIR'] = home + '/tmp'
            os.makedirs(home + '/tmp', exist_ok=True)
    for e in envs:
        k, v = e.split('=', 1)
        env[k] = v
    for k in secret:
        env[k] = os.environ[k]
    os.makedirs(cwd, exist_ok=True)
    before = {r.split()[0] for r in muse_pids()}
    shown_argv = ['$MUSE' if x == MUSE else x for x in argv]
    cmd = {
        'argv': shown_argv,
        'cwd': cwd,
        'env': ('host environment' if host_env else
                {k: ('<secret>' if k in secret else v) for k, v in sorted(env.items())}),
        'stdin': stdin,
        'timeout_s': timeout,
    }
    if stdin == 'none':
        sin = subprocess.DEVNULL
    elif stdin == 'open':
        sin = subprocess.PIPE
    else:
        sin = open(stdin, 'rb')
    t0 = time.time()
    p = subprocess.Popen(argv, cwd=cwd, env=env, stdin=sin, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, start_new_session=True)
    try:
        out, err = p.communicate(timeout=timeout)
        code = p.returncode
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGTERM)
        try:
            out, err = p.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, signal.SIGKILL)
            out, err = p.communicate()
        code = 124
    dt = time.time() - t0
    time.sleep(0.5)
    after = [r for r in muse_pids() if r.split()[0] not in before]
    cmd['elapsed_s'] = round(dt, 2)
    cmd['muse_processes_left_after_exit'] = after
    with open(f'{REC}/{name}.cmd', 'w') as f:
        json.dump(cmd, f, indent=1)
        f.write('\n')
    open(f'{REC}/{name}.stdout', 'wb').write(out)
    open(f'{REC}/{name}.stderr', 'wb').write(err)
    open(f'{REC}/{name}.exit', 'w').write(f'{code}\n')
    print(f'== {name}: exit {code} in {dt:.1f}s; stdout {len(out)}B stderr {len(err)}B; left {len(after)}')
    if after:
        for r in after: print('   LEFT', r)

main()
