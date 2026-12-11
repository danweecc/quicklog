"""Callsigns right/wrong in decoder output vs the real-set transcripts, after splitting
run-together words the way the app's display does (cq/de/test/tu/5nn glued to a call).
  python calls.py <file> [kind: ctc LM-tag | lmbench]"""
import os, sys, re
CALL = re.compile(r'^(?=.*\d)(?=.*[a-z])[a-z0-9]{1,3}\d[a-z0-9]{0,3}[a-z]$')
HEAD = ['cqcq', 'cq', 'de', 'test', 'tu', '5nn', 'r']
TAIL = ['de', 'test', 'k', 'tu', '5nn']
def split(w):
    out = []
    while True:
        for h in HEAD:
            if w.startswith(h) and len(w) > len(h) + 2: out.append(h); w = w[len(h):]; break
        else: break
    tail = []
    for t in TAIL:
        if w.endswith(t) and len(w) > len(t) + 2 and CALL.match(w[:-len(t)]): tail = [t]; w = w[:-len(t)]; break
    return out + [w] + tail
want = {}
for l in open(os.path.join(os.environ['LOCALAPPDATA'], 'cwml', r'data/real/index.txt'), encoding='utf-8', errors='replace'):
    v = l.rstrip('\n').split('\t'); want[v[0]] = set(v[3].lower().replace('|', ' ').split())
f = sys.argv[1]; res = []
if len(sys.argv) > 2 and sys.argv[2] == 'lmbench':
    w = None
    for l in open(f, encoding='utf-8', errors='replace'):
        if l.startswith('  want '): w = set(l[7:].lower().replace('|', ' ').split())
        elif l.startswith('  got ') and w is not None: res.append((w, l[6:])); w = None
else:
    tag = sys.argv[2] if len(sys.argv) > 2 else '0'
    for l in open(f, encoding='utf-8'):
        if not l.startswith('sig'): continue
        k, rest = l.rstrip('\n').split(' LM=', 1)
        t, x = rest.split(': ', 1) if ': ' in rest else (rest.rstrip(':'), '')
        if t == tag: res.append((want[k], x))
for sp in (False, True):
    ok = bad = found = 0
    for w, t in res:
        toks = [y for x in t.split() for y in (split(x) if sp else [x])]
        cs = [x for x in toks if CALL.match(x)]
        ok += sum(c in w for c in cs); bad += sum(c not in w for c in cs); found += len({c for c in cs if c in w})
    print(f"{'split' if sp else 'raw  '}: right {ok}, wrong {bad} ({bad / max(1, ok + bad):.0%}), distinct true {found}")
