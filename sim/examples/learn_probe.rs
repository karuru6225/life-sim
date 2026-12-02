//! 学習で生まれつきの欠点を直せるかを見る実験。
//!
//! 初期個体のうち草食の、ある出力のバイアスをわざとずらしてから世界を進め、
//! 草食の数と、ずらした出力について「遺伝子のバイアス（進化で直る分）」と「学んだずれ（学習で直す分）」の平均を記録する。
//! learning=0 と 1 で比べ、学習ありのほうが早く立ち直るか、学んだずれがずらした向きの逆へそろうかを見る。
//!
//! 使い方:
//!   cargo run --release --features parallel --example learn_probe --manifest-path sim/Cargo.toml -- \
//!     [tick数] out=0 shift=-3 seed=1 learning=1 every=1000 [名前=値 ...]
//!
//! out は学ぶ出力の番号（genome::LEARNED の並び。0 = 食べる優先度、1 = 繁殖、2 = 逃げる、3 = 仲間、4 = 追い払う、5 = 自由、6 = 与える、7 = 巣を作る）

use sim::genome::{self, GENOME_LEN};
use sim::params::Params;
use sim::world::{CARNIVORE, HERBIVORE, World};

fn main() {
    let mut ticks: u64 = 20_000;
    let (mut seed, mut every, mut out_k, mut shift) = (1u64, 1000u64, 0usize, -3.0f32);
    let mut params = Params::default();
    for arg in std::env::args().skip(1) {
        if let Some((name, value)) = arg.split_once('=') {
            let value: f32 = value.parse().expect("値が数値ではない");
            match name {
                "seed" => seed = value as u64,
                "every" => every = value as u64,
                "out" => out_k = value as usize,
                "shift" => shift = value,
                _ if !params.set(name, value) => panic!("知らないパラメータ: {name}"),
                _ => {}
            }
        } else {
            ticks = arg.parse().expect("tick 数が数値ではない");
        }
    }
    let o = genome::LEARNED[out_k];
    let mut w = World::new(seed, params);
    for i in 0..w.count() {
        if w.kind[i] == HERBIVORE {
            genome::shift_out_bias(&mut w.genomes[i * GENOME_LEN..(i + 1) * GENOME_LEN], o, shift);
        }
    }
    println!("seed {seed}  learning={}  出力 {out_k} のバイアスを草食だけ {shift:+} ずらした", w.params.learning);
    println!("{:>7} {:>6} {:>5} | {:>8} {:>8} {:>6} {:>8}", "tick", "草食", "肉食", "遺伝子", "ずれ", "正の割合", "合計");
    for tick in 1..=ticks {
        w.step();
        if tick % every == 0 || tick == ticks {
            let herb: Vec<usize> = (0..w.count()).filter(|&i| w.kind[i] == HERBIVORE).collect();
            let n = herb.len().max(1) as f32;
            let bias = herb.iter().map(|&i| genome::out_bias_of(w.genome(i), o)).sum::<f32>() / n;
            let drift = herb.iter().map(|&i| w.learn[i].drift[out_k]).sum::<f32>() / n;
            let pos = herb.iter().filter(|&&i| w.learn[i].drift[out_k] > 0.0).count() as f32 / n;
            println!(
                "{tick:>7} {:>6} {:>5} | {bias:>+8.3} {drift:>+8.3} {:>5.0}% {:>+8.3}",
                herb.len(),
                w.count_kind(CARNIVORE),
                pos * 100.0,
                bias + drift
            );
            if herb.is_empty() {
                println!("草食が絶滅した");
                break;
            }
        }
    }
}
