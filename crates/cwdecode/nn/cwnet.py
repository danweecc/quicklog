"""Neural signal layer prototype for the CW decoder: CTC network on the 1 kHz complex
baseband that `examples/nndata` writes.

  python cwnet.py train <data dir> <model.pt> [epochs]
  python cwnet.py eval  <data dir> <model.pt>          # val, bench (lmbench synth), real
  python cwnet.py speed <model.pt>                     # inference speed CPU vs CUDA

Features: STFT of the baseband (32-sample Hann window = 32 ms, FFT 64, hop 4 ms), the 17
bins within +-125 Hz, log power relative to the recording's noise floor. Network: small 2-D
conv front, time stride 2 (8 ms frames), 2-layer bidirectional GRU, CTC over the alphabet.
"""
import math
import os
import sys
import time

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

ALPHA = " abcdefghijklmnopqrstuvwxyz0123456789/?=+.,-"  # index + 1; 0 = CTC blank
# CARRIER=1: one more class, `~`, a steady carrier on the channel (nndata NN_V11); never shown.
if os.environ.get("CARRIER") == "1":
    ALPHA += "~"
CH = {c: i + 1 for i, c in enumerate(ALPHA)}
# QuickLog, ExpertSDR3 and the desktop share this GPU: keep our share small, so
# their allocations never fail (QuickLog closed once while training + eval held ~10 GB).
GPU_SHARE = float(os.environ.get("GPU_SHARE", "0.25"))
if torch.cuda.is_available():
    torch.cuda.set_per_process_memory_fraction(GPU_SHARE)

CLIP = int(os.environ.get("CLIP_S", "16")) * 1000  # samples per training clip (16 s at 1 kHz)
NFFT, WIN, HOP, HALF = 64, 32, 4, 8


def encode(text):
    return [CH[c] for c in text if c in CH]


def norm_text(s):
    return " ".join(s.lower().split())


# ---------------------------------------------------------------- features


def features(x):
    """x: complex64 tensor (B, T) -> (B, 17, frames) float."""
    win = torch.hann_window(WIN, device=x.device)
    X = torch.stft(x, NFFT, hop_length=HOP, win_length=WIN, window=win, center=True,
                   return_complex=True, onesided=False)  # (B, NFFT, frames)
    X = torch.cat([X[:, NFFT - HALF:], X[:, :HALF + 1]], dim=1)  # -125 .. +125 Hz
    p = X.real ** 2 + X.imag ** 2 + 1e-12
    lp = torch.log10(p)
    # Noise floor: 20th percentile of all cells of the recording (robust to the signal).
    flat = lp.flatten(1)
    k = max(1, int(flat.shape[1] * 0.2))
    floor = flat.kthvalue(k, dim=1).values
    return (lp - floor[:, None, None]) / 2.0


# ---------------------------------------------------------------- model


# Fusion with the classic decoder: its key-down evidence (one log-likelihood ratio per 2 ms
# tick, `nndata llr`) as an extra input beside the spectrum (EXTRA=1).
EXTRA = os.environ.get("EXTRA") == "1"


def llr_frames(llr, T):
    """(B, ticks) evidence -> (B, T) at the 4 ms feature frames, scaled and clipped."""
    l = llr[:, ::2][:, :T]
    if l.shape[1] < T:
        l = F.pad(l, (0, T - l.shape[1]))
    return (l / 5.0).clamp(-3, 3)


def llr_of(c32_path):
    """The classic decoder's evidence for a 1 kHz baseband file (cached beside it)."""
    out = c32_path + ".llr"
    if not os.path.exists(out):
        import subprocess
        exe = os.path.join(os.environ.get("LOCALAPPDATA", ""), "cwml", "target", "release", "examples", "nndata.exe")
        subprocess.run([exe, "llr", c32_path, "0", out], check=True)
    return np.fromfile(out, dtype=np.float32)


class CwNet(nn.Module):
    def __init__(self, hidden=int(os.environ.get("HIDDEN", "128")), layers=2, extra=None):
        super().__init__()
        self.extra = EXTRA if extra is None else extra
        if self.extra:
            self.lconv = nn.Sequential(nn.Conv1d(1, 16, 15, padding=7), nn.ReLU(), nn.Conv1d(16, 16, 5, padding=2, stride=2), nn.ReLU())
        self.conv = nn.Sequential(
            nn.Conv2d(1, 16, 3, padding=1), nn.BatchNorm2d(16), nn.ReLU(),
            nn.Conv2d(16, 32, 3, stride=(2, 2), padding=1), nn.BatchNorm2d(32), nn.ReLU(),
            nn.Conv2d(32, 32, 3, padding=1), nn.BatchNorm2d(32), nn.ReLU(),
        )
        self.proj = nn.Linear(32 * 9 + (16 if self.extra else 0), hidden)
        self.rnn = nn.GRU(hidden, hidden, num_layers=layers, batch_first=True,
                          bidirectional=True, dropout=0.1)
        self.out = nn.Linear(2 * hidden, len(ALPHA) + 1)

    def forward(self, f, llr=None):  # f: (B, 17, T); llr: (B, ticks) or None
        h = self.conv(f[:, None])  # (B, 32, 9, T/2)
        b, c, q, t = h.shape
        h = h.permute(0, 3, 1, 2).reshape(b, t, c * q)
        if self.extra:
            l = llr_frames(llr, f.shape[2]) if llr is not None else torch.zeros(b, f.shape[2], device=f.device)
            e = self.lconv(l[:, None])[:, :, :t]  # (B, 16, T/2)
            if e.shape[2] < t:
                e = F.pad(e, (0, t - e.shape[2]))
            h = torch.cat([h, e.transpose(1, 2)], dim=2)
        h = F.relu(self.proj(h))
        h, _ = self.rnn(h)
        return self.out(h)  # (B, T/2, classes) logits


def greedy(logits):
    """logits (T, C) -> text."""
    best = logits.argmax(-1).tolist()
    out, prev = [], 0
    for k in best:
        if k != prev and k != 0:
            out.append(ALPHA[k - 1])
        prev = k
    return norm_text("".join(out).replace("~", " "))


# ---------------------------------------------------------------- data


def load_clips(d):
    raw = np.memmap(os.path.join(d, "clips.c32"), dtype=np.complex64, mode="r")
    labels = [l.split("\t") for l in open(os.path.join(d, "labels.txt"), encoding="utf-8").read().splitlines()]
    n = len(labels)
    return raw[: n * CLIP].reshape(n, CLIP), [encode(l[0]) for l in labels], labels


def load_llr(d, n):
    return np.fromfile(os.path.join(d, "llr.f32"), dtype=np.float32)[: n * CLIP // 2].reshape(n, CLIP // 2)


def load_c32(path):
    return np.fromfile(path, dtype=np.complex64)


# ---------------------------------------------------------------- scoring (score.rs)


def best_match_distance(a, b):
    if not a:
        return 0
    prev = [0] * (len(b) + 1)
    for i in range(1, len(a) + 1):
        cur = [i] + [0] * len(b)
        ai = a[i - 1]
        for j in range(1, len(b) + 1):
            cur[j] = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (ai != b[j - 1]))
        prev = cur
    return min(prev)


def overs_error(overs, actual):
    actual = norm_text(actual)
    e = sum(best_match_distance(o, actual) for o in overs)
    return e, sum(len(o) for o in overs)


# ---------------------------------------------------------------- train


def train(ddir, out, epochs=30):
    dev = "cuda"
    torch.manual_seed(0)
    parts = sorted(p for p in os.listdir(ddir) if p.startswith("train"))
    X, Y, LL = [], [], []
    for p in parts:
        x, y, _ = load_clips(os.path.join(ddir, p))
        X.append(np.asarray(x))
        Y += y
        if EXTRA:
            LL.append(load_llr(os.path.join(ddir, p), len(y)))
    X = np.concatenate(X)
    LL = np.concatenate(LL) if EXTRA else None
    vx, vy, _ = load_clips(os.path.join(ddir, "val"))
    vx = np.asarray(vx)
    vl = load_llr(os.path.join(ddir, "val"), len(vy)) if EXTRA else None
    print(f"train {len(X)} clips ({len(X) * 16 / 3600:.0f} h), val {len(vx)}", flush=True)
    model = CwNet().to(dev)
    if os.environ.get("INIT"):  # fine-tune from an earlier model
        sd = torch.load(os.environ["INIT"], map_location=dev)
        if EXTRA and sd["proj.weight"].shape != model.proj.weight.shape:
            # Start exactly where the spectrum-only model was: the new inputs weigh 0.
            w = torch.zeros_like(model.proj.weight)
            w[:, : sd["proj.weight"].shape[1]] = sd["proj.weight"]
            sd["proj.weight"] = w
        if sd["out.weight"].shape != model.out.weight.shape:
            # New classes (the carrier symbol): start them unlikely.
            w = torch.zeros_like(model.out.weight)
            b = torch.full_like(model.out.bias, -5.0)
            k = sd["out.weight"].shape[0]
            w[:k], b[:k] = sd["out.weight"], sd["out.bias"]
            sd["out.weight"], sd["out.bias"] = w, b
        missing = model.load_state_dict(sd, strict=False)
        print(f"new layers: {missing.missing_keys}", flush=True)
        print(f"starting from {os.environ['INIT']}", flush=True)
    print(f"params {sum(p.numel() for p in model.parameters()) / 1e3:.0f} k", flush=True)
    bs = int(os.environ.get("BS", "32"))
    steps = epochs * (len(X) // bs)
    opt = torch.optim.AdamW(model.parameters(), lr=1.5e-3, weight_decay=1e-4)
    sched = torch.optim.lr_scheduler.OneCycleLR(opt, max_lr=1.5e-3, total_steps=steps, pct_start=0.05)
    ctc = nn.CTCLoss(zero_infinity=True)
    best = 9.0
    step = 0
    for ep in range(epochs):
        model.train()
        perm = np.random.permutation(len(X))
        t0, tot = time.time(), 0.0
        for i in range(0, len(perm) - bs + 1, bs):
            idx = np.sort(perm[i:i + bs])
            x = torch.from_numpy(np.ascontiguousarray(X[idx])).to(dev, non_blocking=True)
            # Random gain and a random phase rotation (features are invariant anyway).
            f = features(x)
            ll = torch.from_numpy(LL[idx]).to(dev) if EXTRA else None
            ys = [Y[k] for k in idx]
            tgt = torch.tensor([c for y in ys for c in y], dtype=torch.long)
            tl = torch.tensor([len(y) for y in ys], dtype=torch.long)
            lg = model(f, ll)  # fp32: the GRU's backward is pathologically slow in bf16 (15 s vs 0.09 s)
            lp = lg.float().log_softmax(-1).transpose(0, 1)
            il = torch.full((bs,), lp.shape[0], dtype=torch.long)
            loss = ctc(lp, tgt, il, tl)
            opt.zero_grad(set_to_none=True)
            loss.backward()
            nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            opt.step()
            sched.step()
            step += 1
            tot += loss.item()
        cer = eval_clips(model, vx, vy, dev, vl=vl)
        n = len(perm) // bs
        print(f"epoch {ep + 1} loss {tot / n:.3f} val CER {cer:.4f} ({time.time() - t0:.0f} s)", flush=True)
        if cer < best:
            best = cer
            torch.save(model.state_dict(), out)


@torch.no_grad()
def eval_clips(model, vx, vy, dev, bs=int(os.environ.get("EVAL_BS", "20")), vl=None):
    model.eval()
    e = n = 0
    for i in range(0, len(vx), bs):
        x = torch.from_numpy(np.asarray(vx[i:i + bs])).to(dev)
        ll = torch.from_numpy(vl[i:i + bs]).to(dev) if vl is not None else None
        lg = model(features(x), ll).float().cpu()
        for k in range(len(lg)):
            want = norm_text("".join(ALPHA[c - 1] for c in vy[i + k]).replace("~", " "))
            got = greedy(lg[k])
            e += levenshtein(want, got)
            n += len(want)
    return e / max(n, 1)


def levenshtein(a, b):
    prev = list(range(len(b) + 1))
    for i in range(1, len(a) + 1):
        cur = [i] + [0] * len(b)
        for j in range(1, len(b) + 1):
            cur[j] = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] != b[j - 1]))
        prev = cur
    return prev[-1]


# ---------------------------------------------------------------- eval


@torch.no_grad()
def decode_long(model, x, dev, llr=None):
    """Whole recording in one pass (the GRU runs over any length). `llr`: the classic
    decoder's evidence (np, per 2 ms tick) for models with EXTRA inputs."""
    f = features(torch.from_numpy(x).to(dev)[None])
    T = f.shape[2]
    L = None
    if getattr(model, "extra", False) and llr is not None:
        L = llr_frames(torch.from_numpy(np.ascontiguousarray(llr)).to(dev)[None], T)
        L = torch.repeat_interleave(L, 2, dim=1)  # back to tick rate for forward()'s ::2
    win, ctx = 8000, 1000  # feature frames (4 ms): 32 s windows, 4 s of context each side
    if T <= win:
        return model(f, L * 5.0 if L is not None else None)[0].float().cpu()
    # cuDNN refuses very long sequences: overlapping windows, keep each one's middle.
    out = []
    start = 0
    while start < T:
        a = max(0, start - ctx)
        b = min(T, start + win - 2 * ctx + ctx)
        lg = model(f[:, :, a:b].contiguous(), L[:, 2 * a:2 * b] * 5.0 if L is not None else None)[0].float().cpu()
        keep_from = (start - a) // 2
        keep_to = keep_from + (min(T, start + win - 2 * ctx) - start + 1) // 2
        out.append(lg[keep_from:keep_to])
        start += win - 2 * ctx
    return torch.cat(out)


def evaluate(ddir, mpath, dump=None):
    dev = "cuda" if torch.cuda.is_available() else "cpu"
    model = CwNet().to(dev)
    model.load_state_dict(torch.load(mpath, map_location=dev))
    model.eval()
    vx, vy, vl = load_clips(os.path.join(ddir, "val"))
    # val by SNR band
    bands = [(-99, -4), (-4, 0), (0, 4), (4, 10), (10, 99)]
    with torch.no_grad():
        res = []
        for i in range(0, len(vx), 25):
            x = torch.from_numpy(np.asarray(vx[i:i + 25])).to(dev)
            lg = model(features(x)).float().cpu()
            for k in range(len(lg)):
                want = norm_text("".join(ALPHA[c - 1] for c in vy[i + k]).replace("~", " "))
                res.append((float(vl[i + k][1]), levenshtein(want, greedy(lg[k])), len(want)))
    print("VAL (random synthetic clips) CER by SNR (dB in 500 Hz):")
    for lo, hi in bands:
        sel = [r for r in res if lo <= r[0] < hi]
        print(f"  {lo:+4d}..{hi:+4d}: {sum(r[1] for r in sel) / max(1, sum(r[2] for r in sel)):.4f}  ({len(sel)} clips)")
    print(f"  all: {sum(r[1] for r in res) / sum(r[2] for r in res):.4f}")

    # bench = lmbench synth set
    cells = {}
    outs = {}
    for line in open(os.path.join(ddir, "bench", "index.txt")).read().splitlines():
        name, snr, wpm, text = line.split("\t")
        lg = decode_long(model, load_c32(os.path.join(ddir, "bench", name + ".c32")), dev)
        got = greedy(lg)
        outs[name] = lg
        e = best_match_distance(text, got)
        c = cells.setdefault(float(snr), [0, 0])
        c[0] += e
        c[1] += len(text)
    s = "SYNTH (lmbench set):"
    for snr in sorted(cells, reverse=True):
        s += f"  {snr:+.0f}dB {cells[snr][0] / cells[snr][1]:.4f}"
    tot = [sum(c[0] for c in cells.values()), sum(c[1] for c in cells.values())]
    print(s + f"  all {tot[0] / tot[1]:.4f}")

    # real
    e = n = 0
    rows = []
    for line in open(os.path.join(ddir, "real", "index.txt"), encoding="utf-8", errors="replace").read().splitlines():
        sig, fname, off, overs = line.split("\t")
        lg = decode_long(model, load_c32(os.path.join(ddir, "real", sig + ".c32")), dev)
        outs[sig] = lg
        got = greedy(lg)
        oo = [norm_text(o) for o in overs.split("|")]
        ee, nn_ = overs_error(oo, got)
        rows.append((fname, off, ee / max(nn_, 1), " | ".join(oo), got))
        e += ee
        n += nn_
    print(f"REAL: {e / n:.4f}  ({n} chars, {len(rows)} signals)")
    if os.environ.get("VERBOSE"):
        for r in rows:
            print(f"{r[0]} {r[1]}: {r[2]:.3f}\n  want {r[3]}\n  got  {r[4]}")
    if dump:
        # Per-frame log-probabilities for the Rust side (LM fusion experiments).
        os.makedirs(dump, exist_ok=True)
        for k, lg in outs.items():
            lg.log_softmax(-1).numpy().astype(np.float32).tofile(os.path.join(dump, k + ".lp"))


# ---------------------------------------------------------------- speed


def speed(mpath):
    torch.set_grad_enabled(False)
    res = []
    for dev in os.environ.get("DEVS", "cpu,cuda").split(","):
        model = CwNet().to(dev)
        model.load_state_dict(torch.load(mpath, map_location=dev))
        model.eval()
        for threads in ([1, 4, 16] if dev == "cpu" else [0]):
            if dev == "cpu":
                torch.set_num_threads(threads)
            for batch, secs in [(1, 1), (1, 16), (8, 16), (64, 16), (256, 1), (256, 4)]:
                x = (torch.randn(batch, secs * 1000) + 1j * torch.randn(batch, secs * 1000)).to(torch.complex64)
                for half in ([False, True] if dev == "cuda" else [False]):
                    # warm
                    for _ in range(3):
                        y = run(model, x, dev, half)
                    reps = 0
                    t0 = time.perf_counter()
                    while time.perf_counter() - t0 < 2.0 and reps < 200:
                        y = run(model, x, dev, half)
                        reps += 1
                    dt = (time.perf_counter() - t0) / reps
                    rtf = dt / (secs * batch)  # seconds of compute per second of one signal
                    tag = f"{dev}{'' if dev == 'cuda' else f' {threads}thr'}{' fp16' if half else ''}"
                    print(f"{tag:14s} batch {batch:3d} x {secs:2d} s: {dt * 1000:8.2f} ms/call, "
                          f"RTF {rtf:.2e} -> {1 / rtf:9.0f} signals real-time", flush=True)
                    res.append((tag, batch, secs, dt))
    return res


def run(model, x, dev, half):
    xd = x.to(dev)  # includes the host->GPU copy
    if half:
        with torch.autocast("cuda", dtype=torch.float16):
            lg = model(features(xd))
    else:
        lg = model(features(xd))
    p = lg.float().log_softmax(-1).cpu()  # and back
    return p


def decode_dir(d, mpath):
    """Every sigNNN.c32 in a scan dir (nndata scan): greedy text to nn.txt, log-probs to .lp."""
    dev = "cuda" if torch.cuda.is_available() else "cpu"
    model = CwNet().to(dev)
    model.load_state_dict(torch.load(mpath, map_location=dev))
    model.eval()
    with open(os.path.join(d, "nn.txt"), "w", encoding="utf-8") as fo:
        for f in sorted(os.listdir(d)):
            if not f.endswith(".c32"):
                continue
            lg = decode_long(model, load_c32(os.path.join(d, f)), dev)
            lg.log_softmax(-1).numpy().astype(np.float32).tofile(os.path.join(d, f[:-4] + ".lp"))
            fo.write(f"{f[:-4]}\t{greedy(lg)}\n")


if __name__ == "__main__":
    cmd = sys.argv[1]
    if cmd == "train":
        train(sys.argv[2], sys.argv[3], int(sys.argv[4]) if len(sys.argv) > 4 else 30)
    elif cmd == "eval":
        evaluate(sys.argv[2], sys.argv[3], sys.argv[4] if len(sys.argv) > 4 else None)
    elif cmd == "decode":
        decode_dir(sys.argv[2], sys.argv[3])
    elif cmd == "speed":
        speed(sys.argv[2])
