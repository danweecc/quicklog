import sys, os, numpy as np
sys.path.insert(0, sys.argv[2])
from cwnet import ALPHA, best_match_distance, norm_text
import torch
from cwnet import CwNet, decode_long
W = sys.argv[1]; c32 = sys.argv[3]; beamtxt = sys.argv[4]; WIN = 20
PAT = ("cq ur cq ur bh6kok " * 200)
m = CwNet().cuda(); m.load_state_dict(torch.load(os.path.join(W, 'cwnet.pt'))); m.eval()
x = np.fromfile(c32, dtype=np.complex64)
lp = decode_long(m, x, 'cuda').numpy()
def greedy(rows):
    out, prev = [], 0
    for k in rows.argmax(-1):
        if k != prev and k != 0: out.append(ALPHA[k - 1])
        prev = k
    return norm_text(''.join(out))
fpw = WIN * 125  # 8 ms frames
nn = [greedy(lp[i:i + fpw]) for i in range(0, len(lp), fpw)]
beam = {0: [], 1: []}
for line in open(beamtxt, encoding='utf-8'):
    t, lm, txt = (line.rstrip('\n').split('\t') + [''])[:3]
    beam[0 if lm == '0' else 1].append(txt)
def snr(seg):
    n = 32; fr = np.lib.stride_tricks.sliding_window_view(seg, n)[::4] * np.hanning(n)
    P = np.abs(np.fft.fftshift(np.fft.fft(fr, 64, axis=1), axes=1)) ** 2
    c = P[:, 30:35].max(axis=1); noise = np.median(P[:, list(range(5, 20)) + list(range(45, 60))])
    on = np.percentile(c, 90)
    return 10 * np.log10(max(on - noise, 1e-12) / noise) - 10 * np.log10(500 / 47)
L = float(sys.argv[5]) if len(sys.argv) > 5 else np.median(sorted([len(t) for t in nn[:len(nn) // 3]])[-6:])
print(f"expected ~{L:.0f} chars per {WIN} s window")
rows = []
for i in range(min(len(nn), len(beam[0]))):
    s = snr(x[i * WIN * 1000:(i + 1) * WIN * 1000])
    r = [s]
    for t in (beam[0][i], beam[1][i], nn[i]):
        e = best_match_distance(t, PAT) + max(0, L - len(t))
        r.append(min(1.0, e / L))
    rows.append((i * WIN, r, nn[i], beam[1][i]))
    print(f"{i*WIN:4d}s SNR {s:5.1f}  beam {r[1]:.2f} beam+lm {r[2]:.2f} nn {r[3]:.2f} | nn: {nn[i][:45]:45s} | beam+lm: {beam[1][i][:45]}")
print()
for lo, hi in [(-99, 3), (3, 8), (8, 14), (14, 99)]:
    sel = [r for _, r, _, _ in rows if lo <= r[0] < hi]
    if sel: print(f"SNR {lo:+3d}..{hi:+3d} dB: {len(sel):2d} windows  beam {np.mean([r[1] for r in sel]):.3f}  beam+lm {np.mean([r[2] for r in sel]):.3f}  nn {np.mean([r[3] for r in sel]):.3f}")
