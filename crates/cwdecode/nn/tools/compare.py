"""Side by side: classic decoder (LM off/on) and the net on given frequencies of an I/Q file.
  python compare.py <W> <iq> <centre Hz> <kHz,kHz,...> [model.pt]"""
import sys, os, subprocess, numpy as np, torch
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
from cwnet import CwNet, decode_long, ALPHA, norm_text
W, iq, centre, khz = sys.argv[1], sys.argv[2], float(sys.argv[3]), [float(k) for k in sys.argv[4].split(',')]
mp = sys.argv[5] if len(sys.argv) > 5 else os.path.join(W, 'cwnet2.pt')
x = np.fromfile(iq, dtype=np.complex64)
N = 16384; fq = np.fft.fftshift(np.fft.fftfreq(N, 1 / 48000)); blk = 48000 * 15
P = []
for k in range(len(x) // blk):
    fr = np.lib.stride_tricks.sliding_window_view(x[k * blk:(k + 1) * blk], N)[::N // 2] * np.hanning(N)
    p = (np.abs(np.fft.fftshift(np.fft.fft(fr, axis=1), axes=1)) ** 2).mean(0)
    P.append(p / np.median(p))
P = np.array(P)
m = CwNet().cuda(); m.load_state_dict(torch.load(mp)); m.eval()
def text(lp):
    k = lp.argmax(1); out, prev = [], 0
    for c in k:
        if c != prev and c != 0: out.append(ALPHA[c - 1])
        prev = c
    return norm_text(''.join(out))
for f in khz:
    off = f * 1000 - centre
    s = np.abs(fq - off) < 150
    score = np.where(s, (P > 10).sum(0) + np.log10(P.max(0)), -1)  # present most often, then strongest
    i = int(np.argmax(score)); off = float(fq[i])
    print(f"===== {f} kHz -> {(centre + off) / 1e3:.3f} kHz (offset {off:+.0f} Hz), present in {int((P[:, i] > 10).sum())}/{len(P)} 15 s blocks", flush=True)
    r = subprocess.run([os.path.join(W, 'target/release/examples/nndata.exe'), 'timed', iq, '48000', f"{off:.0f}", '30'], capture_output=True, text=True)
    beam = {}
    for l in r.stdout.splitlines():
        t, lm, txt = (l.split('\t') + [''])[:3]
        beam.setdefault(lm, []).append(txt)
    bb = np.fromfile(f"{iq}.{off:.0f}.c32", dtype=np.complex64)
    with torch.no_grad(): lp = decode_long(m, bb, 'cuda').numpy()
    fpw = 30 * 125
    for j in range(len(beam['0'])):
        print(f"{j*30:3d}s classic: {beam['0'][j]}\n     +lm    : {beam['0.3'][j]}\n     neural : {text(lp[j*fpw:(j+1)*fpw])}")
