"""One table for a model: real set, synthetic weak set, junk on non-CW channels, BH6KOK
(as recorded and with extra noise), and the calls in a 13:07 off-air recording.
  HIDDEN=.. python suite.py <W> <model.pt> [gate T]"""
import sys, os, numpy as np, torch
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
from cwnet import CwNet, decode_long, features, ALPHA, norm_text, overs_error, best_match_distance, load_c32, llr_of
W, mp = sys.argv[1], sys.argv[2]
T = float(sys.argv[3]) if len(sys.argv) > 3 else 0.0
m = CwNet().cuda(); m.load_state_dict(torch.load(mp)); m.eval()
def lp_of(path):
    with torch.no_grad(): return decode_long(m, load_c32(path), 'cuda', llr_of(path) if m.extra else None).log_softmax(-1).numpy()
def text(lp, half=4):
    p = np.exp(lp); k = p.argmax(1)
    em = np.where((k != 0) & np.r_[True, k[1:] != k[:-1]])[0]
    cs = [(ALPHA[k[i] - 1], p[i].max()) for i in em]
    if T <= 0: return norm_text(''.join(c for c, _ in cs))
    q = np.array([x for _, x in cs]); out = []
    for i, (c, _) in enumerate(cs):
        if np.median(q[max(0, i - half):i + half + 1]) >= T: out.append(c)
        elif out and out[-1] != ' ': out.append(' ')
    return norm_text(''.join(out))
D = os.path.join(W, 'data')
e = n = 0
for l in open(os.path.join(D, 'real/index.txt'), encoding='utf-8', errors='replace'):
    sig, _, _, ov = l.rstrip('\n').split('\t')
    a, b = overs_error([norm_text(o) for o in ov.split('|')], text(lp_of(os.path.join(D, 'real', sig + '.c32'))))
    e += a; n += b
real = e / n
cells = {}
for l in open(os.path.join(D, 'bench/index.txt')):
    name, snr, wpm, t = l.rstrip('\n').split('\t')
    c = cells.setdefault(float(snr), [0, 0])
    c[0] += best_match_distance(t, text(lp_of(os.path.join(D, 'bench', name + '.c32'))))
    c[1] += len(t)
synth = ' / '.join(f"{cells[s][0] / cells[s][1]:.3f}" for s in sorted(cells, reverse=True))
sall = sum(c[0] for c in cells.values()) / sum(c[1] for c in cells.values())
junk = 0; nj = 0
for l in open(os.path.join(D, 'cap1/index.txt')):
    v = l.rstrip('\n').split('\t')
    if v[4] == '' and v[5] == '':
        junk += len(text(lp_of(os.path.join(D, 'cap1', v[0] + '.c32')))); nj += 1
PAT = "cq ur cq ur bh6kok " * 200
def bh(c32, L=30, WIN=20):
    lp = lp_of(c32); fpw = WIN * 125; r = []
    for i in range(0, len(lp) - fpw // 2, fpw):
        t = text(lp[i:i + fpw]); r.append(min(1.0, (best_match_distance(t, PAT) + max(0, L - len(t))) / L))
    return np.mean(r)
cap = os.path.join(W, 'cap')
b1, b10, b14, b2 = bh(os.path.join(cap, 'cap1_bh6kok.c32')), bh(os.path.join(cap, 'deg10.iq.-19315.c32')), bh(os.path.join(cap, 'deg14.iq.-19315.c32')), bh(os.path.join(cap, 'cap2_15m.iq.-19315.c32'))
j = text(lp_of(os.path.join(W, 'cap3', 'c3.iq.7696.c32')))
r = text(lp_of(os.path.join(W, 'cap3', 'c3.iq.-1304.c32')))
cj = sum(len(text(lp_of(os.path.join(W, 'cap5', f'c5.iq.{o}.c32')))) for o in (-17186, -729, 2821, 7942)) / 4 / 3.08
bg = text(lp_of(os.path.join(W, 'cap6', 'c6.iq.1685.c32')))
ru = text(lp_of(os.path.join(W, 'cap6', 'c6.iq.-9302.c32')))
jf = text(lp_of(os.path.join(W, 'cap5', 'c5.iq.10348.c32'))).count('jf4iqs')
print(f"{os.path.basename(mp):12s} gate {T}: real {real:.4f} | synth +6/+3/0/-2 {synth}, all {sall:.3f} | junk {junk / nj / 10:.1f}/min | BH6KOK rec {b1:.3f} +10dB {b10:.3f} +14dB {b14:.3f} deep {b2:.3f} | JF3BFS x{j.count('jf3bfs')} cq x{j.count('cq')} RA9MA x{r.count('ra9ma')} cq x{r.count('cq')} | carriers {cj:.1f}/min | JF4IQS x{jf} | BG7SSK x{bg.count('bg7ssk')} pse k x{bg.count('pse k')} RU0LL x{ru.count('ru0ll')}", flush=True)
