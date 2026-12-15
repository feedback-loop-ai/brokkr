#!/usr/bin/env python3
"""Replace the account's email and name with <account> (and any credential string with <credential>)
in every file under the lab's rec/ and dbg/ trees. Prints the files it changed; never prints a value."""
import json, os, glob, sys
d = json.load(open(os.path.expanduser('~/.grok/auth.json')))
v = list(d.values())[0]
pairs = [(v['key'], '<credential>'), (v['refresh_token'], '<credential>'),
         (v['email'], '<account>'), (v['first_name'], '<account>')]
roots = sys.argv[1:] or ['/var/tmp/probe-grok/rec', '/var/tmp/probe-grok/dbg']
for root in roots:
    for f in glob.glob(root + '/**/*', recursive=True):
        if not os.path.isfile(f) or os.path.islink(f):
            continue
        try:
            b = open(f, 'rb').read()
        except OSError:
            continue
        n = b
        for s, r in pairs:
            if s:
                n = n.replace(s.encode(), r.encode())
        if n != b:
            open(f, 'wb').write(n)
            print('redacted', f)
