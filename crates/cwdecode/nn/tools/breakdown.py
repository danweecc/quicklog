import sys, re, numpy as np, os
W = sys.argv[1]
def per(path):
    d = {}
    for line in open(path, encoding='utf-8', errors='replace'):
        m = re.match(r'^(\S+\.iq) ([+-]?\d+): ([\d.]+)', line)
        if m: d[(m.group(1), int(float(m.group(2))))] = float(m.group(3))
    return d
def stats(x):
    """SNR in 500 Hz and wpm from a 1 kHz complex baseband."""
    n = 32; hop = 4
    win = np.hanning(n)
    fr = np.lib.stride_tricks.sliding_window_view(x, n)[::hop] * win
    X = np.fft.fftshift(np.fft.fft(fr, 64, axis=1), axes=1)
    P = np.abs(X) ** 2
    c = P[:, 30:35].max(axis=1)  # +-30 Hz around 0
    noise_bin = np.median(P[:, list(range(5, 20)) + list(range(45, 60))])
    on = np.percentile(c, 95)
    snr_bin = 10 * np.log10(max(on - noise_bin, 1e-12) / noise_bin)
    enbw = 1.5 * 1000 / n
    snr500 = snr_bin - 10 * np.log10(500 / enbw)
    lc = 10 * np.log10(c + 1e-20); thr = (np.log10(noise_bin) * 10 + 10 * np.log10(on)) / 2
    k = np.convolve(lc > thr, np.ones(3) / 3, 'same') > 0.5
    runs = []; cur = 0
    for v in k:
        if v: cur += 1
        elif cur: runs.append(cur); cur = 0
    runs = np.array(runs) * hop / 1000.0
    runs = runs[runs > 0.02]
    if len(runs) < 10: return snr500, float('nan')
    dit = np.percentile(runs, 25)
    return snr500, 1.2 / dit
idx = {}
for line in open(os.path.join(W, 'data/real/index.txt'), encoding='utf-8', errors='replace'):
    sig, f, off, _ = line.rstrip('\n').split('\t')
    idx[(f, int(float(off)))] = sig
A, B, C = per(os.path.join(W, 'per_beam.txt')), per(os.path.join(W, 'per_beamlm.txt')), per(os.path.join(W, 'per_nn.txt'))
rows = []
for k, sig in idx.items():
    x = np.fromfile(os.path.join(W, 'data/real', sig + '.c32'), dtype=np.complex64)
    s, w = stats(x)
    rows.append((k, s, w, A.get(k), B.get(k), C.get(k)))
rows.sort(key=lambda r: r[1])
for r in rows: print(f"{r[0][0]:24s} {r[0][1]:+6d} snr {r[1]:6.1f} wpm {r[2]:5.1f}  beam {r[3]:.3f} beam+lm {r[4]:.3f} nn {r[5]:.3f}")
# need char counts for weighting: read index overs
nch = {}
for line in open(os.path.join(W, 'data/real/index.txt'), encoding='utf-8', errors='replace'):
    sig, f, off, ov = line.rstrip('\n').split('\t')
    nch[(f, int(float(off)))] = sum(len(' '.join(o.lower().split())) for o in ov.split('|'))
def grp(name, sel):
    n = sum(nch[r[0]] for r in sel)
    if not n: return
    f = lambda i: sum(r[i] * nch[r[0]] for r in sel) / n
    print(f"{name:28s} {len(sel):3d} sig {n:5d} ch   beam {f(3):.3f}  beam+lm {f(4):.3f}  nn {f(5):.3f}")
print()
for lo, hi in [(-99, 0), (0, 6), (6, 12), (12, 20), (20, 99)]:
    grp(f"SNR {lo}..{hi} dB", [r for r in rows if lo <= r[1] < hi])
for lo, hi in [(0, 18), (18, 25), (25, 32), (32, 99)]:
    grp(f"speed {lo}..{hi} wpm", [r for r in rows if lo <= r[2] < hi])
