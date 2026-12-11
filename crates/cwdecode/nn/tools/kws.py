"""Is a given call in this audio? CTC keyword score (local Viterbi, relative to the best
unconstrained path) of the true call vs random decoy calls of the same shape."""
import sys, numpy as np, torch, random, string
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
from cwnet import CwNet, decode_long, ALPHA, CH
model_path, c32, call = sys.argv[1], sys.argv[2], sys.argv[3]
seg_s = float(sys.argv[4]) if len(sys.argv) > 4 else 60
m = CwNet().cuda(); m.load_state_dict(torch.load(model_path)); m.eval()
x = np.fromfile(c32, dtype=np.complex64)
def kw_score(lp, word):
    lab = [0]
    for c in word: lab += [CH[c], 0]
    lab = np.array(lab); S = len(lab)
    best = lp.max(1)
    cost = lp[:, lab] - best[:, None]  # (T, S) <= 0
    NEG = -1e9
    a = np.full(S, NEG); top = NEG
    for t in range(len(lp)):
        n = np.full(S, NEG)
        n[0] = max(a[0], 0.0)
        n[1] = max(a[1], a[0], 0.0)
        n[2:] = np.maximum(a[2:], a[1:-1])
        skip = (lab[2:] != 0) & (lab[2:] != lab[:-2])
        n[2:] = np.where(skip, np.maximum(n[2:], a[:-2]), n[2:])
        a = n + cost[t]
        top = max(top, a[-1], a[-2])
    return top
random.seed(1)
decoys = set()
while len(decoys) < 300:
    d = ''.join(random.choice(string.ascii_lowercase) for _ in range(2)) + random.choice('0123456789') + ''.join(random.choice(string.ascii_lowercase) for _ in range(3))
    if d != call: decoys.add(d)
decoys = sorted(decoys)
PRE = sys.argv[5] if len(sys.argv) > 5 else ""
call = PRE + call; decoys = [PRE + d for d in decoys]
n = int(seg_s * 1000)
with torch.no_grad():
    for k in range(len(x) // n):
        lp = decode_long(m, x[k * n:(k + 1) * n], 'cuda').log_softmax(-1).numpy()
        t = kw_score(lp, call)
        ds = np.array([kw_score(lp, d) for d in decoys])
        rank = 1 + int((ds >= t).sum())
        print(f"{k * seg_s:5.0f}s  {call} score {t:7.2f}  best decoy {ds.max():7.2f}  rank {rank}/{len(decoys) + 1}", flush=True)
