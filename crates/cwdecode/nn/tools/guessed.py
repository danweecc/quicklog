"""Which letters to show as guessed: a word-decoded letter is 'heard' when the net's own
greedy path has it, aligned, with posterior >= T; otherwise guessed (the dictionary or
the search supplied it). Reports how often heard vs guessed letters are wrong.
  python guessed.py <W> <model> <ctclm PRINT file>"""
import sys, os, numpy as np, torch
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
from cwnet import CwNet, decode_long, ALPHA, norm_text, load_c32
W, mp, pf = sys.argv[1:4]
m = CwNet().cuda(); m.load_state_dict(torch.load(mp)); m.eval()
def greedy_q(x):
    with torch.no_grad(): p = decode_long(m, x, 'cuda').softmax(-1).numpy()
    k = p.argmax(1); out = []; prev = 0
    for i, c in enumerate(k):
        if c != prev and c != 0: out.append((ALPHA[c - 1], p[i].max()))
        prev = c
    o = []
    for c, q in out:
        if c == ' ' and (not o or o[-1][0] == ' '): continue
        o.append((c, q))
    while o and o[-1][0] == ' ': o.pop()
    return o
def align(a, b):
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
wd = {}
for l in open(pf, encoding='utf-8'):
    if l.startswith('sig') and ' LM=0: ' in l: k, t = l.rstrip('\n').split(' LM=0: ', 1); wd[k] = norm_text(t)
    elif l.startswith('sig') and l.rstrip().endswith('LM=0:'): wd[l.split(' ')[0]] = ''
stats = {T: [0, 0, 0, 0] for T in (0.3, 0.5, 0.7, 0.9)}  # heard n, heard wrong, guessed n, guessed wrong
for l in open(os.path.join(W, 'data/real/index.txt'), encoding='utf-8', errors='replace'):
    sig, f, off, ov = l.rstrip('\n').split('\t')
    ref = norm_text(' '.join(ov.split('|'))); t = wd.get(sig, '')
    if not t: continue
    g = greedy_q(load_c32(os.path.join(W, 'data/real', sig + '.c32'))); gt = ''.join(c for c, _ in g)
    q = [0.0] * len(t)
    for ia, ib in align(t, gt):
        if ia is not None and ib is not None and t[ia] == gt[ib]: q[ia] = g[ib][1]
    ok = [False] * len(t)
    for ia, ib in align(t, ref):
        if ia is not None and ib is not None and t[ia] == ref[ib]: ok[ia] = True
    for T, s in stats.items():
        for i, c in enumerate(t):
            if c == ' ': continue
            if q[i] >= T: s[0] += 1; s[1] += not ok[i]
            else: s[2] += 1; s[3] += not ok[i]
for T, (hn, hw, gn, gw) in stats.items():
    print(f"T {T}: heard {hn} letters, {hw / max(1, hn):.0%} wrong | guessed {gn} ({gn / (hn + gn):.0%} of letters), {gw / max(1, gn):.0%} wrong")
