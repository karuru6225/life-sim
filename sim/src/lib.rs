//! JS との境界。ここにある `extern "C"` 関数が WASM の export になる。
//!
//! 境界を越えるのは数値とメモリ上のアドレスだけ。
//! 文字列（パラメータ名）は、JS が scratch_ptr() の指す領域に UTF-8 で書き込んでから渡す。
//! JS は render_buffer_ptr() などが返すアドレスから、WASM のメモリを TypedArray として直接読む。

pub mod genome;
pub mod learn;
mod grid;
pub mod params;
pub mod plants;
pub mod rng;
pub mod terrain;
pub mod world;

use params::Params;
use std::cell::RefCell;
use world::history::KIND_LEN;
use world::{CARNIVORE, HERBIVORE, LINEAGE_STATS, RENDER_STRIDE, SIZE_HIST_BINS, World};

/// inspect() が書き込む配列の要素数。各要素の意味は inspect() のコメントを参照
const INSPECT_LEN: usize = 72;
/// summary() が書き込む配列の要素数。各要素の意味は summary() のコメントを参照
const SUMMARY_LEN: usize = 31;
/// history_export() が書き込む記録 1 つの要素数: tick, 区間の長さ, 草食の値, 肉食の値
const HISTORY_RECORD_LEN: usize = 2 + KIND_LEN * 2;

thread_local! {
    static WORLD: RefCell<Option<World>> = const { RefCell::new(None) };
    /// 次の init() で使うパラメータ。init() 前に設定できるよう、世界とは別に持つ
    static PARAMS: RefCell<Params> = RefCell::new(Params::default());
    /// JS から文字列を受け取るための作業領域
    static SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// 選択中の個体の情報。id が f32 の精度を超えうるので f64 で持つ
    static INSPECT: RefCell<[f64; INSPECT_LEN]> = const { RefCell::new([0.0; INSPECT_LEN]) };
    static SUMMARY: RefCell<[f64; SUMMARY_LEN]> = const { RefCell::new([0.0; SUMMARY_LEN]) };
    /// 長期の統計の記録を JS に渡すための作業領域
    static HISTORY: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
    /// 系統の統計（選んだ系統と種類全体の 2 組）
    static LINEAGE: RefCell<[f64; LINEAGE_STATS * 2]> = const { RefCell::new([0.0; LINEAGE_STATS * 2]) };
    /// 選択中の個体の脳の入力と出力を JS に渡すための作業領域
    static BRAIN: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    /// 選択中の個体の脳の重みを JS に渡すための作業領域
    static BRAIN_NET: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    /// 保存した世界のバイト列（save_world で作り、読み込みでは JS がここに書き込む）
    static SAVE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// 読み込みに失敗したときの理由
    static LOAD_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
    /// 地形を JS に渡すための作業領域
    static TERRAIN: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

fn with_world<R>(f: impl FnOnce(&mut World) -> R) -> R {
    WORLD.with(|w| f(w.borrow_mut().as_mut().expect("init() が呼ばれていない")))
}

/// len バイト書き込める作業領域のアドレスを返す
#[unsafe(no_mangle)]
pub extern "C" fn scratch_ptr(len: u32) -> *mut u8 {
    SCRATCH.with(|s| {
        let mut s = s.borrow_mut();
        s.resize(len as usize, 0);
        s.as_mut_ptr()
    })
}

/// 作業領域の先頭 name_len バイトを名前として、パラメータを設定する。
/// 知らない名前なら 0 を返す。世界があれば即座に反映する（世界の大きさなどはリセットまで効かない）
#[unsafe(no_mangle)]
pub extern "C" fn set_param(name_len: u32, value: f32) -> u32 {
    let name = SCRATCH.with(|s| String::from_utf8_lossy(&s.borrow()[..name_len as usize]).into_owned());
    let ok = PARAMS.with(|p| p.borrow_mut().set(&name, value));
    if ok {
        WORLD.with(|w| {
            if let Some(world) = w.borrow_mut().as_mut() {
                world.params.set(&name, value);
            }
        });
    }
    ok as u32
}

/// 現在のパラメータで世界を作り直す
#[unsafe(no_mangle)]
pub extern "C" fn init(seed: u32) {
    let params = PARAMS.with(|p| p.borrow().clone());
    let world = World::new(seed as u64, params);
    WORLD.with(|w| *w.borrow_mut() = Some(world));
}

/// 世界の状態をすべてバイト列にし、その先頭アドレスを返す（長さは save_len()）
#[unsafe(no_mangle)]
pub extern "C" fn save_world() -> *const u8 {
    let data = with_world(|w| w.save());
    SAVE.with(|buf| {
        *buf.borrow_mut() = data;
        buf.borrow().as_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn save_len() -> u32 {
    SAVE.with(|buf| buf.borrow().len() as u32)
}

/// 保存形式の番号（JS がファイルの見出しに書く）
#[unsafe(no_mangle)]
pub extern "C" fn save_format_version() -> u32 {
    world::SAVE_FORMAT_VERSION
}

/// 読み込むバイト列を書き込む場所を len バイト用意し、その先頭アドレスを返す
#[unsafe(no_mangle)]
pub extern "C" fn load_buffer(len: u32) -> *mut u8 {
    SAVE.with(|buf| {
        let mut b = buf.borrow_mut();
        b.clear();
        b.resize(len as usize, 0);
        b.as_mut_ptr()
    })
}

/// load_buffer に書き込んだバイト列から世界を作り直す。成功なら 1、失敗なら 0（理由は load_error_ptr / load_error_len）。
/// 成功したときは、読み込んだパラメータを次の init() でも使う
#[unsafe(no_mangle)]
pub extern "C" fn load_world() -> u32 {
    let result = SAVE.with(|buf| World::load(&buf.borrow()));
    match result {
        Ok((world, unknown)) => {
            PARAMS.with(|p| *p.borrow_mut() = world.params.clone());
            WORLD.with(|w| *w.borrow_mut() = Some(world));
            LOAD_ERROR.with(|e| {
                *e.borrow_mut() = if unknown.is_empty() { String::new() } else { format!("知らないパラメータを無視した: {}", unknown.join(", ")) }
            });
            SAVE.with(|buf| *buf.borrow_mut() = Vec::new());
            1
        }
        Err(message) => {
            LOAD_ERROR.with(|e| *e.borrow_mut() = message);
            0
        }
    }
}

/// 読み込みの失敗の理由（成功したときは、無視したパラメータなどの注意）の UTF-8 文字列
#[unsafe(no_mangle)]
pub extern "C" fn load_error_ptr() -> *const u8 {
    LOAD_ERROR.with(|e| e.borrow().as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn load_error_len() -> u32 {
    LOAD_ERROR.with(|e| e.borrow().len() as u32)
}

/// 今の世界のパラメータの値を名前で読む（読み込んだ世界の設定を画面に反映するため）。知らない名前なら NaN
#[unsafe(no_mangle)]
pub extern "C" fn get_param(len: u32) -> f32 {
    let name = SCRATCH.with(|s| String::from_utf8_lossy(&s.borrow()[..len as usize]).into_owned());
    with_world(|w| w.params.entries().into_iter().find(|(n, _)| *n == name).map(|(_, v)| v).unwrap_or(f32::NAN))
}

/// ticks 回だけ進める
#[unsafe(no_mangle)]
pub extern "C" fn step(ticks: u32) {
    with_world(|w| {
        for _ in 0..ticks {
            w.step();
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn agent_count() -> u32 {
    with_world(|w| w.count() as u32)
}

#[unsafe(no_mangle)]
pub extern "C" fn current_tick() -> f64 {
    with_world(|w| w.tick as f64)
}

/// 描画用バッファを最新にして、その先頭アドレスを返す。
/// 中身は [x, y, 種類, 大きさ, 標識色, 向き] × agent_count() の f32 配列。
/// 次に step() か init() を呼ぶと中身もアドレスも変わりうるので、すぐにコピーすること。
#[unsafe(no_mangle)]
pub extern "C" fn render_buffer_ptr() -> *const f32 {
    with_world(|w| {
        w.fill_render();
        w.render.as_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn render_stride() -> u32 {
    RENDER_STRIDE as u32
}

/// (x, y) から radius 以内で最も近い個体を選択し、その id を返す。いなければ 0 を返し、選択は解除される
#[unsafe(no_mangle)]
pub extern "C" fn select_at(x: f32, y: f32, radius: f32) -> f64 {
    with_world(|w| {
        let id = w.id_near(x, y, radius);
        w.select(id);
        id as f64
    })
}

/// (x, y) から radius 以内で最も近い、種類 kind の個体を選択し、その id を返す。
/// 同じ種類がいなければ種類を問わず最寄りを選ぶ。それもいなければ 0 を返し、選択は解除される
#[unsafe(no_mangle)]
pub extern "C" fn select_near_kind(x: f32, y: f32, radius: f32, kind: u32) -> f64 {
    with_world(|w| {
        let mut id = w.id_near_kind(x, y, radius, Some(kind as u8));
        if id == 0 {
            id = w.id_near(x, y, radius);
        }
        w.select(id);
        id as f64
    })
}

/// id の個体を選択する。生きていれば id を、いなければ 0 を返す（そのときは選択を解除する）
#[unsafe(no_mangle)]
pub extern "C" fn select_id(id: f64) -> f64 {
    with_world(|w| {
        let id = id as u32;
        let found = if w.index_of(id).is_some() { id } else { 0 };
        w.select(found);
        found as f64
    })
}

/// 系統（種類 kind のうち、標識色が hue_from から幅 hue_width の個体）の中からランダムに 1 体を選択し、その id を返す。
/// いなければ 0 を返し、選択は解除される。nonce は呼ぶたびに変える値
#[unsafe(no_mangle)]
pub extern "C" fn select_random_in_lineage(kind: u32, hue_from: f32, hue_width: f32, nonce: f64) -> f64 {
    with_world(|w| {
        let id = w.random_in_lineage(kind as u8, hue_from, hue_width, nonce as u64);
        w.select(id);
        id as f64
    })
}

/// 観察のための操作: 種類 kind でいま最も栄えている系統の遺伝子を持つ大人を、(x, y) から radius 以内の陸に n 体加える
/// （World::spawn_lineage_at）。加えた系統の中心の標識色（0〜1）を返す。系統がいないか (x, y) が水なら -1。nonce は呼ぶたびに変える値
#[unsafe(no_mangle)]
pub extern "C" fn spawn_lineage(kind: u32, x: f32, y: f32, n: u32, radius: f32, nonce: f64) -> f64 {
    with_world(|w| w.spawn_lineage_at(kind as u8, x, y, n as usize, radius, nonce as u64).map_or(-1.0, |h| h as f64))
}

/// 選択中の個体の脳の入力・出力・中間ニューロンの出力（f32 × (brain_inputs() + brain_outputs() + brain_hidden())）の先頭アドレス。
/// 直前の tick の値。中間ニューロンは、直前の tick の入力で脳を計算し直して求める（使っていないものと、個体が死んでいるときは 0）
#[unsafe(no_mangle)]
pub extern "C" fn brain_ptr() -> *const f32 {
    BRAIN.with(|buf| {
        let mut out = buf.borrow_mut();
        with_world(|w| {
            let (n_in, n_out) = (genome::N_IN, genome::N_OUT);
            out.clear();
            out.resize(n_in + n_out + genome::N_HIDDEN, 0.0);
            let n = w.watch.input.len().min(n_in);
            out[..n].copy_from_slice(&w.watch.input[..n]);
            out[n_in..n_in + n_out].copy_from_slice(&w.watch.output);
            if let (Some(i), Ok(input)) = (w.index_of(w.watch.id), <[f32; genome::N_IN]>::try_from(&w.watch.input[..])) {
                out[n_in + n_out..].copy_from_slice(&genome::hidden_values(w.genome(i), &input));
            }
        });
        out.as_ptr()
    })
}

/// 中間ニューロンの数（1 層目 + 2 層目）
#[unsafe(no_mangle)]
pub extern "C" fn brain_hidden() -> u32 {
    genome::N_HIDDEN as u32
}

/// 中間ニューロンの 1 層目の数
#[unsafe(no_mangle)]
pub extern "C" fn brain_h1() -> u32 {
    genome::H1 as u32
}

/// 選択中の個体の脳の重みを書き込み、その先頭アドレスを返す（f32 × brain_net_len()。個体がいなければ長さ 0）。
/// 並びは genome::brain_part()
#[unsafe(no_mangle)]
pub extern "C" fn brain_net_ptr() -> *const f32 {
    BRAIN_NET.with(|buf| {
        let mut out = buf.borrow_mut();
        out.clear();
        with_world(|w| {
            if let Some(i) = w.index_of(w.watch.id) {
                out.extend_from_slice(genome::brain_part(w.genome(i)));
            }
        });
        out.as_ptr()
    })
}

/// brain_net_ptr() が書き込んだ値の数
#[unsafe(no_mangle)]
pub extern "C" fn brain_net_len() -> u32 {
    BRAIN_NET.with(|buf| buf.borrow().len() as u32)
}

#[unsafe(no_mangle)]
pub extern "C" fn brain_inputs() -> u32 {
    genome::N_IN as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn brain_outputs() -> u32 {
    genome::N_OUT as u32
}

/// 選択中の個体の直近のエネルギー（古い順、f32 × energy_history_len()）の先頭アドレス
#[unsafe(no_mangle)]
pub extern "C" fn energy_history_ptr() -> *const f32 {
    with_world(|w| w.watch.energy_history.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn energy_history_len() -> u32 {
    with_world(|w| w.watch.energy_history.len() as u32)
}

/// 選択中の個体の、選択してからの位置（x, y の組を古い順、f32 × path_len()）の先頭アドレス
#[unsafe(no_mangle)]
pub extern "C" fn path_ptr() -> *const f32 {
    with_world(|w| w.watch.path.as_ptr())
}

/// path_ptr() の f32 の数（位置の数の 2 倍）
#[unsafe(no_mangle)]
pub extern "C" fn path_len() -> u32 {
    with_world(|w| w.watch.path.len() as u32)
}

/// 選択を解除する
#[unsafe(no_mangle)]
pub extern "C" fn deselect() {
    with_world(|w| w.select(0))
}

/// 選択中の個体の情報を書き込み、その先頭アドレスを返す（f64 × INSPECT_LEN）。
///  0: 状態（0 = 選択なし、1 = 生存、2 = 死亡）
///  1: id            2: 種類            3: x              4: y
///  5: エネルギー     6: 繁殖に必要なエネルギー
///  7: 年齢           8: 寿命            9: 行動（world::state）
/// 10: 直前の速度    11: 直前の消費エネルギー
/// 12: 子の数        13: 世代
/// 14: 死因（world::death）  15: 死んだ tick
/// 16: 視野の半径    17: 大きさ        18: 最高速度       19: 子への投資    20: 標識色（0〜1）
/// 21: 直前に曲がった角度（ラジアン、正で右）  22: 直前の速さ（最高速度に対する割合）
/// 23: 繁殖の出力（正なら繁殖したい）          24: 食べるの出力（正なら食べたい）
/// 25: 隠れ具合（足元の草で、相手の視野が何割縮むか。繁殖シグナルで目立つ分を引く）
/// 26: 蓄えられるエネルギーの上限
/// 27: 繁殖相手が近くにいるか（1 = いる。無性生殖の設定なら常に 1）
/// 29: 繁殖相手との相性（繁殖が成功する確率。相手がいなければ負）
/// 30〜34: 欲求ごとの優先度（0〜1）[食べる, 繁殖, 逃げる, 仲間, 自由]
/// 35: 警戒の度合い（0〜1、草食のみ）
/// 36: 生まれた場所の植生（肥沃度）  37: 今いる場所の草の食べやすさ（0〜1、植生の違いによる）
/// 38: 今いる場所の平均気温  39: 好みの気温
/// 40: 繁殖シグナルの強さ（0〜1）  41: 体の調子（飢えと老いで最高速度に掛かる倍率）
/// 42: 視野角（ラジアン）  43: 次に繁殖できるまでの残り tick 数
/// 44〜48: 生涯の記録 [食べて身についたエネルギー, 仕留めた数, 動いた距離, 交配の回数, 相性で失敗した回数]
/// 49, 50: 親の id（繁殖を決めた側, 相手。初期個体と無性生殖の相手は 0）  51: 生きている子の数
/// 52, 53: 好みの獲物の大きさの比の下限と上限（肉食のみ使う）  54: 襲いかかった回数
/// 55, 56: 使っている中間ニューロンの数（1 層目, 2 層目）  57: 追い払う欲求の優先度（0〜1）
/// 58: 仲間（同じ種類）を最後に見てからの tick 数  59: 一度に産む数の平均（端数は確率）
/// 28: 成長度（1 で成熟）。17 の大きさは遺伝子が決める大人の大きさで、いまの大きさは 17 × 28
/// 死亡時は 0, 1, 14, 15 だけが有効で、他は前回の値のまま残る
#[unsafe(no_mangle)]
pub extern "C" fn inspect() -> *const f64 {
    INSPECT.with(|buf| {
        let mut out = buf.borrow_mut();
        with_world(|w| {
            let watch = &w.watch;
            if watch.id == 0 {
                out[0] = 0.0;
                return;
            }
            out[1] = watch.id as f64;
            if let Some((cause, tick)) = watch.death {
                out[0] = 2.0;
                out[14] = cause as f64;
                out[15] = tick as f64;
                return;
            }
            let Some(i) = w.index_of(watch.id) else {
                out[0] = 0.0;
                return;
            };
            let p = &w.params;
            out[0] = 1.0;
            out[2] = w.kind[i] as f64;
            out[3] = w.xs[i] as f64;
            out[4] = w.ys[i] as f64;
            out[5] = w.energy[i] as f64;
            let t = w.traits[i];
            out[6] = w.repro_threshold(i) as f64;
            out[7] = w.age[i] as f64;
            out[8] = w.lifespan(i) as f64;
            out[9] = w.state[i] as f64;
            out[10] = watch.speed as f64;
            out[11] = watch.cost as f64;
            out[12] = w.children[i] as f64;
            out[13] = w.generation[i] as f64;
            out[16] = t.vision as f64;
            out[17] = t.adult_size as f64;
            out[18] = t.max_speed as f64;
            out[19] = t.invest as f64;
            out[20] = t.hue as f64;
            out[21] = watch.turn as f64;
            out[22] = watch.throttle as f64;
            out[23] = watch.output[genome::OUT_REPRODUCE] as f64;
            out[24] = watch.output[genome::OUT_EAT] as f64;
            // build_grid と同じ計算（小さいほど隠れやすい）
            out[25] = (p.cover_strength * w.cover[i] * (1.0 - p.signal_exposure * w.signal[i]) / t.size.max(0.05).sqrt()).min(0.95) as f64;
            out[26] = w.energy_cap(i) as f64;
            out[27] = if watch.mate_nearby { 1.0 } else { 0.0 };
            out[28] = w.growth[i] as f64;
            out[29] = watch.mate_compat as f64;
            // 30〜34 は [食べる, 繁殖, 逃げる, 仲間, 自由]、追い払うは 57（後から足したため）
            for k in 0..4 {
                out[30 + k] = watch.priorities[k] as f64;
            }
            out[34] = watch.priorities[5] as f64;
            out[57] = watch.priorities[4] as f64;
            out[58] = w.alone[i] as f64;
            out[59] = t.litter as f64;
            out[60] = t.memory as f64;
            out[61] = w.recalled_value(i) as f64;
            out[62] = {
                // 覚えている場所までの距離（覚えていなければ −1）
                let m = w.memory[i];
                if m.value > 0.0 {
                    let dx = world::torus_delta(m.x - w.xs[i], w.width);
                    let dy = world::torus_delta(m.y - w.ys[i], w.height);
                    (dx * dx + dy * dy).sqrt() as f64
                } else {
                    -1.0
                }
            };
            // 今いるマスの巣の出来の良さと、覚えている巣までの距離（覚えていなければ −1）
            out[63] = w.nest[w.plants.cell_index(w.xs[i], w.ys[i])] as f64;
            out[64] = {
                let home = w.home[i];
                if home == world::NO_HOME {
                    -1.0
                } else {
                    let cs = w.plants.cell_size;
                    let (hc, hr) = (home as usize % w.plants.cols, home as usize / w.plants.cols);
                    let dx = world::torus_delta((hc as f32 + 0.5) * cs - w.xs[i], w.width);
                    let dy = world::torus_delta((hr as f32 + 0.5) * cs - w.ys[i], w.height);
                    (dx * dx + dy * dy).sqrt() as f64
                }
            };
            out[35] = w.vigilance[i] as f64;
            out[65] = w.stamina[i] as f64;
            // 一生のあいだの学習: 速さ、報酬の重み 4 つ、学んだずれの大きさ
            out[66] = t.learn.rate as f64;
            for k in 0..genome::N_REWARDS {
                out[67 + k] = t.learn.reward_weight[k] as f64;
            }
            out[71] = w.learn[i].drift_max() as f64;
            out[36] = w.natal[i] as f64;
            out[37] = w.habitat_fit(i, w.terrain.soil_at(w.xs[i], w.ys[i])) as f64;
            out[38] = w.terrain.temperature_at(w.xs[i], w.ys[i]) as f64;
            out[39] = t.temp_pref as f64;
            out[40] = watch.signal as f64;
            out[41] = watch.vigor as f64;
            out[42] = t.fov as f64;
            out[43] = w.rest[i] as f64;
            let life = w.life[i];
            out[44] = life.eaten as f64;
            out[45] = life.kills as f64;
            out[46] = life.distance as f64;
            out[47] = life.matings as f64;
            out[48] = life.failed as f64;
            out[49] = w.parents[i][0] as f64;
            out[50] = w.parents[i][1] as f64;
            out[51] = w.living_children(w.id[i]) as f64;
            out[52] = t.prey_min as f64;
            out[53] = t.prey_max as f64;
            out[54] = life.hunts as f64;
            out[55] = t.brain.0 as f64;
            out[56] = t.brain.1 as f64;
        });
        out.as_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn inspect_len() -> u32 {
    INSPECT_LEN as u32
}

/// 世界全体の集計を書き込み、その先頭アドレスを返す（f64 × SUMMARY_LEN）。
///  0: 植物量の合計
///  1〜6: 草食の [個体数, 平均の大きさ, 平均の最高速度, 平均の視野, 平均の子への投資, 平均の世代]
///  7〜12: 肉食の同じもの
/// 13〜17: 草食の群れの度合い（World::herd_stats の 5 つ）
/// 18〜22: 肉食の同じもの
/// 23, 24: これまでの交配の回数と、相性で失敗した回数
/// 25: 季節（−1〜1、日射が最も多い時期に 1）  26: 1 年のうちの位置（0〜1、0.25 で日射が最も多い）
/// 27, 28: 草食・肉食の繁殖シグナルの平均
/// 29, 30: これまでに肉食が襲いかかった回数と、仕留めた回数
#[unsafe(no_mangle)]
pub extern "C" fn summary() -> *const f64 {
    SUMMARY.with(|buf| {
        let mut out = buf.borrow_mut();
        with_world(|w| {
            out[0] = w.plants.total();
            out[1..7].copy_from_slice(&w.trait_means(HERBIVORE));
            out[7..13].copy_from_slice(&w.trait_means(CARNIVORE));
            out[13..18].copy_from_slice(&w.herd_stats(HERBIVORE));
            out[18..23].copy_from_slice(&w.herd_stats(CARNIVORE));
            out[23] = w.matings as f64;
            out[24] = w.failed_matings as f64;
            out[25] = w.season() as f64;
            out[26] = w.season_phase() as f64;
            out[27] = w.mean_signal(HERBIVORE);
            out[28] = w.mean_signal(CARNIVORE);
            out[29] = w.census.hunts as f64;
            out[30] = w.census.kills as f64;
        });
        out.as_ptr()
    })
}

/// 長期の統計の記録の数（まとめ途中のものを含む）
#[unsafe(no_mangle)]
pub extern "C" fn history_count() -> u32 {
    with_world(|w| w.history.len() as u32)
}

/// 記録を並べ直した（隣どうしをまとめた）回数。変わったら JS は全部を取り直す
#[unsafe(no_mangle)]
pub extern "C" fn history_version() -> u32 {
    with_world(|w| w.history.version)
}

/// 最後に標本を取った tick。変わったら新しい記録がある（数が同じでも、まとめ途中の記録が変わっている）
#[unsafe(no_mangle)]
pub extern "C" fn history_last_tick() -> f64 {
    with_world(|w| w.history.last_tick as f64)
}

/// 記録 1 つの要素数（history_export() の並び）
#[unsafe(no_mangle)]
pub extern "C" fn history_record_len() -> u32 {
    HISTORY_RECORD_LEN as u32
}

/// 大きさの分布の段階の数と、その範囲（下限, 上限。この間を対数で等間隔に分ける）。i = 0, 1, 2
#[unsafe(no_mangle)]
pub extern "C" fn history_size_bins(i: u32) -> f64 {
    match i {
        0 => SIZE_HIST_BINS as f64,
        1 => genome::SIZE_RANGE.0 as f64,
        _ => genome::SIZE_RANGE.1 as f64,
    }
}

/// from 番目から最後（まとめ途中のもの）までの記録を書き込み、その先頭アドレスを返す（f64 × 記録の数 × history_record_len()）。
/// 記録 1 つは [tick, 区間の長さ, 草食の値 × KIND_LEN, 肉食の値 × KIND_LEN]。値の並びは world::history::field
#[unsafe(no_mangle)]
pub extern "C" fn history_export(from: u32) -> *const f64 {
    HISTORY.with(|buf| {
        let mut out = buf.borrow_mut();
        out.clear();
        with_world(|w| {
            for i in from as usize..w.history.len() {
                let r = w.history.get(i).expect("記録の範囲内");
                out.push(r.tick as f64);
                out.push(r.span as f64);
                out.extend(r.values.iter().flatten().map(|&v| v as f64));
            }
        });
        out.as_ptr()
    })
}

/// 系統の統計を書き込み、その先頭アドレスを返す（f64 × lineage_len()）。
/// 前半が選んだ系統（種類 kind のうち、標識色が hue_from から幅 hue_width の個体）、後半が種類全体。並びは world::LINEAGE_STATS
#[unsafe(no_mangle)]
pub extern "C" fn lineage_stats(kind: u32, hue_from: f32, hue_width: f32) -> *const f64 {
    LINEAGE.with(|buf| {
        let mut out = buf.borrow_mut();
        with_world(|w| {
            out[..LINEAGE_STATS].copy_from_slice(&w.lineage_stats(kind as u8, hue_from, hue_width));
            out[LINEAGE_STATS..].copy_from_slice(&w.lineage_stats(kind as u8, 0.0, 1.0));
        });
        out.as_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn lineage_len() -> u32 {
    (LINEAGE_STATS * 2) as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn summary_len() -> u32 {
    SUMMARY_LEN as u32
}

/// 地形の配列（plant_cols() × plant_rows() の f32、行優先）を書き込み、その先頭アドレスを返す。
/// 水のマスは −1、陸のマスは肥沃度（0〜1）。地形は世界を作り直すまで変わらないので、作ったときに 1 度読めばよい
#[unsafe(no_mangle)]
pub extern "C" fn terrain_ptr() -> *const f32 {
    TERRAIN.with(|buf| {
        let mut out = buf.borrow_mut();
        with_world(|w| {
            out.clear();
            out.extend(w.terrain.water.iter().zip(&w.terrain.soil).map(|(&water, &f)| if water { -1.0 } else { f }));
        });
        out.as_ptr()
    })
}

/// 標高の配列（plant_cols() × plant_rows() の f32、行優先）の先頭アドレス。
/// 陸は 0（海面）〜1（最も高い所）、水は 0（水際）〜−1（最も深い所）。世界を作り直すまで変わらない
#[unsafe(no_mangle)]
pub extern "C" fn elevation_ptr() -> *const f32 {
    with_world(|w| w.terrain.elevation.as_ptr())
}

/// 林の度合いの配列（plant_cols() × plant_rows() の f32、行優先）の先頭アドレス。
/// 陸は 0（最も草原）〜1（最も林）、水は −1。世界を作り直すまで変わらない
#[unsafe(no_mangle)]
pub extern "C" fn wood_ptr() -> *const f32 {
    TERRAIN.with(|buf| {
        let mut out = buf.borrow_mut();
        with_world(|w| {
            out.clear();
            out.extend(w.terrain.water.iter().zip(&w.plants.wood).map(|(&water, &v)| if water { -1.0 } else { v }));
        });
        out.as_ptr()
    })
}

/// 平均気温の配列（plant_cols() × plant_rows() の f32、行優先、度）の先頭アドレス。世界を作り直すまで変わらない
#[unsafe(no_mangle)]
pub extern "C" fn temperature_ptr() -> *const f32 {
    with_world(|w| w.terrain.temperature.as_ptr())
}

/// 今の気温（季節の変化込み）の配列（plant_cols() × plant_rows() の f32、行優先、度）の先頭アドレス。30 tick ごとに変わる
#[unsafe(no_mangle)]
pub extern "C" fn temperature_now_ptr() -> *const f32 {
    with_world(|w| w.terrain.temp_now.as_ptr())
}

/// 今の植物の育ちやすさ（肥沃度、季節の変化込み、0〜1）の配列（plant_cols() × plant_rows() の f32）の先頭アドレス
#[unsafe(no_mangle)]
pub extern "C" fn fertility_now_ptr() -> *const f32 {
    with_world(|w| w.plants.fertility.as_ptr())
}

/// 死体の量の配列（plant_cols() × plant_rows() の f32、行優先）の先頭アドレス
#[unsafe(no_mangle)]
pub extern "C" fn carrion_ptr() -> *const f32 {
    with_world(|w| w.carrion.as_ptr())
}

/// 巣の出来の良さの配列（plant_cols() × plant_rows() の f32、行優先、0〜1）の先頭アドレス
#[unsafe(no_mangle)]
pub extern "C" fn nest_ptr() -> *const f32 {
    with_world(|w| w.nest.as_ptr())
}

/// 層 k（0: 地面の草、1: 茂み、2: 枝）の植物量の配列（plant_cols() × plant_rows() の f32、行優先）の先頭アドレス。
/// 範囲外の k は層の合計（plant_ptr と同じ）
#[unsafe(no_mangle)]
pub extern "C" fn plant_layer_ptr(k: u32) -> *const f32 {
    with_world(|w| match w.plants.layer.get(k as usize) {
        Some(layer) => layer.as_ptr(),
        None => w.plants.biomass.as_ptr(),
    })
}

/// 植物量の配列（plant_cols() × plant_rows() の f32、行優先）の先頭アドレス
#[unsafe(no_mangle)]
pub extern "C" fn plant_ptr() -> *const f32 {
    with_world(|w| w.plants.biomass.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn plant_cols() -> u32 {
    with_world(|w| w.plants.cols as u32)
}

#[unsafe(no_mangle)]
pub extern "C" fn plant_rows() -> u32 {
    with_world(|w| w.plants.rows as u32)
}
