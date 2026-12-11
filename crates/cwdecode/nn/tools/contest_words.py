"""Contest files: greedy net vs word decoder. For each signal contest.py found, count calls
read at least twice, and how many of those the classic decoder also read on that signal
(an independent check, since there's no transcript).
  python contest_words.py <W> <iq> <decodes dir from contest.py> <model> <lexicon>"""
import sys, os, re, subprocess, numpy as np, torch
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
from cwnet import CwNet, decode_long, greedy, load_c32
W, iq, out, mp, lexf = sys.argv[1:6]
offs, classic = [], []
for l in open(os.path.join(out, 'decodes.txt'), encoding='utf-8'):
    if l.endswith(' Hz\n'): offs.append(l.split()[0])
    elif l.startswith('  classic'): classic.append(l.split(': ', 1)[1] if ': ' in l else '')
from concurrent.futures import ThreadPoolExecutor
nnd = os.path.join(W, 'target/release/examples/nndata.exe')
rate = 96000 if 'cqww' in iq.lower() or 'hdsdr' in iq.lower() or os.path.basename(iq) == 'h.iq' else 48000
def cl(o):
    r = subprocess.run([nnd, 'timed', iq, str(rate), str(int(float(o))), '1000'], capture_output=True, text=True)
    return ' '.join(v[2] for v in (l.split('	') for l in r.stdout.splitlines()) if len(v) > 2 and v[1] == '0')
with ThreadPoolExecutor(16) as ex: classic = list(ex.map(cl, offs))
d = os.path.join(out, 'ctc'); os.makedirs(os.path.join(d, 'real'), exist_ok=True); os.makedirs(os.path.join(d, 'bench'), exist_ok=True)
open(os.path.join(d, 'bench', 'index.txt'), 'w').close()
m = CwNet().cuda(); m.load_state_dict(torch.load(mp)); m.eval()
g = []
with open(os.path.join(d, 'real', 'index.txt'), 'w') as f:
    for i, o in enumerate(offs):
        x = load_c32(f"{iq}.{int(float(o))}.c32")
        with torch.no_grad(): lg = decode_long(m, x, 'cuda')
        lg.log_softmax(-1).numpy().astype(np.float32).tofile(os.path.join(d, f'sig{i:03d}.lp'))
        g.append(greedy(lg)); f.write(f"sig{i:03d}\tx\t{o}\tx\n")
exe = os.path.join(W, 'target/release/examples/ctclm.exe')
env = dict(os.environ, PRINT='1', WORDS=lexf, WB='2', OOV='2', PB='0.6')
r = subprocess.run([exe, d, d, '0'], capture_output=True, text=True, env=env).stdout
wd = {}
for l in r.splitlines():
    if l.startswith('sig'):
        k, rest = l.split(' LM=', 1); wd[int(k[3:])] = rest.split(': ', 1)[1] if ': ' in rest else ''
CALL = re.compile(r'^(?=.*\d)(?=.*[a-z])[a-z0-9]{1,3}\d[a-z0-9]{0,3}[a-z]$')
def calls(t):
    ws = [w for w in t.split() if 4 <= len(w) <= 7 and CALL.match(w)]
    return {w for w in set(ws) if ws.count(w) >= 2}
for name, texts in (('net greedy', g), ('net + words', [wd.get(i, '') for i in range(len(offs))])):
    n = conf = 0
    for t, c in zip(texts, classic):
        cs = calls(t); n += len(cs); conf += sum(x in c.split() for x in cs)
    print(f"{name}: {n} repeated calls, {conf} also seen by the classic decoder ({conf / max(n, 1):.0%})")
n = conf = 0
for c, t in zip(classic, g):
    cs = calls(c); n += len(cs); conf += sum(x in t.split() for x in cs)
print(f"classic: {n} repeated calls, {conf} also seen by the greedy net ({conf / max(n, 1):.0%})")
