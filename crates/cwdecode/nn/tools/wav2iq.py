"""I/Q WAV (ExpertSDR3 or other SDR recordings: left = I, right = Q) -> the raw float32
I/Q pairs the cwdecode tools read. Prints the sample rate.
  python wav2iq.py <in.wav> <out.iq> [--swap] [--secs=N]   (--swap if the spectrum comes out mirrored)"""
import os, sys, numpy as np
from scipy.io import wavfile
rate, d = wavfile.read(sys.argv[1])
if d.ndim != 2 or d.shape[1] < 2:
    sys.exit("not a 2-channel I/Q WAV")
scale = {np.dtype('int16'): 32768.0, np.dtype('int32'): 2147483648.0, np.dtype('uint8'): 128.0}.get(d.dtype, 1.0)
secs = [float(a.split('=')[1]) for a in sys.argv if a.startswith('--secs=')]
if secs:
    d = d[:int(secs[0] * rate)]
out = np.empty((len(d), 2), dtype=np.float32)
step = 1 << 20
for i in range(0, len(d), step):
    c = np.asarray(d[i:i + step, :2], dtype=np.float32)
    if d.dtype == np.uint8: c -= 128.0
    c /= scale
    out[i:i + step] = c[:, ::-1] if '--swap' in sys.argv else c
out.tofile(sys.argv[2])
print(f"{rate} Hz, {len(d) / rate:.1f} s, {d.dtype}")
