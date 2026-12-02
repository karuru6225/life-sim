//! 保存ファイル（圧縮なしの .lifesim）を読み込み、一生のあいだの学習の使われ方を測る。世界は進めない。
//!
//! - 学習の遺伝子の分布: 速さ・ゆらぎの大きさ・トレースとずれの半減期（四分位）、報酬の重み（平均と正の割合）
//! - 学んだずれの大きさ: 最大の絶対値の平均と、上限に張り付いている個体の割合（OHSS のような崩れの目安）
//! - 学習が行動を変えているか: 今の入力で、学んだずれを足した出力と足さない出力（どちらもゆらぎなし）の差
//!
//! 使い方:
//!   cargo run --release --example learn_use --manifest-path sim/Cargo.toml -- world.lifesim

use sim::genome::{self, N_LEARNED, N_OUT, N_REWARDS, softsign};
use sim::learn::DRIFT_MAX;
use sim::world::{CARNIVORE, HERBIVORE, World};

const REWARD_NAMES: [&str; N_REWARDS] = ["食べた", "けが", "与えた", "身ごもった"];

/// 比べる出力（名前, 出力から 0〜1 の値を取り出す関数）。学ぶ出力の 8 つ
type Pick = fn(&[f32; N_OUT]) -> f32;
const OUTPUTS: [(&str, Pick); N_LEARNED] = [
    ("優先: 食べる", |o| genome::priorities(o)[0]),
    ("優先: 繁殖", |o| genome::priorities(o)[1]),
    ("優先: 逃げる", |o| genome::priorities(o)[2]),
    ("優先: 仲間", |o| genome::priorities(o)[3]),
    ("優先: 追い払う", |o| genome::priorities(o)[4]),
    ("優先: 自由", |o| genome::priorities(o)[5]),
    ("子に与える", |o| 0.5 + 0.5 * softsign(o[genome::OUT_FEED])),
    ("巣を作る", |o| 0.5 + 0.5 * softsign(o[genome::OUT_BUILD])),
];

fn quartiles(mut v: Vec<f32>) -> String {
    if v.is_empty() {
        return "—".into();
    }
    v.sort_by(f32::total_cmp);
    let q = |p: f32| v[((v.len() - 1) as f32 * p).round() as usize];
    format!("{:.4} / {:.4} / {:.4}", q(0.25), q(0.5), q(0.75))
}

fn main() {
    let path = std::env::args().nth(1).expect("保存ファイルを指定する");
    let data = std::fs::read(&path).expect("保存ファイルを読めない");
    let payload = strip_container(&data);
    let (mut w, _) = World::load(payload).unwrap_or_else(|e| panic!("読み込めない: {e}"));
    println!("tick {}  草食 {}  肉食 {}  learning={}", w.tick, w.count_kind(HERBIVORE), w.count_kind(CARNIVORE), w.params.learning);
    let inputs = w.brain_inputs();
    let half_life = |keep: f32| 0.5f32.ln() / keep.ln();

    for (kind, name) in [(HERBIVORE, "草食"), (CARNIVORE, "肉食")] {
        let members: Vec<usize> = (0..w.count()).filter(|&i| w.kind[i] == kind).collect();
        if members.is_empty() {
            continue;
        }
        let n = members.len() as f32;
        let lt: Vec<genome::LearnTraits> = members.iter().map(|&i| w.traits[i].learn).collect();
        println!("\n{name}（{} 体）", members.len());
        println!("  遺伝子（四分位 25% / 中央 / 75%）:");
        println!("    速さ            {}", quartiles(lt.iter().map(|t| t.rate).collect()));
        println!("    ゆらぎの大きさ  {}", quartiles(lt.iter().map(|t| t.noise).collect()));
        println!("    トレースの半減期 {}", quartiles(lt.iter().map(|t| half_life(t.trace_keep)).collect()));
        println!("    ずれの半減期    {}", quartiles(lt.iter().map(|t| half_life(t.drift_keep)).collect()));
        print!("  報酬の重み（平均 / 正の割合）:");
        for (r, label) in REWARD_NAMES.iter().enumerate() {
            let mean = lt.iter().map(|t| t.reward_weight[r]).sum::<f32>() / n;
            let pos = lt.iter().filter(|t| t.reward_weight[r] > 0.0).count() as f32 / n;
            print!("  {label} {mean:+.2} / {:.0}%", pos * 100.0);
        }
        println!();

        let drift: Vec<f32> = members.iter().map(|&i| w.learn[i].drift_max()).collect();
        let stuck = drift.iter().filter(|&&d| d >= DRIFT_MAX * 0.999).count() as f32 / n;
        println!(
            "  学んだずれの最大の絶対値: 平均 {:.3}、四分位 {}、上限に張り付き {:.1}%",
            drift.iter().sum::<f32>() / n,
            quartiles(drift.clone()),
            stuck * 100.0
        );
        // 出力ごとの、学んだずれの平均と正の個体の割合（向きがそろっているか。ばらばらなら 50% 前後）
        print!("  ずれの平均 / 正の割合:");
        for (k, (label, _)) in OUTPUTS.iter().enumerate() {
            let mean = members.iter().map(|&i| w.learn[i].drift[k]).sum::<f32>() / n;
            let pos = members.iter().filter(|&&i| w.learn[i].drift[k] > 0.0).count() as f32 / n;
            print!("  {label} {mean:+.3} / {:.0}%", pos * 100.0);
        }
        println!();

        println!("  学んだずれを外したときの出力の変化（変化の平均 / 0.05 を超える割合）:");
        let mut sums = [0.0f32; N_LEARNED];
        let mut over = [0usize; N_LEARNED];
        for &i in &members {
            let without = genome::think(w.genome(i), &inputs[i]);
            let offsets = w.learn[i].offsets();
            let mut with = without;
            for (k, &o) in genome::LEARNED.iter().enumerate() {
                with[o] += offsets[k];
            }
            for (k, (_, pick)) in OUTPUTS.iter().enumerate() {
                let d = (pick(&with) - pick(&without)).abs();
                sums[k] += d;
                over[k] += (d > 0.05) as usize;
            }
        }
        for (k, (label, _)) in OUTPUTS.iter().enumerate() {
            println!("    {label:<14} {:.3} / {:>3.0}%", sums[k] / n, over[k] as f32 / n * 100.0);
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
