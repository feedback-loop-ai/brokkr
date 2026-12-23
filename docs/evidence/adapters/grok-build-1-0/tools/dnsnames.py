#!/usr/bin/env python3
"""Print the DNS names queried (port 53 sendto/sendmmsg payloads) and connect targets in an strace file."""
import re, sys, collections

def decode(s):
    # strace escapes: \NNN octal, \n, \t, \", \\
    out = bytearray(); i = 0
    while i < len(s):
        c = s[i]
        if c == '\\' and i + 1 < len(s):
            n = s[i + 1]
            if n in '01234567':
                j = i + 1
                while j < len(s) and j < i + 4 and s[j] in '01234567': j += 1
                out.append(int(s[i + 1:j], 8)); i = j; continue
            out.append({'n': 10, 't': 9, 'r': 13, 'v': 11, 'f': 12, '"': 34, '\\': 92}.get(n, ord(n))); i += 2; continue
        out.append(ord(c)); i += 1
    return bytes(out)

def qname(b):
    if len(b) < 13: return None
    i = 12; parts = []
    while i < len(b):
        l = b[i]
        if l == 0: break
        parts.append(b[i + 1:i + 1 + l].decode('ascii', 'replace')); i += 1 + l
    return '.'.join(parts)

names = collections.Counter(); conns = collections.Counter()
for line in open(sys.argv[1], errors='replace'):
    if 'htons(53)' in line:
        m = re.search(r'(?:sendto|sendmmsg)\(\d+, (?:\[\{msg_hdr=\{[^"]*)?"((?:[^"\\]|\\.)*)"', line)
        if m:
            n = qname(decode(m.group(1)))
            if n: names[n] += 1
    m = re.search(r'connect\(\d+, \{sa_family=AF_INET6?, sin6?_port=htons\((\d+)\).*?inet_(?:addr|pton)\((?:AF_INET6, )?"([^"]+)"', line)
    if m and m.group(1) != '53':
        conns[m.group(2) + ':' + m.group(1)] += 1
for n, c in sorted(names.items()): print('dns', n, c)
for n, c in sorted(conns.items()): print('connect', n, c)
