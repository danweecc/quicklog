"""Calls right in ctclm PRINT output on the gap bench, read as the display would: adjacent
tokens joined when together they make a known word, and cq/de/tu/5nn split off the front.
  python gapcalls.py <print file> <lexicon> <tag>"""
import os, sys, re
lex = set(open(sys.argv[2]).read().split())
want = {l.split('\t')[0]: l.rstrip('\n').split('\t')[3] for l in open(os.path.join(os.environ['LOCALAPPDATA'], 'cwml', r'gap/bench/index.txt'))}
calls = set(open(os.path.join(os.environ['LOCALAPPDATA'], 'cwml', r'scp/gapcalls.txt')).read().split())
def display(t):
    ws = t.split(); out = []; i = 0
    while i < len(ws):
        if i + 1 < len(ws) and ws[i] + ws[i+1] in lex and ws[i] not in lex: out.append(ws[i] + ws[i+1]); i += 2; continue
        w = ws[i]
        for h in ('cq', 'de', 'tu', '5nn'):
            if w.startswith(h) and w[len(h):] in lex and w not in lex: out += [h]; w = w[len(h):]; break
        out.append(w); i += 1
    return out
for mode in ('raw', 'display'):
    ok = bad = tot = 0
    for l in open(sys.argv[1], encoding='utf-8'):
        if not l.startswith('g'): continue
        k, rest = l.rstrip('\n').split(' LM=', 1)
        t, x = rest.split(': ', 1) if ': ' in rest else (rest.rstrip(':'), '')
        if t != sys.argv[3]: continue
        w = want[k].split(); wc = [y for y in w if y in calls]; tot += len(wc)
        toks = x.split() if mode == 'raw' else display(x)
        got = [y for y in toks if re.search(r'\d', y) and re.search(r'[a-z]', y) and len(y) >= 3]
        ok += sum(min(got.count(c), wc.count(c)) for c in set(wc)); bad += sum(1 for y in got if y not in w)
    print(f"{mode:7s}: calls right {ok} of {tot}, wrong {bad}")
