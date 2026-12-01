//! 保存ファイル（圧縮なしの .lifesim）を読み込み、ホルモンの使われ方を測る。世界は進めない。
//!
//! - 物質ごと・できごとごとに、その物質を出す個体の割合（エミッタが 0.02 を超える）と、出す個体の平均の量
//! - 物質ごとに、何かを出している個体の半減期の中央と、今の濃度（入力の値 c / (1 + c)）の平均
//! - 脳がホルモンを使っているか: 濃度が出ている個体で、ホルモンの入力をすべて 0 にしたときの出力の変化
//!
//! 使い方:
//!   cargo run --release --example hormone_use --manifest-path sim/Cargo.toml -- world.lifesim

use sim::genome::{self, N_EVENTS, N_HORMONES, N_OUT, softsign};
use sim::world::{CARNIVORE, HERBIVORE, World};

const EVENT_NAMES: [&str; N_EVENTS] = ["産んだ", "交配", "けが", "食べた", "子が近い", "気温の差", "天敵"];

/// 比べる出力（名前, 出力から 0〜1 の値を取り出す関数）
type Pick = fn(&[f32; N_OUT]) -> f32;
const OUTPUTS: [(&str, Pick); 10] = [
    ("優先: 食べる", |o| genome::priorities(o)[0]),
    ("優先: 繁殖", |o| genome::priorities(o)[1]),
    ("優先: 逃げる", |o| genome::priorities(o)[2]),
    ("優先: 仲間", |o| genome::priorities(o)[3]),
    ("優先: 自由", |o| genome::priorities(o)[5]),
    ("速さ", |o| 0.5 + 0.5 * softsign(o[genome::OUT_THROTTLE])),
    ("食べる", |o| 0.5 + 0.5 * softsign(o[genome::OUT_EAT])),
    ("繁殖する", |o| 0.5 + 0.5 * softsign(o[genome::OUT_REPRODUCE])),
    ("巣を作る", |o| 0.5 + 0.5 * softsign(o[genome::OUT_BUILD])),
    ("子に与える", |o| 0.5 + 0.5 * softsign(o[genome::OUT_FEED])),
];

fn main() {
    let path = std::env::args().nth(1).expect("保存ファイルを指定する");
    let data = std::fs::read(&path).expect("保存ファイルを読めない");
    let payload = strip_container(&data);
    let (mut w, _) = World::load(payload).unwrap_or_else(|e| panic!("読み込めない: {e}"));
    println!("tick {}  草食 {}  肉食 {}", w.tick, w.count_kind(HERBIVORE), w.count_kind(CARNIVORE));
    let inputs = w.brain_inputs();

    for (kind, name) in [(HERBIVORE, "草食"), (CARNIVORE, "肉食")] {
        let members: Vec<usize> = (0..w.count()).filter(|&i| w.kind[i] == kind).collect();
        if members.is_empty() {
            continue;
        }
        let n = members.len() as f32;
        println!("\n{name}（{} 体）", members.len());
        println!("  出す個体の割合（出す個体の平均の量）:");
        print!("    {:<6}", "");
        for e in EVENT_NAMES {
            print!(" {e:>14}");
        }
        println!(" {:>10} {:>8}", "半減期", "濃度");
        for s in 0..N_HORMONES {
            print!("    物質 {}", s + 1);
            let mut any = vec![false; members.len()];
            for e in 0..N_EVENTS {
                let amounts: Vec<f32> = members.iter().map(|&i| genome::emission(w.genome(i), s, e)).collect();
                let emitters: Vec<f32> = amounts.iter().copied().filter(|&a| a > 0.02).collect();
                for (k, &a) in amounts.iter().enumerate() {
                    any[k] |= a > 0.02;
                }
                let mean = if emitters.is_empty() { 0.0 } else { emitters.iter().sum::<f32>() / emitters.len() as f32 };
                print!(" {:>7.1}%（{:.2}）", emitters.len() as f32 / n * 100.0, mean);
            }
            let mut hl: Vec<f32> = members.iter().zip(&any).filter(|(_, a)| **a).map(|(&i, _)| genome::half_life(w.genome(i), s)).collect();
            hl.sort_by(f32::total_cmp);
            let hl_mid = hl.get(hl.len() / 2).map_or("—".to_string(), |h| format!("{h:.0}"));
            let level = members.iter().map(|&i| inputs[i][genome::IN_HORMONE + s]).sum::<f32>() / n;
            println!(" {hl_mid:>10} {level:>8.3}");
        }

        // 脳がホルモンを使っているか
        let active: Vec<usize> = members
            .iter()
            .copied()
            .filter(|&i| (0..N_HORMONES).any(|s| inputs[i][genome::IN_HORMONE + s] > 0.01))
            .collect();
        println!("  ホルモンの入力を 0 にしたときの出力の変化（濃度が 0.01 を超える {} 体、{:.0}%。変化の平均 / 0.05 を超える割合）:", active.len(), active.len() as f32 / n * 100.0);
        if active.is_empty() {
            continue;
        }
        let mut sums = [0.0f32; OUTPUTS.len()];
        let mut over = [0usize; OUTPUTS.len()];
        for &i in &active {
            let full = genome::think(w.genome(i), &inputs[i]);
            let mut cut = inputs[i];
            for s in 0..N_HORMONES {
                cut[genome::IN_HORMONE + s] = 0.0;
            }
            let without = genome::think(w.genome(i), &cut);
            for (k, (_, pick)) in OUTPUTS.iter().enumerate() {
                let d = (pick(&full) - pick(&without)).abs();
                sums[k] += d;
                over[k] += (d > 0.05) as usize;
            }
        }
        let m = active.len() as f32;
        for (k, (label, _)) in OUTPUTS.iter().enumerate() {
            println!("    {label:<12} {:.3} / {:>3.0}%", sums[k] / m, over[k] as f32 / m * 100.0);
        }
    }
}

fn strip_container(data: &[u8]) -> &[u8] {
    assert!(data.starts_with(b"LIFESIM\n"), "life-sim の保存ファイル（圧縮なし）ではない");
    let len = u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
    let header = String::from_utf8_lossy(&data[12..12 + len]);
    println!("見出し: {header}");
    &data[12 + len..]
}
