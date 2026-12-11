"""Fuse classic and net text per signal. Align the two strings (edit distance); where they
agree keep it; where they differ, keep the net's letters if the net was confident there
(max posterior >= c), else the classic's. Reports the oracle (better decoder per signal).
  python fuse.py <W> <model.pt> <classic per_*.txt>"""
import sys, os, re, numpy as np, torch
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
from cwnet import CwNet, decode_long, ALPHA, norm_text, overs_error, load_c32
W, mp, pc = sys.argv[1:4]
cl = {}; key = None
for l in open(pc, encoding='utf-8', errors='replace'):
    m = re.match(r'^(\S+\.iq) ([+-]?\d+): ', l)
    if m: key = (m.group(1), int(m.group(2)))
    elif l.startswith('  got  ') and key: cl[key] = norm_text(l[7:].rstrip('\n'))
m = CwNet().cuda(); m.load_state_dict(torch.load(mp)); m.eval()
def net(x):
    with torch.no_grad(): p = decode_long(m, x, 'cuda').softmax(-1).numpy()
    k = p.argmax(1); out = []; prev = 0
    for i, c in enumerate(k):
        if c != prev and c != 0: out.append((ALPHA[c - 1], p[i].max()))
        prev = c
    # collapse spaces like norm_text, keeping confidences
    o = []
    for c, q in out:
        if c == ' ' and (not o or o[-1][0] == ' '): continue
        o.append((c, q))
    while o and o[-1][0] == ' ': o.pop()
    return o
def align(a, b):
    """Levenshtein alignment of strings a, b -> list of (ia or None, ib or None)."""
    n, k = len(a), len(b); D = np.zeros((n + 1, k + 1), int); D[:, 0] = range(n + 1); D[0, :] = range(k + 1)
    for i in range(1, n + 1):
        for j in range(1, k + 1):
            D[i, j] = min(D[i-1, j] + 1, D[i, j-1] + 1, D[i-1, j-1] + (a[i-1] != b[j-1]))
    i, j, path = n, k, []
    while i or j:
        if i and j and D[i, j] == D[i-1, j-1] + (a[i-1] != b[j-1]): path.append((i-1, j-1)); i -= 1; j -= 1
        elif i and D[i, j] == D[i-1, j] + 1: path.append((i-1, None)); i -= 1
        else: path.append((None, j-1)); j -= 1
    return path[::-1]
def fuse(c, nb, th):
    nt = ''.join(x for x, _ in nb); out = []
    path = align(c, nt)
    lastq = 1.0
    for ia, ib in path:
        if ib is not None: lastq = nb[ib][1]
        if ia is not None and ib is not None and c[ia] == nt[ib]: out.append(c[ia]); continue
        if ib is not None:
            if nb[ib][1] >= th: out.append(nt[ib])
            elif ia is not None: out.append(c[ia])
        else:
            # classic-only letter: keep it unless the net is confident around here
            if lastq < th: out.append(c[ia])
    return norm_text(''.join(out))
rows = []
for l in open(os.path.join(W, 'data/real/index.txt'), encoding='utf-8', errors='replace'):
    sig, f, off, ov = l.rstrip('\n').split('\t')
    if (f, int(off)) not in cl: continue
    o = [norm_text(t) for t in ov.split('|')]
    rows.append((o, cl[(f, int(off))], net(load_c32(os.path.join(W, 'data/real', sig + '.c32')))))
def score(fn):
    e = n = 0
    for o, c, nb in rows:
        a, b = overs_error(o, fn(c, nb)); e += a; n += b
    return e / n
print(len(rows), 'signals')
print('classic', round(score(lambda c, nb: c), 4))
print('net    ', round(score(lambda c, nb: norm_text(''.join(x for x, _ in nb))), 4))
e = n = 0
for o, c, nb in rows:
    ea, na = overs_error(o, c); eb, nb_ = overs_error(o, norm_text(''.join(x for x, _ in nb))); e += min(ea, eb); n += na
print('oracle per signal', round(e / n, 4))
for th in (0.3, 0.5, 0.6, 0.7, 0.8, 0.9, 0.95):
    print('fuse th', th, round(score(lambda c, nb: fuse(c, nb, th)), 4))
# Third voice: net + LM beam text (ctclm PRINT), if given.
if len(sys.argv) > 4:
    nl = {}
    for l in open(sys.argv[4], encoding='utf-8'):
        k, t = l.rstrip('\n').split(' LM=', 1); nl[k] = norm_text(t.split(': ', 1)[1] if ': ' in t else '')
    sigs = [l.split('\t')[0] for l in open(os.path.join(W, 'data/real/index.txt'), encoding='utf-8', errors='replace')]
    keys = [l.split('\t') for l in open(os.path.join(W, 'data/real/index.txt'), encoding='utf-8', errors='replace')]
    keep = [s for s, f in zip(sigs, keys) if (f[1], int(f[2])) in cl]
    rows3 = [(o, c, nb, nl[s]) for (o, c, nb), s in zip(rows, keep)]
    def sc3(fn):
        e = n = 0
        for o, c, nb, t in rows3:
            a, b = overs_error(o, fn(c, nb, t)); e += a; n += b
        return e / n
    print('net+LM ', round(sc3(lambda c, nb, t: t), 4))
    for th in (0.6, 0.8, 0.9):
        print('fuse classic + net, th', th, round(sc3(lambda c, nb, t: fuse(c, nb, th)), 4),
              '| net+LM in place of classic', round(sc3(lambda c, nb, t: fuse(t, nb, th)), 4),
              '| classic, then net+LM', round(sc3(lambda c, nb, t: fuse(t, [(x, th) for x in fuse(c, nb, th)], th + 1e-6) if False else fuse(c, [(x, q) for x, q in nb], th)), 4))
    # majority of three, aligned on the net+LM text
    def maj(c, nb, t, th):
        f1 = fuse(c, nb, th)
        return f1 if overs_error([t], f1)[0] <= overs_error([t], c)[0] else t
    for th in (0.8, 0.9):
        print('pick fused unless far from net+LM', th, round(sc3(lambda c, nb, t: maj(c, nb, t, th)), 4))
# Word-decoded net text as the net voice: confidences from the aligned greedy letters,
# 0 for letters only the dictionary supplied.  argv[5] = ctclm PRINT file, argv[6] = LM tag.
if len(sys.argv) > 6:
    wd = {}
    for l in open(sys.argv[5], encoding='utf-8'):
        if not l.startswith('sig'): continue
        k, rest = l.rstrip('\n').split(' LM=', 1)
        w, t = rest.split(': ', 1) if ': ' in rest else (rest.rstrip(':'), '')
        if w == sys.argv[6]: wd[k] = norm_text(t)
    def wconf(t, nb):
        g = ''.join(x for x, _ in nb); q = [0.0] * len(t)
        for ia, ib in align(t, g):
            if ia is not None and ib is not None and t[ia] == g[ib]: q[ia] = nb[ib][1]
        return list(zip(t, q))
    rw = [(o, c, nb, wconf(wd[s], nb)) for (o, c, nb), s in zip(rows, keep)]
    def sc4(fn):
        e = n = 0
        for o, c, nb, wb in rw:
            a, b = overs_error(o, fn(c, nb, wb)); e += a; n += b
        return e / n
    print('words alone', round(sc4(lambda c, nb, wb: norm_text(''.join(x for x, _ in wb))), 4))
    for th in (0.5, 0.7, 0.8, 0.9):
        print('vote classic + words, th', th, round(sc4(lambda c, nb, wb: fuse(c, wb, th)), 4))
