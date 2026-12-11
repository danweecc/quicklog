"""Write a trained CwNet's weights for the Rust forward pass (`src/net.rs`), batch norm
folded into the convolutions:  python export.py <model.pt> <out.bin>

Format: b"CWN1", then each tensor as u32 element count + little-endian f32, in this order:
conv1 w b, conv2 w b, conv3 w b (out, in, 3, 3), proj w (hidden, 288) b, for each GRU layer
(forward, then reverse) w_ih (3H, in) w_hh (3H, H) b_ih b_hh (gates r, z, n), out w b."""
import struct, sys
import torch

sd = torch.load(sys.argv[1], map_location="cpu")
out = []


def conv(i, bn):
    w, b = sd[f"conv.{i}.weight"], sd[f"conv.{i}.bias"]
    g, beta = sd[f"conv.{bn}.weight"], sd[f"conv.{bn}.bias"]
    m, v = sd[f"conv.{bn}.running_mean"], sd[f"conv.{bn}.running_var"]
    s = g / torch.sqrt(v + 1e-5)
    out.extend([w * s[:, None, None, None], (b - m) * s + beta])


conv(0, 1); conv(3, 4); conv(6, 7)
out.extend([sd["proj.weight"], sd["proj.bias"]])
layers = 1 + max(int(k.split("_l")[1][0]) for k in sd if k.startswith("rnn.weight_ih_l"))
for l in range(layers):
    for sfx in ("", "_reverse"):
        out.extend(sd[f"rnn.{n}_l{l}{sfx}"] for n in ("weight_ih", "weight_hh", "bias_ih", "bias_hh"))
out.extend([sd["out.weight"], sd["out.bias"]])
with open(sys.argv[2], "wb") as f:
    f.write(b"CWN1")
    for t in out:
        a = t.float().contiguous().flatten()
        f.write(struct.pack("<I", a.numel()))
        f.write(a.numpy().astype("<f4").tobytes())
print(len(out), "tensors", sum(t.numel() for t in out), "values")
