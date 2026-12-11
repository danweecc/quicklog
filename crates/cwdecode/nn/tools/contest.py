"""A crowded I/Q recording with no transcript: find the CW signals, decode each with the
classic decoder (LM off) and the net, and count callsign-shaped words each one reads at
least twice on the same signal (a contest station repeats its call; noise rarely repeats
a callsign exactly).
  python contest.py <W> <iq> <rate> <out dir> [model.pt] [max signals]"""
import sys, os, re, subprocess, numpy as np, torch
from concurrent.futures import ThreadPoolExecutor
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
from cwnet import CwNet, decode_long, ALPHA, norm_text
W, iq, rate, out = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]
mp = sys.argv[5] if len(sys.argv) > 5 else os.path.join(W, 'cwnet2.pt')
maxn = int(sys.argv[6]) if len(sys.argv) > 6 else 150
os.makedirs(out, exist_ok=True)
x = np.memmap(iq, dtype=np.complex64, mode='r')
N = 32768 if rate > 48000 else 16384
fq = np.fft.fftshift(np.fft.fftfreq(N, 1 / rate)); blk = rate * 10; P = []
for k in range(len(x) // blk):
    fr = np.lib.stride_tricks.sliding_window_view(np.asarray(x[k * blk:(k + 1) * blk]), N)[::N // 2] * np.hanning(N)
    p = (np.abs(np.fft.fftshift(np.fft.fft(fr, axis=1), axes=1)) ** 2).mean(0); P.append(p / np.median(p))
P = np.array(P); L = 10 * np.log10(P + 1e-9)
pres = (P > 10).sum(0); spread = L.std(0)
cand = np.where((pres >= 2) & (np.abs(fq) > 300) & (np.abs(fq) < rate / 2 - 1000) & ~((pres == len(P)) & (spread < 2.5)))[0]
cand = cand[np.argsort(-L.max(0)[cand])]
pk = []
for i in cand:
    if all(abs(fq[i] - fq[j]) > 60 for j in pk): pk.append(i)
    if len(pk) >= maxn: break
offs = sorted(float(fq[i]) for i in pk)
print(f"{len(offs)} signals", flush=True)
exe = os.path.join(W, 'target/release/examples/nndata.exe')
def classic(off):
    r = subprocess.run([exe, 'timed', iq, str(rate), f"{off:.0f}", '1000'], capture_output=True, text=True)
    t = [l.split('\t') for l in r.stdout.splitlines()]
    return ' '.join(v[2] for v in t if len(v) > 2 and v[1] == '0')
with ThreadPoolExecutor(16) as ex:
    cl = list(ex.map(classic, offs))
m = CwNet().cuda(); m.load_state_dict(torch.load(mp)); m.eval()
def greedy(lp):
    k = lp.argmax(1); o, prev = [], 0
    for c in k:
        if c != prev and c != 0: o.append(ALPHA[c - 1])
        prev = c
    return norm_text(''.join(o))
nn = []
for off in offs:
    bb = np.fromfile(f"{iq}.{off:.0f}.c32", dtype=np.complex64)
    with torch.no_grad(): nn.append(greedy(decode_long(m, bb, 'cuda').numpy()))
CALL = re.compile(r'^(?=.*\d)(?=.*[a-z])[a-z0-9]{1,3}\d[a-z0-9]{0,3}[a-z]$|^[a-z]{1,2}\d{1,2}[a-z]{1,4}$')
def calls(t):
    ws = [w for w in t.split() if 4 <= len(w) <= 7 and CALL.match(w)]
    return {w for w in set(ws) if ws.count(w) >= 2}
tc = tn = 0; both = 0
with open(os.path.join(out, 'decodes.txt'), 'w', encoding='utf-8') as f:
    for off, a, b in zip(offs, cl, nn):
        ca, cb = calls(a), calls(b)
        tc += len(ca); tn += len(cb); both += len(ca & cb)
        f.write(f"{off:+.0f} Hz\n  classic {sorted(ca)}: {a[:300]}\n  neural  {sorted(cb)}: {b[:300]}\n")
print(f"{os.path.basename(mp)}: repeated callsigns: classic {tc}, neural {tn}, both {both}; chars classic {sum(map(len, cl))} neural {sum(map(len, nn))}")
