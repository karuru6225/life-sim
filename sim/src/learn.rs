//! 一生のあいだの学習（ノードの摂動による強化学習。REINFORCE の一種）。
//!
//! 判断の段で、学ぶ出力（genome::LEARNED）にゆらぎ ξ を足して試し、そのゆらぎと報酬の相関で
//! 中間 → 出力の重みに足す「学んだずれ」D を動かす。
//!
//! ```text
//! e[o][h] ← e[o][h] × トレースの残る割合 ＋ ξ[o] × x[h]   （x は中間の出力。バイアスの列は 1）
//! D[o][h] ← D[o][h] × ずれの残る割合 ＋ 学習の速さ × (r − r̄) × e[o][h]
//! r̄ ← r̄ ＋ (r − r̄) / BASELINE_TICKS
//! ```
//!
//! ゆらぎは (世界のシード, 個体の id, tick, 出力の番号) のハッシュから作るので、共有の乱数を引かず、
//! 並列でも順番でも同じ結果になる。各個体は自分の値だけを書き換える

use crate::genome::{LEARN_COLS, LearnTraits, N_HIDDEN, N_LEARNED, N_REWARDS};

/// 学んだずれの上限（暴走の歯止め）
pub const DRIFT_MAX: f32 = 4.0;
/// 報酬の基準値（指数移動平均）の時定数（tick）
pub const BASELINE_TICKS: f32 = 200.0;

/// 個体ごとの学習の状態
#[derive(Clone, Copy, Debug)]
pub struct Learn {
    /// 学んだずれ D（学ぶ出力ごとに、中間ニューロン N_HIDDEN 個 ＋ バイアス）
    pub drift: [[f32; LEARN_COLS]; N_LEARNED],
    /// 適格度のトレース e
    pub trace: [[f32; LEARN_COLS]; N_LEARNED],
    /// 報酬の基準値 r̄
    pub baseline: f32,
    /// 前の学習の段から受け取った報酬（genome::RW_* ごと。繁殖に必要な量で割ってそろえた量。学習の段で 0 に戻す）
    pub reward: [f32; N_REWARDS],
}

impl Default for Learn {
    fn default() -> Self {
        Learn { drift: [[0.0; LEARN_COLS]; N_LEARNED], trace: [[0.0; LEARN_COLS]; N_LEARNED], baseline: 0.0, reward: [0.0; N_REWARDS] }
    }
}

impl Learn {
    /// 学んだずれが、学ぶ出力それぞれに足す量
    pub fn offsets(&self, hidden: &[f32; N_HIDDEN]) -> [f32; N_LEARNED] {
        // 使っている（出力が 0 でない）中間ニューロンだけを掛ける
        let mut idx = [0usize; N_HIDDEN];
        let mut n = 0;
        for (h, &x) in hidden.iter().enumerate() {
            if x != 0.0 {
                idx[n] = h;
                n += 1;
            }
        }
        std::array::from_fn(|o| {
            let d = &self.drift[o];
            let mut sum = d[N_HIDDEN];
            for &h in &idx[..n] {
                sum += d[h] * hidden[h];
            }
            sum
        })
    }

    /// 学んだずれの大きさ（全要素の絶対値の最大）。観察用
    pub fn drift_max(&self) -> f32 {
        self.drift.iter().flatten().fold(0.0f32, |m, &d| m.max(d.abs()))
    }

    /// 1 tick 分学ぶ。hidden と xi は、この tick の判断の段で使った中間の出力とゆらぎ。受け取った報酬は 0 に戻す
    pub fn update(&mut self, t: &LearnTraits, hidden: &[f32; N_HIDDEN], xi: &[f32; N_LEARNED]) {
        let r: f32 = (0..N_REWARDS).map(|k| t.reward_weight[k] * self.reward[k]).sum();
        self.reward = [0.0; N_REWARDS];
        let advantage = r - self.baseline;
        self.baseline += advantage / BASELINE_TICKS;
        let step = t.rate * advantage;
        for o in 0..N_LEARNED {
            let (e, d) = (&mut self.trace[o], &mut self.drift[o]);
            for c in 0..LEARN_COLS {
                let x = if c < N_HIDDEN { hidden[c] } else { 1.0 };
                // 使っていない中間ニューロンの列は 0 のまま変わらないので飛ばす（結果は同じ）
                if x == 0.0 && e[c] == 0.0 && d[c] == 0.0 {
                    continue;
                }
                e[c] = e[c] * t.trace_keep + xi[o] * x;
                d[c] = (d[c] * t.drift_keep + step * e[c]).clamp(-DRIFT_MAX, DRIFT_MAX);
            }
        }
    }
}

fn splitmix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// 個体 id が tick に試すゆらぎ（学ぶ出力ごと。平均 0・標準偏差 scale のおよそ正規分布）。
/// 一様乱数 4 個の和（平均 2、分散 1/3）を標準化する。三角関数や対数を使わないので、どの環境でも同じ値になる
pub fn noise(seed: u64, id: u32, tick: u64, scale: f32) -> [f32; N_LEARNED] {
    let base = splitmix64(seed ^ splitmix64(((id as u64) << 32) ^ tick.wrapping_mul(0x2545_f491_4f6c_dd1d)));
    std::array::from_fn(|o| {
        let h = splitmix64(base.wrapping_add(o as u64));
        let sum: f32 = (0..4).map(|k| ((h >> (16 * k)) & 0xffff) as f32 * (1.0 / 65_536.0)).sum();
        (sum - 2.0) * 3.0f32.sqrt() * scale
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::genome::{RW_ATE, RW_HURT};

    fn traits() -> LearnTraits {
        LearnTraits { rate: 0.1, noise: 0.5, trace_keep: 0.9, drift_keep: 1.0, reward_weight: [1.0, -1.0, 0.0, 0.0] }
    }

    #[test]
    fn ゆらぎは同じ引数なら同じで平均0標準偏差はscale() {
        assert_eq!(noise(1, 5, 100, 0.5), noise(1, 5, 100, 0.5));
        assert_ne!(noise(1, 5, 100, 0.5), noise(1, 5, 101, 0.5));
        assert_ne!(noise(1, 5, 100, 0.5), noise(1, 6, 100, 0.5));
        assert_ne!(noise(1, 5, 100, 0.5), noise(2, 5, 100, 0.5));
        let (mut s, mut s2, mut n) = (0.0f64, 0.0f64, 0.0f64);
        for id in 0..200 {
            for tick in 0..50 {
                for v in noise(3, id, tick, 0.5) {
                    s += v as f64;
                    s2 += (v * v) as f64;
                    n += 1.0;
                }
            }
        }
        let (mean, sd) = (s / n, (s2 / n - (s / n).powi(2)).sqrt());
        assert!(mean.abs() < 0.01, "{mean}");
        assert!((sd - 0.5).abs() < 0.01, "{sd}");
    }

    #[test]
    fn 報酬の前に足したゆらぎの向きへずれが動く() {
        let t = traits();
        let mut l = Learn::default();
        let mut hidden = [0.0; N_HIDDEN];
        hidden[3] = 0.5;
        let mut xi = [0.0; N_LEARNED];
        xi[0] = 1.0;
        xi[1] = -1.0;
        l.reward[RW_ATE] = 1.0;
        l.update(&t, &hidden, &xi);
        // 報酬 1、基準値 0 → 進んだ量 0.1。トレースは ξ × x
        assert!((l.drift[0][3] - 0.1 * 0.5).abs() < 1e-6);
        assert!((l.drift[0][N_HIDDEN] - 0.1).abs() < 1e-6, "バイアスの列");
        assert!((l.drift[1][N_HIDDEN] + 0.1).abs() < 1e-6, "負のゆらぎで報酬なら下がる");
        assert_eq!(l.drift[2], [0.0; LEARN_COLS], "ゆらぎのない出力は動かない");
        assert_eq!(l.drift[0][0], 0.0, "使っていない中間ニューロンの列は動かない");
        assert_eq!(l.reward, [0.0; N_REWARDS], "報酬は使ったら 0 に戻す");
        assert!((l.baseline - 1.0 / BASELINE_TICKS).abs() < 1e-6);
        // 学んだずれは出力に足される
        let off = l.offsets(&hidden);
        assert!((off[0] - (0.1 + 0.05 * 0.5)).abs() < 1e-6);
    }

    #[test]
    fn けがは罰になり報酬がなければトレースが減るだけ() {
        let t = traits();
        let mut l = Learn::default();
        let hidden = [0.0; N_HIDDEN];
        let mut xi = [0.0; N_LEARNED];
        xi[2] = 1.0;
        l.reward[RW_HURT] = 0.5;
        l.update(&t, &hidden, &xi);
        assert!((l.drift[2][N_HIDDEN] + 0.1 * 0.5).abs() < 1e-6, "けがの前のゆらぎの向きは下がる");
        let before = l.drift[2][N_HIDDEN];
        // 基準値が負に寄ったので、報酬 0 の tick は少しだけ良いことになる
        l.update(&t, &hidden, &[0.0; N_LEARNED]);
        assert!(l.drift[2][N_HIDDEN] > before);
        assert!((l.trace[2][N_HIDDEN] - 0.9).abs() < 1e-6, "トレースは残る割合で減る");
    }

    #[test]
    fn ずれは上限で止まる() {
        let mut t = traits();
        t.rate = 1.0;
        let mut l = Learn::default();
        let mut xi = [0.0; N_LEARNED];
        xi[0] = 2.0;
        for _ in 0..100 {
            l.reward[RW_ATE] = 10.0;
            l.update(&t, &[0.0; N_HIDDEN], &xi);
        }
        assert_eq!(l.drift[0][N_HIDDEN], DRIFT_MAX);
    }
}
