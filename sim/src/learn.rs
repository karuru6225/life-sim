//! 一生のあいだの学習（ノードの摂動による強化学習。REINFORCE の一種）。
//!
//! 判断の段で、学ぶ出力（genome::LEARNED）にゆらぎ ξ を足して試し、そのゆらぎと報酬の相関で、
//! 出力のバイアスに足す「学んだずれ」D を動かす。
//!
//! ```text
//! e[o] ← e[o] × トレースの残る割合 ＋ ξ[o]
//! D[o] ← D[o] × ずれの残る割合 ＋ 学習の速さ × (r − r̄) × e[o]
//! r̄ ← r̄ ＋ (r − r̄) / BASELINE_TICKS
//! ```
//!
//! ゆらぎは一定の期間（learn_hold tick）同じ値を保つ。「しばらくこの癖で動いてみる」形にして、
//! 行動の結果が数十 tick 遅れて報酬になっても、どの試しの結果かがトレースに残るようにする。
//! 学ぶのはバイアスだけ（出力ごとに 1 個）。動かす量を少なくして、一生分の報酬で相関を見分けられるようにする。
//!
//! ゆらぎは (世界のシード, 個体の id, 期間の番号, 出力の番号) のハッシュから作るので、共有の乱数を引かず、
//! 並列でも順番でも同じ結果になる。各個体は自分の値だけを書き換える

use crate::genome::{LearnTraits, N_LEARNED, N_REWARDS};

/// 学んだずれの上限（暴走の歯止め）
pub const DRIFT_MAX: f32 = 4.0;
/// 報酬の基準値（指数移動平均）の時定数（tick）
pub const BASELINE_TICKS: f32 = 200.0;

/// 個体ごとの学習の状態
#[derive(Clone, Copy, Debug, Default)]
pub struct Learn {
    /// 学んだずれ D（学ぶ出力ごとに、バイアスに足す量）
    pub drift: [f32; N_LEARNED],
    /// 適格度のトレース e
    pub trace: [f32; N_LEARNED],
    /// 報酬の基準値 r̄
    pub baseline: f32,
    /// 前の学習の段から受け取った報酬（genome::RW_* ごと。繁殖に必要な量で割ってそろえた量。学習の段で 0 に戻す）
    pub reward: [f32; N_REWARDS],
}

impl Learn {
    /// 学んだずれが、学ぶ出力それぞれに足す量
    pub fn offsets(&self) -> [f32; N_LEARNED] {
        self.drift
    }

    /// 学んだずれの大きさ（絶対値の最大）。観察用
    pub fn drift_max(&self) -> f32 {
        self.drift.iter().fold(0.0f32, |m, &d| m.max(d.abs()))
    }

    /// 1 tick 分学ぶ。xi は、この tick の判断の段で足したゆらぎ。受け取った報酬は 0 に戻す
    pub fn update(&mut self, t: &LearnTraits, xi: &[f32; N_LEARNED]) {
        let r: f32 = (0..N_REWARDS).map(|k| t.reward_weight[k] * self.reward[k]).sum();
        self.reward = [0.0; N_REWARDS];
        let advantage = r - self.baseline;
        self.baseline += advantage / BASELINE_TICKS;
        let step = t.rate * advantage;
        for o in 0..N_LEARNED {
            self.trace[o] = self.trace[o] * t.trace_keep + xi[o];
            self.drift[o] = (self.drift[o] * t.drift_keep + step * self.trace[o]).clamp(-DRIFT_MAX, DRIFT_MAX);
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
/// hold tick ごとに引き直す。引き直す時刻は id でずらし、全員が同時に変えないようにする。
/// 一様乱数 4 個の和（平均 2、分散 1/3）を標準化する。三角関数や対数を使わないので、どの環境でも同じ値になる
pub fn noise(seed: u64, id: u32, tick: u64, hold: u64, scale: f32) -> [f32; N_LEARNED] {
    let epoch = (tick + id as u64) / hold.max(1);
    let base = splitmix64(seed ^ splitmix64(((id as u64) << 32) ^ epoch.wrapping_mul(0x2545_f491_4f6c_dd1d)));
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
        assert_eq!(noise(1, 5, 100, 1, 0.5), noise(1, 5, 100, 1, 0.5));
        assert_ne!(noise(1, 5, 100, 1, 0.5), noise(1, 5, 101, 1, 0.5));
        assert_ne!(noise(1, 5, 100, 1, 0.5), noise(1, 6, 100, 1, 0.5));
        assert_ne!(noise(1, 5, 100, 1, 0.5), noise(2, 5, 100, 1, 0.5));
        let (mut s, mut s2, mut n) = (0.0f64, 0.0f64, 0.0f64);
        for id in 0..200 {
            for tick in 0..50 {
                for v in noise(3, id, tick, 1, 0.5) {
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
    fn ゆらぎは期間のあいだ同じ値を保つ() {
        // id 0 なら tick 0〜49 が同じ期間
        let first = noise(1, 0, 0, 50, 0.5);
        assert!((1..50).all(|t| noise(1, 0, t, 50, 0.5) == first));
        assert_ne!(noise(1, 0, 50, 50, 0.5), first);
        // id で引き直す時刻がずれる
        assert_ne!(noise(1, 10, 39, 50, 0.5), noise(1, 10, 40, 50, 0.5));
    }

    #[test]
    fn 報酬の前に足したゆらぎの向きへずれが動く() {
        let t = traits();
        let mut l = Learn::default();
        let mut xi = [0.0; N_LEARNED];
        xi[0] = 1.0;
        xi[1] = -1.0;
        l.reward[RW_ATE] = 1.0;
        l.update(&t, &xi);
        // 報酬 1、基準値 0 → 進んだ量 0.1。トレースは ξ
        assert!((l.drift[0] - 0.1).abs() < 1e-6);
        assert!((l.drift[1] + 0.1).abs() < 1e-6, "負のゆらぎで報酬なら下がる");
        assert_eq!(l.drift[2], 0.0, "ゆらぎのない出力は動かない");
        assert_eq!(l.reward, [0.0; N_REWARDS], "報酬は使ったら 0 に戻す");
        assert!((l.baseline - 1.0 / BASELINE_TICKS).abs() < 1e-6);
        assert_eq!(l.offsets()[0], l.drift[0], "学んだずれは出力に足される");
    }

    #[test]
    fn けがは罰になり報酬がなければトレースが減るだけ() {
        let t = traits();
        let mut l = Learn::default();
        let mut xi = [0.0; N_LEARNED];
        xi[2] = 1.0;
        l.reward[RW_HURT] = 0.5;
        l.update(&t, &xi);
        assert!((l.drift[2] + 0.1 * 0.5).abs() < 1e-6, "けがの前のゆらぎの向きは下がる");
        let before = l.drift[2];
        // 基準値が負に寄ったので、報酬 0 の tick は少しだけ良いことになる
        l.update(&t, &[0.0; N_LEARNED]);
        assert!(l.drift[2] > before);
        assert!((l.trace[2] - 0.9).abs() < 1e-6, "トレースは残る割合で減る");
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
            l.update(&t, &xi);
        }
        assert_eq!(l.drift[0], DRIFT_MAX);
    }
}
