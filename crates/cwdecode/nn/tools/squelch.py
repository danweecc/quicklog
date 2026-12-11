import sys, os, numpy as np
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
from cwnet import ALPHA, overs_error, best_match_distance, norm_text
W = sys.argv[1]; dump = sys.argv[2]; C = len(ALPHA) + 1
def chars(lp):
    p = np.exp(lp); k = p.argmax(1)
    em = np.where((k != 0) & np.r_[True, k[1:] != k[:-1]])[0]
    return [(ALPHA[k[i] - 1], p[i].max()) for i in em]
def squelch(cs, T, half=4):
    if T <= 0: return norm_text(''.join(c for c, _ in cs))
    q = np.array([x for _, x in cs]); out = []
    for i, (c, _) in enumerate(cs):
        if np.median(q[max(0, i - half):i + half + 1]) >= T: out.append(c)
        elif out and out[-1] != ' ': out.append(' ')
    return norm_text(''.join(out))
real = [l.rstrip('\n').split('\t') for l in open(os.path.join(W, 'data/real/index.txt'), encoding='utf-8', errors='replace')]
bench = [l.rstrip('\n').split('\t') for l in open(os.path.join(W, 'data/bench/index.txt'))]
cap = {l.split('\t')[0]: l.rstrip('\n').split('\t') for l in open(os.path.join(W, 'data/cap1/index.txt'))}
R = [(np.fromfile(os.path.join(dump, r[0] + '.lp'), dtype=np.float32).reshape(-1, C), [norm_text(o) for o in r[3].split('|')]) for r in real]
B = [(np.fromfile(os.path.join(dump, b[0] + '.lp'), dtype=np.float32).reshape(-1, C), b[3]) for b in bench]
E = [np.fromfile(os.path.join(W, 'data/cap1', s + '.lp'), dtype=np.float32).reshape(-1, C) for s, v in cap.items() if v[4] == '' and v[5] == '']
Rc = [chars(lp) for lp, _ in R]; Bc = [chars(lp) for lp, _ in B]; Ec = [chars(lp) for lp in E]
for T in [0, 0.5, 0.6, 0.7, 0.8, 0.9]:
    e = n = 0
    for cs, (_, ov) in zip(Rc, R):
        a, b = overs_error(ov, squelch(cs, T)); e += a; n += b
    eb = nb = 0
    for cs, (_, t) in zip(Bc, B):
        eb += best_match_distance(t, squelch(cs, T)); nb += len(t)
    g = sum(len(squelch(cs, T)) for cs in Ec)
    print(f"T={T}: real CER {e/n:.4f}  synth CER {eb/nb:.4f}  junk on {len(Ec)} non-CW channels: {g} chars ({g/len(Ec)/10:.1f}/min each)")
