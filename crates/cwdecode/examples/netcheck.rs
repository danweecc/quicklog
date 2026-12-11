//! Compare the Rust forward pass with PyTorch's: `netcheck <in.c32> <torch logprobs .f32>`
//! (the second from `nn/cwnet.py`'s eval dump), and time it.
use cwdecode::dsp::C32;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let raw = std::fs::read(&a[1]).unwrap();
    let x: Vec<C32> = raw.chunks_exact(8).map(|c| C32::new(f32::from_le_bytes(c[..4].try_into().unwrap()), f32::from_le_bytes(c[4..].try_into().unwrap()))).collect();
    let t0 = std::time::Instant::now();
    let lp = cwdecode::net::decode_all(&x);
    let dt = t0.elapsed().as_secs_f64();
    println!("{} s of audio in {:.3} s ({:.1}x real time)", x.len() as f64 / 1000.0, dt, x.len() as f64 / 1000.0 / dt);
    if let Some(p) = a.get(2) {
        let r: Vec<f32> = std::fs::read(p).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        println!("rows rust {} torch {}", lp.len() / 45, r.len() / 45);
        let n = lp.len().min(r.len());
        let d = (0..n).map(|i| (lp[i] - r[i]).abs()).fold(0f32, f32::max);
        let arg = |v: &[f32], f: usize| (0..45).max_by(|&i, &j| v[f * 45 + i].total_cmp(&v[f * 45 + j])).unwrap();
        let agree = (0..n / 45).filter(|&f| arg(&lp, f) == arg(&r, f)).count();
        let dp = (0..n).map(|i| (lp[i].exp() - r[i].exp()).abs()).fold(0f32, f32::max);
        println!("max |diff| {d:.5}, in probability {dp:.5}, argmax agree {}/{}", agree, n / 45);
    }
}
