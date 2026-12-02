//! 「子に与える」を遺伝子のしきい値で決める設定（feed_trait）で、しきい値がどう進化するかを見る。
//!
//! 一定の間隔で、種類ごとに次を出す:
//! - 数、しきい値の四分位、与える個体（しきい値 ≤ 1）の割合
//! - 区間内に与えた回数（1,000 tick・1 体あたり）、生まれた数、成熟前の死のうち餓死の割合
//!
//! 使い方:
//!   cargo run --release --features parallel --example feed_probe --manifest-path sim/Cargo.toml -- \
//!     [tick数] seed=1 feed_trait=1 every=10000 [名前=値 ...]

use sim::params::Params;
use sim::world::{CARNIVORE, HERBIVORE, World, death};

fn quartiles(mut v: Vec<f32>) -> String {
    if v.is_empty() {
        return "—".into();
    }
    v.sort_by(f32::total_cmp);
    let q = |p: f32| v[((v.len() - 1) as f32 * p).round() as usize];
    format!("{:.2}/{:.2}/{:.2}", q(0.25), q(0.5), q(0.75))
}

fn main() {
    let mut ticks: u64 = 120_000;
    let (mut seed, mut every) = (1u64, 10_000u64);
    let mut params = Params::default();
    for arg in std::env::args().skip(1) {
        if let Some((name, value)) = arg.split_once('=') {
            let value: f32 = value.parse().expect("値が数値ではない");
            match name {
                "seed" => seed = value as u64,
                "every" => every = value as u64,
                _ if !params.set(name, value) => panic!("知らないパラメータ: {name}"),
                _ => {}
            }
        } else {
            ticks = arg.parse().expect("tick 数が数値ではない");
        }
    }
    let mut w = World::new(seed, params);
    println!("seed {seed}  feed_trait={}", w.params.feed_trait);
    println!(
        "{:>7} | {:>6} {:>14} {:>5} {:>7} {:>6} {:>6} | {:>5} {:>14} {:>5} {:>7} {:>6} {:>6}",
        "tick", "草食", "しきい値", "与え手", "与/千t", "生まれ", "幼餓死", "肉食", "しきい値", "与え手", "与/千t", "生まれ", "幼餓死"
    );
    let mut last = w.census.clone();
    let mut pop_ticks = [0f64; 2];
    for tick in 1..=ticks {
        w.step();
        for k in [HERBIVORE, CARNIVORE] {
            pop_ticks[k as usize] += w.count_kind(k) as f64;
        }
        if tick % every == 0 || tick == ticks {
            let mut line = format!("{tick:>7}");
            for k in [HERBIVORE, CARNIVORE] {
                let ku = k as usize;
                let th: Vec<f32> = (0..w.count()).filter(|&i| w.kind[i] == k).map(|i| w.traits[i].feed_threshold).collect();
                let n = th.len();
                let feeders = th.iter().filter(|&&t| t <= 1.0).count() as f32 / n.max(1) as f32;
                let feeds = (w.census.feeds[ku] - last.feeds[ku]) as f64 / pop_ticks[ku].max(1.0) * 1000.0;
                let births = w.census.births[ku] - last.births[ku];
                let juv: u64 = (0..8).map(|c| w.census.juvenile_deaths[ku][c] - last.juvenile_deaths[ku][c]).sum();
                let juv_starved = w.census.juvenile_deaths[ku][death::STARVED as usize] - last.juvenile_deaths[ku][death::STARVED as usize];
                let starved = juv_starved as f32 / juv.max(1) as f32;
                line += &format!(
                    " | {n:>6} {:>14} {:>4.0}% {feeds:>7.2} {births:>6} {:>5.0}%",
                    quartiles(th),
                    feeders * 100.0,
                    starved * 100.0
                );
            }
            println!("{line}");
            last = w.census.clone();
            pop_ticks = [0.0; 2];
            if w.count_kind(CARNIVORE) == 0 {
                println!("肉食が絶滅した");
                break;
            }
        }
    }
}
