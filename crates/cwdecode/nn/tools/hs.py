"""One signal, every decoder variant, scored on a known passage (best-matching stretch).
  python hs.py <W> <iq> <rate> <offset Hz> "<passage>" [show]"""
import sys, os, subprocess, numpy as np, torch
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
from cwnet import CwNet, decode_long, greedy, load_c32, best_match_distance, norm_text
W, iq, rate, off, want = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4], norm_text(sys.argv[5])
show = len(sys.argv) > 6
L = os.path.join(W, 'scp', 'lexicon.txt')
nnd = os.path.join(W, 'target/release/examples/nndata.exe'); ctc = os.path.join(W, 'target/release/examples/ctclm.exe')
words = dict(WORDS=L, WB='1', OOV='1', PB='0.3'); bridge = dict(words, BR='1', BRC='1')
res = {}
for name, e in (('classic', {}), ('classic + words', words), ('classic + words + bridging', bridge)):
    r = subprocess.run([nnd, 'timed', iq, rate, off, '2000'], capture_output=True, text=True, env=dict(os.environ, LM_KEY='4', **e)).stdout
    res[name] = ' '.join(v[2] for v in (l.split('\t') for l in r.splitlines()) if len(v) > 2 and v[1] == '0.3')
c32 = f"{iq}.{int(float(off))}.c32"
d = os.path.join(W, 'hs_tmp'); os.makedirs(os.path.join(d, 'real'), exist_ok=True); os.makedirs(os.path.join(d, 'bench'), exist_ok=True)
open(os.path.join(d, 'bench', 'index.txt'), 'w').close(); open(os.path.join(d, 'real', 'index.txt'), 'w').write('sig000\tx\t0\tx\n')
for mn in ('cwnetA.pt', 'cwnet9b.pt'):
    m = CwNet().cuda(); m.load_state_dict(torch.load(os.path.join(W, mn))); m.eval()
    with torch.no_grad(): lg = decode_long(m, load_c32(c32), 'cuda')
    res[f'net {mn[5:-3]}'] = greedy(lg)
    lg.log_softmax(-1).numpy().astype(np.float32).tofile(os.path.join(d, 'sig000.lp'))
    for name, e in (('words', dict(words, WB='2', OOV='2', PB='0.6')), ('words + bridging', dict(words, WB='2', OOV='2', PB='0.6', BR='1', BRC='1'))):
        r = subprocess.run([ctc, d, d, '0'], capture_output=True, text=True, env=dict(os.environ, PRINT='1', **e)).stdout
        res[f'net {mn[5:-3]} + {name}'] = next((l.split(': ', 1)[1] for l in r.splitlines() if l.startswith('sig000')), '')
for k, t in res.items():
    t = norm_text(t)
    # the stretch of t that best matches the passage
    best = (9e9, '')
    for i in range(0, max(1, len(t) - len(want) // 2), 3):
        s = t[i:i + len(want) + 15]
        dd = best_match_distance(want, s)
        if dd < best[0]: best = (dd, s)
    print(f"{k:32s} {best[0] / len(want):.2f}  {best[1]}")
    if show: print('   ', t[:2000])
