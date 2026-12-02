//! 遺伝子と脳。
//!
//! 1 個体の遺伝子は f32 の並び（長さ GENOME_LEN）で、前半が体の形質、後半が脳の重み。
//! 全個体の遺伝子は 1 本の配列に GENOME_LEN ずつ詰めて持つ（SoA の一種）。
//!
//! 脳は 入力 N_IN → 中間 1 層目（最大 H1）→ 中間 2 層目（最大 H2）→ 出力 N_OUT のニューラルネット。
//! 出力は 1 層目と 2 層目の両方から受け取る（1 層目からの近道があるので、2 層目を使わなくても動く）。
//! 中間ニューロンはそれぞれ「使う／使わない」の遺伝子を持ち、使うニューロンの数だけ維持費がかかる。
//! 使わないニューロンは計算せず、重みも変異しない（使い始めたときに重み 0 から育つ）。
//! 活性化関数は softsign（x / (1 + |x|)）。tanh とほぼ同じ形で、指数関数を使わないので速い。

use crate::rng::Rng;

// ---- 体の形質（遺伝子の先頭） ----
pub const G_SIZE: usize = 0;
pub const G_SPEED: usize = 1;
pub const G_VISION: usize = 2;
pub const G_INVEST: usize = 3;
pub const G_HUE: usize = 4;
/// 好みの獲物の大きさ（獲物の大きさ ÷ 自分の大きさ）の下限と上限。肉食はこの範囲の獲物だけを狙う（草食は使わない）
pub const G_PREY_MIN: usize = 5;
pub const G_PREY_MAX: usize = 6;
/// 好みの気温（度）。今いる場所の気温との差に応じて、体温を保つ代謝が増える。
/// 0 や負にもなるので、他の形質のような「何倍」ではなく「± 何度」で変異させる
pub const G_TEMP_PREF: usize = 7;
/// 視野角（ラジアン）。正面を中心にこの角度の扇形の中だけが見える。2π なら全方位
pub const G_FOV: usize = 8;
/// 一度に産む子の数の平均（1〜6）。端数は確率で、1.3 なら 70% で 1 体、30% で 2 体。
/// 子に渡すエネルギーを等分するので、多く産むほど 1 体は小さい。
/// 四捨五入にすると、途中の値（1.1〜1.4 など）が何も変えず、選択が後押しできないので確率にしている
pub const G_LITTER: usize = 9;
/// 記憶の長さ（tick）。覚えた食べ物の場所の良さが、この時間で 1/e に薄れる。長いほど維持費がかかる
pub const G_MEMORY: usize = 10;
pub const N_TRAITS: usize = 11;

/// 形質が取りうる範囲（変異でこの外に出たら切り詰める）
/// 大きさは体重にあたる（代謝が 0.75 乗に比例するため）。ネズミ型からシカ型くらいまでの差（40 倍）を許す
pub const SIZE_RANGE: (f32, f32) = (0.1, 4.0);
pub const SPEED_RANGE: (f32, f32) = (0.2, 4.0);
pub const VISION_RANGE: (f32, f32) = (5.0, VISION_MAX);
pub const INVEST_RANGE: (f32, f32) = (0.1, 0.9);
pub const PREY_MIN_RANGE: (f32, f32) = (0.05, 2.0);
pub const PREY_MAX_RANGE: (f32, f32) = (0.2, 4.0);
pub const TEMP_PREF_RANGE: (f32, f32) = (-30.0, 50.0);
pub const FOV_RANGE: (f32, f32) = (0.5, std::f32::consts::TAU);
pub const LITTER_RANGE: (f32, f32) = (1.0, 6.0);
pub const MEMORY_RANGE: (f32, f32) = (20.0, 20_000.0);
/// 視野の上限。近傍探索のグリッドのセルはこれ以上の大きさにする
pub const VISION_MAX: f32 = 64.0;

// ---- 脳の入力 ----
// 方向は自分の向きを基準にした単位ベクトルの (前方成分, 右方成分)。
// *_NEAR は、相手が見えていれば 0.5〜1（近いほど大きい）、見えていなければ 0。
// 何も見えていないときは方向も 0。
pub const IN_ENERGY: usize = 0;
pub const IN_PLANT_HERE: usize = 1;
pub const IN_GRAD_FWD: usize = 2;
pub const IN_GRAD_RIGHT: usize = 3;
pub const IN_PRED_FWD: usize = 4;
pub const IN_PRED_RIGHT: usize = 5;
pub const IN_PRED_NEAR: usize = 6;
pub const IN_PREY_FWD: usize = 7;
pub const IN_PREY_RIGHT: usize = 8;
pub const IN_PREY_NEAR: usize = 9;
pub const IN_KIN_FWD: usize = 10;
pub const IN_KIN_RIGHT: usize = 11;
pub const IN_KIN_NEAR: usize = 12;
// 群れの知覚（見えている仲間全体の集計）
/// 見えている仲間の数（softsign(数 / 4) で 0〜1 に縮める）
pub const IN_KIN_COUNT: usize = 13;
/// 見えている仲間の平均の向き（自分基準の前方・右方成分。向きがそろっているほど長い）
pub const IN_KIN_HEAD_FWD: usize = 14;
pub const IN_KIN_HEAD_RIGHT: usize = 15;
/// 見えている仲間のうち、興奮している（草食は天敵が、肉食は獲物が見えている）割合
pub const IN_KIN_ALERT: usize = 16;
// 系統の見分け（標識色が自分と近い仲間 ＝ 血縁の近い仲間）
/// 標識色が近い仲間のうち最寄りの方向（自分基準の前方・右方成分）
pub const IN_SIM_FWD: usize = 17;
pub const IN_SIM_RIGHT: usize = 18;
/// 見えている仲間のうち、標識色が近い個体の割合
pub const IN_SIM_RATIO: usize = 19;
/// 繁殖できる状態か（成熟していて、エネルギーが足りていれば 1）
pub const IN_READY: usize = 20;
/// 繁殖相手（成熟した仲間）が見えていれば 0.5〜1（近いほど大きい）、見えていなければ 0
pub const IN_MATE_NEAR: usize = 21;
/// 前方（WATER_LOOKAHEAD px 先）が水なら 1
pub const IN_WATER_AHEAD: usize = 22;
/// 最寄りの獲物の大きさ ÷ 自分の大きさ（見えていなければ 0）。大きすぎる獲物は反撃してくる
pub const IN_PREY_SIZE: usize = 23;
/// 最寄りの天敵の大きさ ÷ 自分の大きさ（見えていなければ 0）
pub const IN_PRED_SIZE: usize = 24;
/// 今いる場所の植生が、自分（草食）の食べられる植生にどれだけ合っているか（0〜1。肉食は常に 1）
pub const IN_HABITAT_FIT: usize = 25;
/// 今いる場所の気温 − 好みの気温（10 度を 1 とする）
pub const IN_TEMP_DIFF: usize = 26;
/// 季節（−1〜1。日射が最も多い時期に 1、最も少ない時期に −1。季節がない設定なら 0）
pub const IN_SEASON: usize = 27;
/// 見えている仲間が出している繁殖シグナルの平均（0〜1）
pub const IN_KIN_SIGNAL: usize = 28;
/// 同じ種類の繁殖シグナル（呼び声）が大きく聞こえる方向（自分基準の前方・右方成分）。視野の外まで届く
pub const IN_CALL_FWD: usize = 29;
pub const IN_CALL_RIGHT: usize = 30;
/// 周りの呼び声の大きさ（0〜1）
pub const IN_CALL_LEVEL: usize = 31;
/// 死角の見張り度: 見えている仲間のうち、自分の真後ろを視野に収めている個体の割合（0〜1）。
/// 仲間が背後を見てくれていれば、自分は警戒を緩めて食べることに集中できる（多くの目の効果）
pub const IN_REAR_WATCH: usize = 32;
/// 足元の死体の量（softsign で 0〜1 に縮める。草食は常に 0）
pub const IN_CARRION_HERE: usize = 33;
/// 周りで死体の多い方向（自分基準の前方・右方成分。草食は常に 0）
pub const IN_CARRION_FWD: usize = 34;
pub const IN_CARRION_RIGHT: usize = 35;
/// 足元の死体の新しさ（1 で死んだばかり、古いほど 0 に近づく。死体がなければ 0）。古い死体は栄養が少なく、病気になりやすい
pub const IN_CARRION_FRESH: usize = 36;
// 同じ種類の敵（系統色が自分と離れている個体）
/// 最寄りの敵の方向（自分基準の前方・右方成分）
pub const IN_RIVAL_FWD: usize = 37;
pub const IN_RIVAL_RIGHT: usize = 38;
/// 最寄りの敵が見えていれば 0.5〜1（近いほど大きい）、見えていなければ 0
pub const IN_RIVAL_NEAR: usize = 39;
/// 最寄りの敵の大きさ ÷ 自分の大きさ（見えていなければ 0）
pub const IN_RIVAL_SIZE: usize = 40;
/// 見えている敵の数（softsign(数 / 4) で 0〜1 に縮める）
pub const IN_RIVAL_COUNT: usize = 41;
/// 最近、敵に攻撃されて負けたか（負けた直後に 1、ATTACKED_TICKS かけて 0 に戻る）
pub const IN_ATTACKED: usize = 42;
/// 仲間（同じ種類）を最後に見てからの時間（softsign(tick 数 ÷ 150)。仲間が見えていれば 0、長く一人でいるほど 1 に近い）
pub const IN_ALONE: usize = 43;
/// 周りの食べ物の乏しさ（0〜1）。見えている仲間の数 ÷ (仲間の数 ＋ 4 × 周りの食べ物)。
/// 周りの食べ物は、草食は周り 3 × 3 マスの草の量（上限に対する割合の合計）、肉食は見えている獲物の数。
/// 食べ物が少なく仲間が多いほど 1 に近い
pub const IN_SCARCITY: usize = 44;
/// 遠くの景色で、食べ物の多い場所の方向（前・右。見渡せる距離に 8 方向を比べ、今いる場所より十分に多い場所がなければ 0）。
/// 草食は自分が食べられる草、肉食は草食の数（肉食は carn_far_view が 0 なら使わず、いつも 0）
pub const IN_FAR_FWD: usize = 45;
pub const IN_FAR_RIGHT: usize = 46;
/// 覚えている食べ物の場所の方向（前・右）。覚えていないか、その場所にいれば 0
pub const IN_MEM_FWD: usize = 47;
pub const IN_MEM_RIGHT: usize = 48;
/// 覚えている場所の良さ（覚えたときの良さ × 薄れ具合、0〜1）。覚えていなければ 0
pub const IN_MEM_VALUE: usize = 49;
/// 覚えている巣の方向（前・右）。覚えていないか、その巣のマスにいれば 0
pub const IN_NEST_FWD: usize = 50;
pub const IN_NEST_RIGHT: usize = 51;
/// 今いるマスの巣の出来の良さ（0〜1、巣がなければ 0）
pub const IN_NEST_HERE: usize = 52;
/// 巣を覚えていて、そのマスにいなければ 1（巣から離れている）。覚えていないか巣にいれば 0
pub const IN_NEST_AWAY: usize = 53;
/// 自分の体力（0〜1）。巡航の速さを超えて走ると減り、0.2 を切ると速さの上限が巡航の速さまで下がっていく
pub const IN_STAMINA: usize = 54;
// 親子の見分け（匂いや声で、自分の親・自分の子を見分ける）
/// 見えている親子（自分の親か、自分の子）のうち最寄りの方向（自分基準の前方・右方成分）
pub const IN_FAMILY_FWD: usize = 55;
pub const IN_FAMILY_RIGHT: usize = 56;
/// 最寄りの親子が見えていれば 0.5〜1（近いほど大きい）、見えていなければ 0
pub const IN_FAMILY_NEAR: usize = 57;
/// 自分の成長度（生まれたとき 0 に近く、成熟すると 1）
pub const IN_GROWTH: usize = 58;
// 子育て（親が自分の幼い子を、匂いや声で見分ける。草に隠れていても、視野角の外でも、視野の距離の内ならわかる）
/// 最寄りの自分の幼い子の方向（自分基準の前方・右方成分）
pub const IN_CHILD_FWD: usize = 59;
pub const IN_CHILD_RIGHT: usize = 60;
/// 最寄りの自分の幼い子がいれば 0.5〜1（近いほど大きい）、いなければ 0
pub const IN_CHILD_NEAR: usize = 61;
/// 最寄りの自分の幼い子の空腹度（1 − 蓄え ÷ 蓄えの上限）。いなければ 0
pub const IN_CHILD_HUNGER: usize = 62;
/// 最後に子を産んだ場所の方向（巣穴の場所を覚えているのにあたる）。覚えていないか、その場所にいれば 0
pub const IN_DEN_FWD: usize = 63;
pub const IN_DEN_RIGHT: usize = 64;
/// お腹の子のエネルギー ÷ 繁殖に必要な量（妊娠していなければ 0）
pub const IN_GESTATION: usize = 65;
/// 狙っている獲物（最寄りの獲物）が警戒の声を出していれば 1、出していなければ 0（肉食。警戒の声を使わない設定では常に 0）
pub const IN_PREY_CALLING: usize = 66;
/// 体内の物質（ホルモン）の濃度 c を c / (1 + c) で 0〜1 に縮めたもの。物質 s は IN_HORMONE + s
pub const IN_HORMONE: usize = 67;
pub const N_IN: usize = IN_HORMONE + N_HORMONES;

// ---- ホルモン（体内の物質） ----
// 物質に決まった意味はない。どのできごとでどの物質をどれだけ出すか（エミッタ）と、どれだけ速く減るか（半減期）が遺伝子で、
// 濃度は脳の入力になる（どの出力にどう効くかは脳の重みが受け持つ）。直前の入力しか見ない脳に、時間をまたぐ状態を持たせる
/// 物質の数
pub const N_HORMONES: usize = 3;
/// 子を産んだ（1 回につき 1）
pub const EV_BIRTH: usize = 0;
/// 交配して身ごもった（1 回につき 1）
pub const EV_MATED: usize = 1;
/// けがをした（反撃・争い・死体の奪い合い・病気。1 回につき 1）
pub const EV_HURT: usize = 2;
/// 食べた（その tick に食べて身についたエネルギーがあれば 1）
pub const EV_ATE: usize = 3;
/// 自分の幼い子が近くにいる（入力「子の近さ」の値。0.5〜1）
pub const EV_CHILD: usize = 4;
/// 好みの気温から外れている（入力「好みの気温との差」の絶対値。10 度で 1）
pub const EV_TEMP: usize = 5;
/// 天敵が見えている（入力「天敵の近さ」の値。0.5〜1）
pub const EV_THREAT: usize = 6;
/// できごとの数
pub const N_EVENTS: usize = 7;
/// 半減期（tick）の範囲と初期値
pub const HALF_LIFE_RANGE: (f32, f32) = (10.0, 5000.0);
pub const HALF_LIFE_INITIAL: f32 = 300.0;
/// エミッタの遺伝子の上限（できごと 1 回あたりに出す量）
pub const EMIT_MAX: f32 = 1.0;

// ---- 一生のあいだの学習 ----
/// 学習で重みが動く出力（6 つの欲求の優先度、「子に与える」「巣を作る」）
pub const LEARNED: [usize; N_LEARNED] = [OUT_PRI_FOOD, OUT_PRI_MATE, OUT_PRI_FLEE, OUT_PRI_KIN, OUT_PRI_FIGHT, OUT_PRI_FREE, OUT_FEED, OUT_BUILD];
pub const N_LEARNED: usize = 8;
/// 報酬の種類
pub const RW_ATE: usize = 0;
pub const RW_HURT: usize = 1;
pub const RW_FED: usize = 2;
pub const RW_MATED: usize = 3;
pub const N_REWARDS: usize = 4;
/// 学習の遺伝子の範囲
pub const LEARN_RATE_RANGE: (f32, f32) = (0.0001, 1.0);
pub const LEARN_NOISE_RANGE: (f32, f32) = (0.01, 2.0);
pub const TRACE_HALF_LIFE_RANGE: (f32, f32) = (1.0, 2000.0);
pub const DRIFT_HALF_LIFE_RANGE: (f32, f32) = (50.0, 20_000.0);
pub const REWARD_WEIGHT_RANGE: (f32, f32) = (-4.0, 4.0);
/// 学習の遺伝子の初期値（速さ・ゆらぎの大きさ・トレースの半減期は、初期個体を置くときにパラメータで上書きする）
pub const LEARN_RATE_INITIAL: f32 = 0.1;
pub const LEARN_NOISE_INITIAL: f32 = 0.5;
pub const TRACE_HALF_LIFE_INITIAL: f32 = 300.0;
pub const DRIFT_HALF_LIFE_INITIAL: f32 = 1000.0;
/// 報酬の重みの初期値（食べた 1、けが −1、与えた 0、身ごもった 0）
pub const REWARD_WEIGHT_INITIAL: [f32; N_REWARDS] = [1.0, -1.0, 0.0, 0.0];
/// 「前方が水か」を調べる距離（px）
pub const WATER_LOOKAHEAD: f32 = 12.0;

/// 中間 1 層目と 2 層目のニューロンの最大数
pub const H1: usize = 20;
pub const H2: usize = 16;
pub const N_HIDDEN: usize = H1 + H2;
/// 初期の脳で使う 1 層目のニューロンの数（0〜7 番）。2 層目は使わない
pub const INITIAL_H1: usize = 8;

// ---- 脳の出力 ----
// 進む方向は「欲求」ごとの方向を、脳が出す優先度で混ぜて決める（mix_drives）。
// 欲求ごとの方向そのもの（食べ物へ、相手へ、天敵と反対へ）は固定のルールで決まり、
// どの欲求をどれだけ優先するかが遺伝子で決まる。
// 「繁殖できるときだけ相手へ向かう」のような条件付きの行動は、小さなネットが変異だけで
// 方向まで含めて作り上げるのは難しいので、方向は固定し、優先度の付け方だけを進化に任せる。
/// 食べる欲求の優先度（草食は草の多い方へ、肉食は獲物へ）
pub const OUT_PRI_FOOD: usize = 0;
/// 繁殖の欲求の優先度（繁殖相手へ）
pub const OUT_PRI_MATE: usize = 1;
/// 逃げる欲求の優先度（天敵と反対へ）
pub const OUT_PRI_FLEE: usize = 2;
/// 仲間に寄る欲求の優先度（見えている仲間の中心へ）
pub const OUT_PRI_KIN: usize = 3;
/// 自由な移動の優先度（OUT_DIR_* の方向へ）。想定していない行動の余地
pub const OUT_PRI_FREE: usize = 4;
/// 自由な移動の方向（自分基準の前方成分・右方成分）
pub const OUT_DIR_FWD: usize = 5;
pub const OUT_DIR_RIGHT: usize = 6;
/// 速さ（最高速度に対する割合に変換して使う）
pub const OUT_THROTTLE: usize = 7;
/// 正なら繁殖する（エネルギーが足りていれば）
pub const OUT_REPRODUCE: usize = 8;
/// 正なら食べる（草食は目の前の草、肉食は届く範囲の獲物）
pub const OUT_EAT: usize = 9;
/// 警戒の度合い（草食のみ使う）。高いほど天敵に遠くから気づけるが、一口が小さくなる
pub const OUT_VIGILANCE: usize = 10;
/// 繁殖シグナルの強さ（0〜1 に変換して使う）。周りの仲間に見え、出すほどエネルギーを使い、草に隠れにくくなる
pub const OUT_SIGNAL: usize = 11;
/// 敵を追い払う欲求の優先度（最寄りの敵へ）
pub const OUT_PRI_FIGHT: usize = 12;
/// 正なら、届く距離の敵を攻撃する
pub const OUT_ATTACK: usize = 13;
/// 正なら、届く距離の仲間（同じ種類で系統色の近い個体）を攻撃する
pub const OUT_ATTACK_KIN: usize = 14;
/// 正なら、ほかに何もしなかった tick に、今いるマスで巣を作る（止まり、エネルギーと材料の茂み・枝を使う）
pub const OUT_BUILD: usize = 15;
/// 正なら、届く距離にいる自分の幼い子に蓄えを分け与える（与えた tick は動かず、食べない）
pub const OUT_FEED: usize = 16;
/// 正なら警戒の声を出す（草食のみ。alarm_call が 1 のときだけ使う）。声を聞いた仲間は天敵に気づきやすくなるが、出した個体は目立つ
pub const OUT_ALARM: usize = 17;
pub const N_OUT: usize = 18;

/// 欲求の数（食べる・繁殖・逃げる・仲間・追い払う・自由）。最後の「自由」の方向は脳の出力から取る
pub const N_DRIVES: usize = 6;

/// 出力から欲求ごとの優先度（0〜1）を取り出す
pub fn priorities(out: &[f32; N_OUT]) -> [f32; N_DRIVES] {
    [OUT_PRI_FOOD, OUT_PRI_MATE, OUT_PRI_FLEE, OUT_PRI_KIN, OUT_PRI_FIGHT, OUT_PRI_FREE].map(|k| 0.5 + 0.5 * softsign(out[k]))
}

/// 出力から警戒の度合い（0〜1）を取り出す
pub fn vigilance(out: &[f32; N_OUT]) -> f32 {
    0.5 + 0.5 * softsign(out[OUT_VIGILANCE])
}

/// 出力から繁殖シグナルの強さ（0〜1）を取り出す
pub fn signal(out: &[f32; N_OUT]) -> f32 {
    0.5 + 0.5 * softsign(out[OUT_SIGNAL])
}

/// 欲求ごとの方向 drives（自分基準の単位ベクトル。対象がいなければ (0, 0)）を、優先度で混ぜた方向。
/// 自由な移動の方向は脳の出力から取る（drives の最後の要素は無視する）
pub fn mix_drives(out: &[f32; N_OUT], drives: &[(f32, f32); N_DRIVES]) -> (f32, f32) {
    let p = priorities(out);
    let free = (softsign(out[OUT_DIR_FWD]), softsign(out[OUT_DIR_RIGHT]));
    let mut f = 0.0;
    let mut r = 0.0;
    for k in 0..N_DRIVES {
        let (df, dr) = if k == N_DRIVES - 1 { free } else { drives[k] };
        f += p[k] * df;
        r += p[k] * dr;
    }
    (f, r)
}

// 遺伝子の並び: [形質 N_TRAITS][使うかどうか N_HIDDEN][1 層目の重み][2 層目の重み][出力の重み][ホルモン][学習]
/// 中間ニューロンを使うかどうか（正なら使う）。1 層目が 0..H1、2 層目が H1..N_HIDDEN
const ACT: usize = N_TRAITS;
/// 1 層目: 1 ニューロンあたり N_IN 個の重み + バイアス
const W1: usize = ACT + N_HIDDEN;
const W1_ROW: usize = N_IN + 1;
/// 2 層目: 1 ニューロンあたり H1 個の重み + バイアス
const W2: usize = W1 + H1 * W1_ROW;
const W2_ROW: usize = H1 + 1;
/// 出力: 1 出力あたり、1 層目と 2 層目の N_HIDDEN 個の重み + バイアス
const W3: usize = W2 + H2 * W2_ROW;
const W3_ROW: usize = N_HIDDEN + 1;
/// ホルモン: 1 物質あたり、できごとごとに出す量 N_EVENTS 個 + 半減期
const HORM: usize = W3 + N_OUT * W3_ROW;
const HORM_ROW: usize = N_EVENTS + 1;
/// 学習: 速さ、ゆらぎの大きさ、トレースの半減期、ずれの半減期、報酬の重み N_REWARDS 個
const LEARN: usize = HORM + N_HORMONES * HORM_ROW;
const L_RATE: usize = LEARN;
const L_NOISE: usize = LEARN + 1;
const L_TRACE: usize = LEARN + 2;
const L_DRIFT: usize = LEARN + 3;
const L_REWARD: usize = LEARN + 4;
const LEARN_LEN: usize = 4 + N_REWARDS;
/// 子に与えるしきい値（feed_trait が 1 のときだけ使う）
const G_FEED: usize = LEARN + LEARN_LEN;
pub const GENOME_LEN: usize = G_FEED + 1;

/// 子に与えるしきい値の範囲と初期値（蓄え ÷ 蓄えの上限。1 を超えると与えない）
pub const FEED_THRESHOLD_RANGE: (f32, f32) = (0.0, 1.5);
pub const FEED_THRESHOLD_INITIAL: f32 = 1.1;

/// 子に与えるしきい値の遺伝子を設定する（初期個体用）
pub fn set_feed_threshold(genome: &mut [f32], threshold: f32) {
    genome[G_FEED] = threshold;
}

/// 学習の速さ・ゆらぎの大きさ・トレースの半減期の遺伝子を設定する（初期個体用）
pub fn set_learning(genome: &mut [f32], rate: f32, noise: f32, trace_half_life: f32) {
    genome[L_RATE] = rate;
    genome[L_NOISE] = noise;
    genome[L_TRACE] = trace_half_life;
}

/// 報酬 r の重みの遺伝子を設定する（テストと初期個体用）
pub fn set_reward_weight(genome: &mut [f32], r: usize, w: f32) {
    genome[L_REWARD + r] = w;
}

/// 学習の形質（遺伝子を範囲内に収めて読み出したもの）
#[derive(Clone, Copy, Debug, Default)]
pub struct LearnTraits {
    /// 学習の速さ
    pub rate: f32,
    /// ゆらぎの大きさ（標準偏差）
    pub noise: f32,
    /// 適格度のトレースと、学んだずれが 1 tick で残る割合
    pub trace_keep: f32,
    pub drift_keep: f32,
    /// 報酬の種類ごとの重み（RW_*）
    pub reward_weight: [f32; N_REWARDS],
}

pub fn learn_traits(genome: &[f32]) -> LearnTraits {
    let keep = |hl: f32| 0.5f32.powf(1.0 / hl);
    LearnTraits {
        rate: genome[L_RATE].clamp(LEARN_RATE_RANGE.0, LEARN_RATE_RANGE.1),
        noise: genome[L_NOISE].clamp(LEARN_NOISE_RANGE.0, LEARN_NOISE_RANGE.1),
        trace_keep: keep(genome[L_TRACE].clamp(TRACE_HALF_LIFE_RANGE.0, TRACE_HALF_LIFE_RANGE.1)),
        drift_keep: keep(genome[L_DRIFT].clamp(DRIFT_HALF_LIFE_RANGE.0, DRIFT_HALF_LIFE_RANGE.1)),
        reward_weight: std::array::from_fn(|r| genome[L_REWARD + r].clamp(REWARD_WEIGHT_RANGE.0, REWARD_WEIGHT_RANGE.1)),
    }
}

/// 物質 s をできごと e 1 回あたりに出す量（0〜EMIT_MAX。負の遺伝子は出さない）
pub fn emission(genome: &[f32], s: usize, e: usize) -> f32 {
    genome[HORM + s * HORM_ROW + e].clamp(0.0, EMIT_MAX)
}

/// 物質 s の半減期（tick）
pub fn half_life(genome: &[f32], s: usize) -> f32 {
    genome[HORM + s * HORM_ROW + N_EVENTS].clamp(HALF_LIFE_RANGE.0, HALF_LIFE_RANGE.1)
}

/// 物質 s をできごと e で出す量の遺伝子を設定する（テストと初期配線用）
pub fn set_emission(genome: &mut [f32], s: usize, e: usize, amount: f32) {
    genome[HORM + s * HORM_ROW + e] = amount;
}

/// 中間ニューロン h（0..N_HIDDEN、H1 以上は 2 層目）を使っているか
pub fn neuron_active(genome: &[f32], h: usize) -> bool {
    genome[ACT + h] > 0.0
}

/// 使っている中間ニューロンの数（1 層目, 2 層目）
pub fn active_neurons(genome: &[f32]) -> (u32, u32) {
    let count = |r: std::ops::Range<usize>| r.filter(|&h| neuron_active(genome, h)).count() as u32;
    (count(0..H1), count(H1..N_HIDDEN))
}

pub fn softsign(x: f32) -> f32 {
    x / (1.0 + x.abs())
}

/// 内積。4 本の部分和に分けて足し、最後にまとめる。
/// この形はコンパイラが SIMD（4 つずつ同時に計算する命令）に置き換えやすい。
/// 足す順番をコードで決めているので、ネイティブでもブラウザ（WASM）でも同じ結果になる
#[inline]
fn dot(w: &[f32], x: &[f32]) -> f32 {
    let n = w.len().min(x.len());
    let (w, x) = (&w[..n], &x[..n]);
    let mut acc = [0.0f32; 4];
    let chunks = n / 4;
    for c in 0..chunks {
        let (wc, xc) = (&w[c * 4..c * 4 + 4], &x[c * 4..c * 4 + 4]);
        for l in 0..4 {
            acc[l] += wc[l] * xc[l];
        }
    }
    let mut tail = 0.0f32;
    for k in chunks * 4..n {
        tail += w[k] * x[k];
    }
    (acc[0] + acc[1]) + (acc[2] + acc[3]) + tail
}

/// 脳を 1 回動かす。使っている中間ニューロンだけを計算し、その重みだけを読む
pub fn think(genome: &[f32], input: &[f32; N_IN]) -> [f32; N_OUT] {
    think_hidden(genome, input).0
}

/// 脳を 1 回動かし、出力と中間ニューロンの出力（使っていないものは 0。並びは 1 層目 0..H1、2 層目 H1..N_HIDDEN）を返す。
/// 中間ニューロンの出力は一生のあいだの学習に使う
pub fn think_hidden(genome: &[f32], input: &[f32; N_IN]) -> ([f32; N_OUT], [f32; N_HIDDEN]) {
    let mut hidden = [0.0f32; N_HIDDEN];
    // 使っているニューロンの (番号, 出力)。2 層目と出力層は、これだけを読む
    let mut idx = [0usize; N_HIDDEN];
    let mut val = [0.0f32; N_HIDDEN];
    let mut n = 0;
    for h in 0..H1 {
        if genome[ACT + h] <= 0.0 {
            continue;
        }
        let w = &genome[W1 + h * W1_ROW..W1 + (h + 1) * W1_ROW];
        let sum = w[N_IN] + dot(&w[..N_IN], input); // バイアス ＋ 重み × 入力
        idx[n] = h;
        val[n] = softsign(sum);
        n += 1;
    }
    let n1 = n;
    for h in 0..H2 {
        if genome[ACT + H1 + h] <= 0.0 {
            continue;
        }
        let w = &genome[W2 + h * W2_ROW..W2 + (h + 1) * W2_ROW];
        let mut sum = w[H1];
        for k in 0..n1 {
            sum += w[idx[k]] * val[k];
        }
        idx[n] = H1 + h;
        val[n] = softsign(sum);
        n += 1;
    }
    let mut output = [0.0f32; N_OUT];
    for (o, out) in output.iter_mut().enumerate() {
        let w = &genome[W3 + o * W3_ROW..W3 + (o + 1) * W3_ROW];
        let mut sum = w[N_HIDDEN];
        for k in 0..n {
            sum += w[idx[k]] * val[k];
        }
        *out = sum;
    }
    for k in 0..n {
        hidden[idx[k]] = val[k];
    }
    (output, hidden)
}

/// 中間ニューロンの出力（表示用）。think() と同じ計算で、使っていないニューロンは 0。並びは 1 層目 0..H1、2 層目 H1..N_HIDDEN
pub fn hidden_values(genome: &[f32], input: &[f32; N_IN]) -> [f32; N_HIDDEN] {
    let mut val = [0.0f32; N_HIDDEN];
    for h in 0..H1 {
        if genome[ACT + h] > 0.0 {
            let w = &genome[W1 + h * W1_ROW..W1 + (h + 1) * W1_ROW];
            val[h] = softsign(w[N_IN] + dot(&w[..N_IN], input));
        }
    }
    for h in 0..H2 {
        if genome[ACT + H1 + h] > 0.0 {
            let w = &genome[W2 + h * W2_ROW..W2 + (h + 1) * W2_ROW];
            let mut sum = w[H1];
            for k in 0..H1 {
                if genome[ACT + k] > 0.0 {
                    sum += w[k] * val[k];
                }
            }
            val[H1 + h] = softsign(sum);
        }
    }
    val
}

/// 脳の重みとバイアスをすべて scale 倍する（中間ニューロンを使うかどうかと、体の形質は変えない）。
/// 初期の脳を、配線の形はそのままに、softsign が飽和しない弱さから始めるため
pub fn scale_brain(g: &mut [f32], scale: f32) {
    for w in &mut g[W1..HORM] {
        *w *= scale;
    }
}

/// 遺伝子のうち脳の部分（表示用）: [中間を使うか N_HIDDEN][1 層目 H1 × (N_IN + 1)][2 層目 H2 × (H1 + 1)][出力 N_OUT × (N_HIDDEN + 1)]。
/// 各行の最後はバイアス。中間を使うかは正なら使う
pub fn brain_part(genome: &[f32]) -> &[f32] {
    &genome[ACT..HORM]
}

/// 体の形質を範囲内に収めて読み出したもの。
/// 大きさは「遺伝子が決める大人の大きさ」と「成長度を掛けたいまの大きさ」に分けて持つ
#[derive(Clone, Copy, Debug)]
pub struct Traits {
    /// 遺伝子が決める大人の大きさ
    pub adult_size: f32,
    /// adult_size の 0.25 乗（寿命と成熟までの時間の計算用。現実の哺乳類では、どちらも体重のおよそ 0.25 乗に比例する）
    pub adult_pow025: f32,
    /// いまの大きさ（大人の大きさ × 成長度）。代謝・移動・一口の量・狩りに使う
    pub size: f32,
    /// いまの大きさの 0.75 乗（代謝の計算用。毎 tick 計算すると重いので先に求めておく）
    pub size_pow075: f32,
    /// 1 tick に曲がれる最大の角度の cos と sin（いまの大きさが大きいほど小回りが利かない）
    pub turn_cos: f32,
    pub turn_sin: f32,
    pub max_speed: f32,
    pub vision: f32,
    pub invest: f32,
    /// 好みの獲物の大きさの比の下限と上限（肉食のみ使う）
    pub prey_min: f32,
    pub prey_max: f32,
    /// 好みの気温（度）
    pub temp_pref: f32,
    /// 体温を保つ費用の大きさによる倍率（いまの大きさの 0.42 乗）。
    /// 代謝は大きさの 0.75 乗、熱の逃げやすさは体積に対する表面積で大きさの −1/3 乗。大きいほど体積あたりは割安
    pub thermal_scale: f32,
    /// 0〜1（色相）
    pub hue: f32,
    /// 視野角（ラジアン）と、その半分の cos（見えるかの判定用）
    pub fov: f32,
    pub fov_cos: f32,
    /// 使っている中間ニューロンの数（1 層目, 2 層目）。脳の維持費に使う
    pub brain: (u32, u32),
    /// 一度に産む子の数の平均（端数は確率）
    pub litter: f32,
    /// 記憶の長さ（tick）
    pub memory: f32,
    /// ホルモンの物質ごとに、1 tick で残る割合（0.5 ^ (1 / 半減期)）
    pub hormone_keep: [f32; N_HORMONES],
    /// 一生のあいだの学習
    pub learn: LearnTraits,
    /// 子に与えるしきい値（蓄え ÷ 蓄えの上限がこれ以上なら、そばの自分の幼い子に与える。feed_trait が 1 のとき）
    pub feed_threshold: f32,
}

impl Traits {
    /// 成長度 growth（0〜1）に合わせて、いまの大きさと、それから決まる値を計算し直す
    pub fn grow_to(&mut self, growth: f32, max_turn: f32) {
        self.set_size(self.adult_size * growth, max_turn);
    }

    /// いまの大きさを size にして、それから決まる値を計算し直す（保存した世界の読み込みで、保存時の値をそのまま戻すのに使う）
    pub fn set_size(&mut self, size: f32, max_turn: f32) {
        self.size = size;
        self.size_pow075 = self.size.powf(0.75);
        self.thermal_scale = self.size.powf(0.75 - 1.0 / 3.0);
        let (turn_sin, turn_cos) = (max_turn / self.size.sqrt()).min(std::f32::consts::PI).sin_cos();
        self.turn_cos = turn_cos;
        self.turn_sin = turn_sin;
    }
}

/// 遺伝子から形質を読み出す（成長しきった大人として）。max_turn は大きさ 1 のときの最大旋回角（ラジアン）
pub fn traits(genome: &[f32], max_turn: f32) -> Traits {
    let adult_size = genome[G_SIZE].clamp(SIZE_RANGE.0, SIZE_RANGE.1);
    let mut t = Traits {
        adult_size,
        adult_pow025: adult_size.powf(0.25),
        size: adult_size,
        size_pow075: 0.0,
        turn_cos: 0.0,
        turn_sin: 0.0,
        max_speed: genome[G_SPEED].clamp(SPEED_RANGE.0, SPEED_RANGE.1),
        vision: genome[G_VISION].clamp(VISION_RANGE.0, VISION_RANGE.1),
        invest: genome[G_INVEST].clamp(INVEST_RANGE.0, INVEST_RANGE.1),
        prey_min: genome[G_PREY_MIN].clamp(PREY_MIN_RANGE.0, PREY_MIN_RANGE.1),
        prey_max: genome[G_PREY_MAX].clamp(PREY_MAX_RANGE.0, PREY_MAX_RANGE.1),
        temp_pref: genome[G_TEMP_PREF].clamp(TEMP_PREF_RANGE.0, TEMP_PREF_RANGE.1),
        thermal_scale: 0.0,
        hue: genome[G_HUE].rem_euclid(1.0),
        fov: 0.0,
        fov_cos: 0.0,
        brain: active_neurons(genome),
        litter: genome[G_LITTER].clamp(LITTER_RANGE.0, LITTER_RANGE.1),
        memory: genome[G_MEMORY].clamp(MEMORY_RANGE.0, MEMORY_RANGE.1),
        hormone_keep: std::array::from_fn(|s| 0.5f32.powf(1.0 / half_life(genome, s))),
        learn: learn_traits(genome),
        feed_threshold: genome[G_FEED].clamp(FEED_THRESHOLD_RANGE.0, FEED_THRESHOLD_RANGE.1),
    };
    t.fov = genome[G_FOV].clamp(FOV_RANGE.0, FOV_RANGE.1);
    t.fov_cos = (t.fov * 0.5).cos();
    t.grow_to(1.0, max_turn);
    t
}

/// 中間層ニューロン h を、入力 k の 1 本だけにつなぐ（手で配線するとき用）
/// 1 層目のニューロン h を、入力 k につなぐ（手で配線するとき用）
fn wire_hidden(g: &mut [f32], h: usize, input: usize, weight: f32) {
    g[W1 + h * W1_ROW + input] = weight;
}

/// 1 層目のニューロン hidden を、出力 o につなぐ
fn wire_out(g: &mut [f32], o: usize, hidden: usize, weight: f32) {
    g[W3 + o * W3_ROW + hidden] = weight;
}

fn hidden_bias(g: &mut [f32], h: usize, bias: f32) {
    g[W1 + h * W1_ROW + N_IN] = bias;
}

fn out_bias(g: &mut [f32], o: usize, bias: f32) {
    g[W3 + o * W3_ROW + N_HIDDEN] = bias;
}

/// 初期個体の遺伝子。脳は Phase 1 の手書きルールとほぼ同じ動きをするように配線してある。
/// 進化はここから始まる。
/// 中間層の各ニューロンは入力 1 本を受け取るだけ（ほぼ素通し）で、割り当ては種類ごとに違う
pub fn initial(herbivore: bool, size: f32, max_speed: f32, vision: f32, hue: f32) -> Vec<f32> {
    let mut g = vec![0.0; GENOME_LEN];
    // 1 層目の 0〜7 番だけを使う。残りと 2 層目は使わない（進化で使い始めるかもしれない）
    for h in 0..N_HIDDEN {
        g[ACT + h] = if h < INITIAL_H1 { 1.0 } else { -1.0 };
    }
    g[G_SIZE] = size;
    g[G_SPEED] = max_speed;
    g[G_VISION] = vision;
    g[G_INVEST] = 0.5;
    g[G_HUE] = hue;
    // 自分の 0.25〜1.3 倍の獲物を狙う（小さすぎると割に合わず、大きすぎると狩れないうえ反撃を受ける）
    g[G_PREY_MIN] = 0.25;
    g[G_PREY_MAX] = 1.3;
    // 好みの気温は、初期個体を置くときにその場所の気温で上書きする
    g[G_TEMP_PREF] = 15.0;
    // 視野角: 草食は目が横に付いて広く（死角は真後ろだけ）、肉食は目が前に付いて狭い
    g[G_FOV] = if herbivore { 300f32.to_radians() } else { 120f32.to_radians() };
    // 一度に 1 体ずつ産む（多く産むかどうかは進化に任せる）
    g[G_LITTER] = 1.0;
    // 記憶は短めから始める（長くするかどうか、使うかどうかは進化に任せる）
    g[G_MEMORY] = 300.0;
    // ホルモンは出さない（エミッタは 0。出すかどうか、何をきっかけにするかは進化に任せる）。半減期だけ決めておく
    for s in 0..N_HORMONES {
        g[HORM + s * HORM_ROW + N_EVENTS] = HALF_LIFE_INITIAL;
    }
    // 学習: 食べることを快、けがを不快とし、与える・身ごもるは何とも感じない（何を快とするかは進化に任せる）
    g[L_RATE] = LEARN_RATE_INITIAL;
    g[L_NOISE] = LEARN_NOISE_INITIAL;
    g[L_TRACE] = TRACE_HALF_LIFE_INITIAL;
    g[L_DRIFT] = DRIFT_HALF_LIFE_INITIAL;
    g[L_REWARD..L_REWARD + N_REWARDS].copy_from_slice(&REWARD_WEIGHT_INITIAL);
    g[G_FEED] = FEED_THRESHOLD_INITIAL;

    // 自由な移動は、ゆるく前へ
    out_bias(&mut g, OUT_DIR_FWD, 0.3);
    // 巣は作らない（作るかどうかは進化に任せる。add_nest_wiring で初期配線を入れられる）
    out_bias(&mut g, OUT_BUILD, -1.0);
    // 子に与えない（与えるかどうかは進化に任せる。add_feed_wiring で初期配線を入れられる）
    out_bias(&mut g, OUT_FEED, -1.0);
    // 警戒の声は出さない（天敵が見えても届かない基準値。出すかどうかは進化に任せる。set_alarm_bias で初期個体ごとにばらつかせられる）
    out_bias(&mut g, OUT_ALARM, -4.0);

    // 優先度の基本: 普段は食べる、繁殖できる状態なら繁殖、天敵が見えたら逃げるを最優先。
    // 仲間に寄る欲求は弱くしておき、強めるかどうかは進化に任せる
    // 中間ニューロン 5 は繁殖期の気分（下）、6, 7 は群れの知覚への配線（add_kin_wiring）
    let (h_threat, h_ready, h_plant, h_full, h_alarm) = (0, 1, 2, 3, 4);
    out_bias(&mut g, OUT_PRI_KIN, -4.0);
    // 満腹（蓄えが繁殖に必要な量の 1.5 倍を超えるあたりから）なら、食べるのを控える
    wire_hidden(&mut g, h_full, IN_ENERGY, 4.0);
    hidden_bias(&mut g, h_full, -6.0);
    wire_out(&mut g, OUT_PRI_FOOD, h_full, -3.0);
    wire_out(&mut g, OUT_EAT, h_full, -4.0);
    wire_hidden(&mut g, h_ready, IN_READY, 4.0);
    // 食べる優先度は空腹度で変わる（下の満腹の配線と合わせて、エネルギーが繁殖に必要な量の
    // 半分なら 0.8 前後、繁殖できる状態なら 0.3 前後、満腹なら 0.1 前後）
    out_bias(&mut g, OUT_PRI_FOOD, -1.0);
    out_bias(&mut g, OUT_PRI_MATE, -3.0);
    out_bias(&mut g, OUT_PRI_FLEE, -4.0);
    wire_out(&mut g, OUT_PRI_MATE, h_ready, 6.0);
    wire_out(&mut g, OUT_PRI_FOOD, h_ready, -2.0);

    if herbivore {
        // 天敵が見えたら、食べるのも相手探しもやめて逃げる
        wire_hidden(&mut g, h_threat, IN_PRED_NEAR, 4.0);
        wire_out(&mut g, OUT_PRI_FLEE, h_threat, 10.0);
        // 警戒の声は天敵が見えているほど出しやすい（基準値 −4 のままでは届かない）
        wire_out(&mut g, OUT_ALARM, h_threat, 4.0);
        // 仲間が逃げ始めたら（警戒の合図）、自分に天敵が見えていなくても一緒に逃げる
        wire_hidden(&mut g, h_alarm, IN_KIN_ALERT, 4.0);
        wire_out(&mut g, OUT_PRI_FLEE, h_alarm, 8.0);
        wire_out(&mut g, OUT_PRI_FOOD, h_threat, -4.0);
        wire_out(&mut g, OUT_PRI_MATE, h_threat, -6.0);
        // 足元に草があればゆっくり、なければ探しに歩き、天敵が見えたら全力で逃げる
        wire_hidden(&mut g, h_plant, IN_PLANT_HERE, 4.0);
        out_bias(&mut g, OUT_THROTTLE, 0.5);
        wire_out(&mut g, OUT_THROTTLE, h_plant, -2.5);
        wire_out(&mut g, OUT_THROTTLE, h_threat, 6.0);
    } else {
        // 獲物が見えたら、相手探しより狩りを優先する
        let h_prey = h_threat;
        wire_hidden(&mut g, h_prey, IN_PREY_NEAR, 4.0);
        wire_out(&mut g, OUT_PRI_FOOD, h_prey, 3.0);
        // 遠くの獲物にはゆっくり（巡航の速さ以下で）近づき、視野の 4 割ほどまで近づいたら全力で襲う（全力で走れる時間には限りがある）。
        // 中間ニューロン 11 が「獲物が近い」を表す（見えていなければ −1 近く、視野の端で −0.8、真近くで +0.75）。
        // 速さの目安: 獲物なし 0.26、視野の端 0.42、視野の 4 割 0.88、真近く 0.92
        let h_close = 11;
        g[ACT + h_close] = 1.0;
        wire_hidden(&mut g, h_close, IN_PREY_NEAR, 16.0);
        hidden_bias(&mut g, h_close, -13.0);
        out_bias(&mut g, OUT_THROTTLE, 2.8);
        wire_out(&mut g, OUT_THROTTLE, h_prey, 0.5);
        wire_out(&mut g, OUT_THROTTLE, h_close, 4.0);
        // 反撃を受ける大きさの獲物（大きさの比がおよそ 1.3 倍より上）は襲わない。反撃は 1.2 倍から始まり、
        // 育ちきっていない体（大きさ 0.6 前後）で大人の草食を襲うと、比は 1.4〜1.6 になり、少ない蓄えでは反撃に耐えられない。
        // 中間ニューロン 12 が「獲物が大きすぎる」を表す（比 1 で −0.78、1.35 で 0、1.6 で +0.71。獲物が見えていなければ −0.93）。
        // 「食べる」の基準値はこの分を差し引いて、比が 1 前後のときと獲物がいないときは、この配線がない場合とほぼ同じ値（2 前後）になるようにする
        g[ACT + H_PREY_BIG] = 1.0;
        wire_hidden(&mut g, H_PREY_BIG, IN_PREY_SIZE, 10.0);
        hidden_bias(&mut g, H_PREY_BIG, -13.5);
        wire_out(&mut g, OUT_EAT, H_PREY_BIG, -4.0);
    }
    // 繁殖期: 日射の多い季節と、周りの仲間が繁殖シグナルを出しているときは、繁殖の欲求が強まる
    let h_mood = 5;
    wire_hidden(&mut g, h_mood, IN_SEASON, 2.0);
    wire_hidden(&mut g, h_mood, IN_KIN_SIGNAL, 3.0);
    wire_out(&mut g, OUT_PRI_MATE, h_mood, 3.0);
    // 繁殖シグナルは、繁殖できる状態で、繁殖期の気分が高まっているときに出す
    out_bias(&mut g, OUT_SIGNAL, -3.0);
    wire_out(&mut g, OUT_SIGNAL, h_ready, 3.0);
    wire_out(&mut g, OUT_SIGNAL, h_mood, 2.0);
    // 敵を追い払う欲求と攻撃は、初めはほとんど使わない（使うかどうかは進化に任せる）
    out_bias(&mut g, OUT_PRI_FIGHT, -4.0);
    out_bias(&mut g, OUT_ATTACK, -2.0);
    out_bias(&mut g, OUT_ATTACK_KIN, -2.0);
    // 敵に攻撃されて負けたら逃げる（草食は警戒の合図のニューロン、肉食は空いている 4 番を使う）
    wire_hidden(&mut g, h_alarm, IN_ATTACKED, 4.0);
    if !herbivore {
        wire_out(&mut g, OUT_PRI_FLEE, h_alarm, 8.0);
    }
    // 繁殖できるときは繁殖し、食べられるときは食べる
    out_bias(&mut g, OUT_REPRODUCE, 2.0);
    out_bias(&mut g, OUT_EAT, if herbivore { 2.0 } else { 2.0 - 3.2 });
    g
}

/// 肉食の初期の脳で「獲物が大きすぎる」を表す中間ニューロン
const H_PREY_BIG: usize = 12;

/// 「攻撃する」の出力の基準値を設定する。初期個体ごとにばらつかせ、攻撃する個体としない個体の両方を用意するため
/// （全員が攻撃しないと、攻撃が得か損かを選択が試せない）
pub fn set_attack_bias(g: &mut [f32], bias: f32) {
    out_bias(g, OUT_ATTACK, bias);
}

/// 出力 o の基準値に delta を足す（実験用。生まれつきをわざと悪くして、学習や進化で直るかを見る）
pub fn shift_out_bias(g: &mut [f32], o: usize, delta: f32) {
    g[W3 + o * W3_ROW + N_HIDDEN] += delta;
}

/// 出力 o の基準値（観察用）
pub fn out_bias_of(g: &[f32], o: usize) -> f32 {
    g[W3 + o * W3_ROW + N_HIDDEN]
}

/// 出力「巣を作る」の基準値を変える（初期個体用。既定の初期の脳は −1）
pub fn set_build_bias(g: &mut [f32], bias: f32) {
    out_bias(g, OUT_BUILD, bias);
}

/// 「警戒の声」の出力の基準値を設定する（初期個体ごとにばらつかせるため）
pub fn set_alarm_bias(g: &mut [f32], bias: f32) {
    out_bias(g, OUT_ALARM, bias);
}

/// 肉食の「獲物が声を出している」への反応を配線する（中間ニューロン 17 を使う）。
/// weight が負なら声を出している獲物を追わなくなり（食べる優先度が下がる）、正なら追いやすくなる。
/// 声を出していない獲物への反応は変わらない（入力 0 のときニューロンの値は 0）
pub fn set_call_response(g: &mut [f32], weight: f32) {
    wire_prey_call(g);
    wire_out(g, OUT_PRI_FOOD, H_PREY_CALL, weight);
}

/// 肉食の「獲物が声を出している」への、襲うかどうか（「食べる」の出力）の反応を配線する。
/// weight が負なら、声を出している獲物には近くまで来ても襲わなくなる（見つかった獲物はあきらめる）
pub fn set_call_attack_response(g: &mut [f32], weight: f32) {
    wire_prey_call(g);
    wire_out(g, OUT_EAT, H_PREY_CALL, weight);
}

fn wire_prey_call(g: &mut [f32]) {
    g[ACT + H_PREY_CALL] = 1.0;
    wire_hidden(g, H_PREY_CALL, IN_PREY_CALLING, 4.0);
}

/// 肉食の「獲物が声を出している」への反応に使う中間ニューロン
const H_PREY_CALL: usize = 17;

/// 「警戒」の出力の基準値を設定する（初期個体ごとにばらつかせるため）
pub fn set_vigilance_bias(g: &mut [f32], bias: f32) {
    out_bias(g, OUT_VIGILANCE, bias);
}

/// 「仲間を攻撃する」の出力の基準値を設定する（初期個体ごとにばらつかせるため）
pub fn set_kin_attack_bias(g: &mut [f32], bias: f32) {
    out_bias(g, OUT_ATTACK_KIN, bias);
}

/// 群れの知覚につながる配線（中間ニューロン 6, 7）を、小さなランダムな重みで足す。
/// 手で群れを作る配線を入れると「進化で生まれた群れ」ではなくなるので、ばらつきの元だけ用意して、
/// 群れるかどうかは進化に任せる。初期の脳では中間ニューロン 6, 7 はどちらの種類も使っていない
pub fn add_kin_wiring(g: &mut [f32], rng: &mut Rng) {
    const SIGMA_IN: f32 = 1.0;
    const SIGMA_OUT: f32 = 0.3;
    let kin_inputs = [
        IN_KIN_FWD,
        IN_KIN_RIGHT,
        IN_KIN_NEAR,
        IN_KIN_COUNT,
        IN_KIN_HEAD_FWD,
        IN_KIN_HEAD_RIGHT,
        IN_KIN_ALERT,
        IN_SIM_FWD,
        IN_SIM_RIGHT,
        IN_SIM_RATIO,
        IN_REAR_WATCH,
        IN_RIVAL_FWD,
        IN_RIVAL_RIGHT,
        IN_RIVAL_NEAR,
        IN_RIVAL_SIZE,
        IN_RIVAL_COUNT,
        IN_ALONE,
        IN_SCARCITY,
        IN_FAR_FWD,
        IN_FAR_RIGHT,
        IN_MEM_FWD,
        IN_MEM_RIGHT,
        IN_MEM_VALUE,
        IN_NEST_FWD,
        IN_NEST_RIGHT,
        IN_NEST_HERE,
        IN_NEST_AWAY,
        IN_STAMINA,
        IN_FAMILY_FWD,
        IN_FAMILY_RIGHT,
        IN_FAMILY_NEAR,
        IN_GROWTH,
        IN_CHILD_FWD,
        IN_CHILD_RIGHT,
        IN_CHILD_NEAR,
        IN_CHILD_HUNGER,
        IN_DEN_FWD,
        IN_DEN_RIGHT,
        IN_GESTATION,
        IN_HORMONE,
        IN_HORMONE + 1,
        IN_HORMONE + 2,
    ];
    for h in [6, 7] {
        for &k in &kin_inputs {
            wire_hidden(g, h, k, rng.gaussian() * SIGMA_IN);
        }
        for o in [OUT_DIR_FWD, OUT_DIR_RIGHT, OUT_PRI_FREE, OUT_PRI_KIN, OUT_VIGILANCE, OUT_THROTTLE, OUT_PRI_FIGHT, OUT_ATTACK, OUT_ATTACK_KIN] {
            wire_out(g, o, h, rng.gaussian() * SIGMA_OUT);
        }
    }
}

/// 覚えた食べ物の場所への初期配線: 中間ニューロン 8, 9 を使い始め、覚えた場所の方向（前・右）を
/// 自由な移動の方向に重み weight でつなぐ。覚えた場所へ寄っていく向きを最初に与えるだけで、
/// 強めるか、弱めるか、ニューロンごと捨てるか（維持費がかかる）は進化に任せる
pub fn add_memory_wiring(g: &mut [f32], weight: f32) {
    let (h_fwd, h_right) = (8, 9);
    g[ACT + h_fwd] = 1.0;
    g[ACT + h_right] = 1.0;
    wire_hidden(g, h_fwd, IN_MEM_FWD, 4.0);
    wire_hidden(g, h_right, IN_MEM_RIGHT, 4.0);
    wire_out(g, OUT_DIR_FWD, h_fwd, weight);
    wire_out(g, OUT_DIR_RIGHT, h_right, weight);
}

/// 親についていく初期配線（肉食）: 中間ニューロン 13, 14 で親子の方向（前・右）を自由な移動の方向に重み weight でつなぎ、
/// 中間ニューロン 15 で、子のうち（成長度がおよそ 0.7 まで）は自由な移動の優先度を上げる。大人では優先度が配線のない場合と
/// ほぼ同じになるよう、基準値で打ち消す。子が親のそばにいれば、親が仕留めた獲物を分けてもらえる（分け合いは同じ系統の近くの仲間）。
/// 大人も自分の子が見えていれば、少しそちらへ寄る。初期の向きを与えるだけで、強めるか、弱めるか、ニューロンごと捨てるかは進化に任せる
pub fn add_family_wiring(g: &mut [f32], weight: f32) {
    let (h_fwd, h_right, h_young) = (13, 14, 15);
    for h in [h_fwd, h_right, h_young] {
        g[ACT + h] = 1.0;
    }
    wire_hidden(g, h_fwd, IN_FAMILY_FWD, 4.0);
    wire_hidden(g, h_right, IN_FAMILY_RIGHT, 4.0);
    wire_out(g, OUT_DIR_FWD, h_fwd, weight);
    wire_out(g, OUT_DIR_RIGHT, h_right, weight);
    // 子のうちは +0.9 前後、成長度 0.7 で 0、大人（成長度 1）で −0.86
    wire_hidden(g, h_young, IN_GROWTH, -20.0);
    hidden_bias(g, h_young, 14.0);
    wire_out(g, OUT_PRI_FREE, h_young, 3.0);
    let base = g[W3 + OUT_PRI_FREE * W3_ROW + N_HIDDEN];
    out_bias(g, OUT_PRI_FREE, base + 3.0 * 0.857);
}

/// 子に与える初期配線: 中間ニューロン 16 を使い始め、自分の幼い子が空腹で、自分の蓄えが繁殖に要る量に届いていれば与える向きに、
/// 出力「与える」へ重み weight でつなぐ。子がいなければ空腹度は 0 なので与えない。
/// 産んだ場所へ戻る配線は入れない（戻るか、連れて歩くか、与えるのをやめるかは進化に任せる）
pub fn add_feed_wiring(g: &mut [f32], weight: f32) {
    let h = H_FEED;
    g[ACT + h] = 1.0;
    // 蓄えが繁殖に要る量に届いていて（空腹度 0.9 なら蓄え 1 以上）、子が空腹なら与える。
    // 蓄えが足りないうちは与えない（与えすぎると親が飢え、子も育たない）
    wire_hidden(g, h, IN_CHILD_HUNGER, 2.0);
    wire_hidden(g, h, IN_ENERGY, 8.0);
    hidden_bias(g, h, -9.5);
    wire_out(g, OUT_FEED, h, weight);
    out_bias(g, OUT_FEED, -0.1 * weight);
}

/// 子に与える初期配線で使う中間ニューロン
const H_FEED: usize = 16;

/// 巣作りの初期配線: 中間ニューロン 10 を使い始め、繁殖できる状態で、巣から離れていなければ（巣にいるか、まだ巣がなければ）
/// 巣を作る向きに、出力「作る」へ重み weight でつなぐ。巣を持つ個体は自分の巣でだけ作る（手入れする）ので、通りかかるマスごとに作り始めない。
/// 初期の向きを与えるだけで、強めるか弱めるかは進化に任せる
pub fn add_nest_wiring(g: &mut [f32], weight: f32) {
    let h = 10;
    g[ACT + h] = 1.0;
    wire_hidden(g, h, IN_READY, 4.0);
    wire_hidden(g, h, IN_NEST_AWAY, -8.0);
    hidden_bias(g, h, -2.0);
    wire_out(g, OUT_BUILD, h, weight);
}

/// 2 つの遺伝子の違い（遺伝的距離）。標識色を除く形質と、脳の重みの差を、変異 1 回の大きさを単位にして
/// 二乗平均の平方根を取る。形質は比（対数）で、脳の重みは差で測る。
/// 脳は、どちらかが使っているニューロンだけを比べる（使っていないニューロンの重みは全員 0 なので、数えると距離が薄まる）。
/// 片方だけが使っているニューロンは、大きな違い（変異 NEURON_MISMATCH 回分）1 つとして数える。
/// 同じ系統の中では小さく、別々に変異を重ねた系統どうしほど大きくなる
pub fn genetic_distance(a: &[f32], b: &[f32], trait_sigma: f32, weight_sigma: f32, temp_sigma: f32) -> f32 {
    const NEURON_MISMATCH: f32 = 3.0;
    let mut sum = 0.0f32;
    let mut n = 0;
    for k in 0..N_TRAITS {
        if k == G_HUE {
            continue; // 標識色は見分けの手がかりで、交配の可否には使わない
        }
        let d = if k == G_TEMP_PREF {
            (a[k] - b[k]) / temp_sigma
        } else {
            (a[k].abs().max(1e-3) / b[k].abs().max(1e-3)).ln() / trait_sigma
        };
        sum += d * d;
        n += 1;
    }
    let mut add = |x: f32, y: f32| {
        let d = (x - y) / weight_sigma;
        sum += d * d;
        n += 1;
    };
    for h in 0..N_HIDDEN {
        let (ia, ib) = (neuron_active(a, h), neuron_active(b, h));
        if !ia && !ib {
            continue;
        }
        if ia != ib {
            add(0.0, NEURON_MISMATCH * weight_sigma);
            continue;
        }
        // ニューロンへ入る重み（2 層目は、使っている 1 層目からの分だけ）と、出力への重み
        let row = if h < H1 { W1 + h * W1_ROW..W1 + (h + 1) * W1_ROW } else { W2 + (h - H1) * W2_ROW..W2 + (h - H1 + 1) * W2_ROW };
        for k in row.clone() {
            let col = k - row.start;
            if h >= H1 && col < H1 && !(neuron_active(a, col) || neuron_active(b, col)) {
                continue;
            }
            add(a[k], b[k]);
        }
        for o in 0..N_OUT {
            let k = W3 + o * W3_ROW + h;
            add(a[k], b[k]);
        }
    }
    for o in 0..N_OUT {
        let k = W3 + o * W3_ROW + N_HIDDEN;
        add(a[k], b[k]);
    }
    // ホルモン: エミッタは、どちらかが出しているものだけを比べる（使っていないニューロンと同じく、全員 0 のものは数えない）。
    // 半減期は、どちらかが何かを出している物質だけを比べる
    for s in 0..N_HORMONES {
        let row = HORM + s * HORM_ROW;
        let mut used = false;
        for e in 0..N_EVENTS {
            let (x, y) = (emission(a, s, e), emission(b, s, e));
            if x > 0.0 || y > 0.0 {
                add(x, y);
                used = true;
            }
        }
        if used {
            // add は重みの変異の大きさで割るので、比の差を形質の変異の大きさで割った値になるよう掛けておく
            let d = (a[row + N_EVENTS].max(1e-3) / b[row + N_EVENTS].max(1e-3)).ln() / trait_sigma;
            add(d * weight_sigma, 0.0);
        }
    }
    (sum / n as f32).sqrt()
}

/// 遺伝的距離 distance の相手との繁殖が成功する確率。
/// full 以下なら必ず成功、zero 以上なら必ず失敗、間はなめらかに下がる（smoothstep）
pub fn compatibility(distance: f32, full: f32, zero: f32) -> f32 {
    let t = ((distance - full) / (zero - full)).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// 2 つの標識色（0〜1 の色相）の差。色相環を一周するので、0.95 と 0.05 の差は 0.1
pub fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(1.0 - d)
}

/// 両親の遺伝子を混ぜた子の遺伝子を out の末尾に追加する。
/// 体の形質は 1 個ずつ、脳はニューロン単位（使うかどうかと、そのニューロンへ入る重みとバイアスのまとまり、
/// 出力ニューロンへ入る重みのまとまり）で、どちらかの親からそのまま受け継ぐ。脳の重みを 1 個ずつ混ぜると、
/// ニューロンへ入る重みが両親の寄せ集めになり、親が持っていた機能が壊れやすいため
pub fn crossover(a: &[f32], b: &[f32], rng: &mut Rng, out: &mut Vec<f32>) {
    crossover_with(a, b, false, rng, out);
}

/// 交叉。blend なら、標識色以外の形質を「両親の平均 ＋ 両親の差の半分を標準偏差とするばらつき」にする（量的な形質の受け継ぎ方）。
/// そうでなければ、形質ごとに片方の親の値をそのまま受け継ぐ。脳はどちらでもニューロン単位で片方の親のもの
pub fn crossover_with(a: &[f32], b: &[f32], blend: bool, rng: &mut Rng, out: &mut Vec<f32>) {
    let start = out.len();
    out.extend_from_slice(a);
    let child = &mut out[start..];
    for k in 0..N_TRAITS {
        if blend && k != G_HUE {
            let (mid, half) = (0.5 * (a[k] + b[k]), 0.5 * (a[k] - b[k]).abs());
            child[k] = mid + rng.gaussian() * half;
        } else if rng.f32() < 0.5 {
            child[k] = b[k];
        }
    }
    for h in 0..N_HIDDEN {
        if rng.f32() < 0.5 {
            child[ACT + h] = b[ACT + h];
            let row = if h < H1 { W1 + h * W1_ROW..W1 + (h + 1) * W1_ROW } else { W2 + (h - H1) * W2_ROW..W2 + (h - H1 + 1) * W2_ROW };
            child[row.clone()].copy_from_slice(&b[row]);
        }
    }
    for o in 0..N_OUT {
        if rng.f32() < 0.5 {
            let row = W3 + o * W3_ROW..W3 + (o + 1) * W3_ROW;
            child[row.clone()].copy_from_slice(&b[row]);
        }
    }
    // ホルモンは物質ごと（エミッタと半減期のまとまり）に、どちらかの親から受け継ぐ
    for s in 0..N_HORMONES {
        if rng.f32() < 0.5 {
            let row = HORM + s * HORM_ROW..HORM + (s + 1) * HORM_ROW;
            child[row.clone()].copy_from_slice(&b[row]);
        }
    }
    // 学習の遺伝子は、まとめてどちらかの親から受け継ぐ
    if rng.f32() < 0.5 {
        child[LEARN..LEARN + LEARN_LEN].copy_from_slice(&b[LEARN..LEARN + LEARN_LEN]);
    }
    if rng.f32() < 0.5 {
        child[G_FEED] = b[G_FEED];
    }
}

/// 変異の設定
pub struct Mutation {
    /// 脳の重み 1 個あたりの変異確率（使っているニューロンのものだけが変異する）
    pub rate: f32,
    /// 体の形質 1 個あたりの変異確率（標識色は除く。標識色は毎回必ず漂う）
    pub trait_rate: f32,
    /// 形質の変異の大きさ（現在値に対する割合）
    pub trait_sigma: f32,
    /// 脳の重みの変異の大きさ
    pub weight_sigma: f32,
    /// 標識色の変異の大きさ（毎回必ず漂う）
    pub hue_sigma: f32,
    /// 好みの気温の変異の大きさ（度、変異確率は他の遺伝子と同じ）
    pub temp_sigma: f32,
    /// 中間ニューロン 1 個あたり、使う／使わないが切り替わる確率
    pub neuron_flip: f32,
    /// 大きさの変異の大きさ（現在値に対する割合）。種類ごとに変えられるよう、ほかの形質とは分ける
    pub size_sigma: f32,
    /// 変異のうち効き目の大きい変異になる割合と、その大きさ（ふだんの何倍か）。割合が 0 なら乱数を引かない
    pub big_chance: f32,
    pub big_scale: f32,
}

impl Mutation {
    /// この変異の大きさの倍率（まれに big_scale 倍）
    fn scale(&self, rng: &mut Rng) -> f32 {
        if self.big_chance > 0.0 && rng.f32() < self.big_chance { self.big_scale } else { 1.0 }
    }
}

/// 遺伝子に変異を加える
pub fn mutate(g: &mut [f32], m: &Mutation, rng: &mut Rng) {
    for k in 0..N_TRAITS {
        if k == G_HUE {
            g[k] += rng.gaussian() * m.hue_sigma;
            continue;
        }
        if rng.f32() >= m.trait_rate {
            continue;
        }
        let s = m.scale(rng);
        if k == G_TEMP_PREF {
            g[k] += rng.gaussian() * m.temp_sigma * s;
        } else if k == G_SIZE {
            // 大きい変異でも符号が変わらないよう、0.1 倍を下限にする
            g[k] *= (1.0 + rng.gaussian() * m.size_sigma * s).max(0.1);
        } else {
            g[k] *= (1.0 + rng.gaussian() * m.trait_sigma * s).max(0.1);
        }
    }
    // 中間ニューロンを使い始める／やめる
    for h in 0..N_HIDDEN {
        if rng.f32() < m.neuron_flip {
            g[ACT + h] = if g[ACT + h] > 0.0 { -1.0 } else { 1.0 };
        }
    }
    // 脳の重みは、使っているニューロンにつながるものだけが変異する。使っていないニューロンの重みは 0 のまま残り、
    // 使い始めたときに何もしない状態から育つ
    let mut weight = |g: &mut [f32], k: usize| {
        if rng.f32() < m.rate {
            let s = m.scale(rng);
            g[k] += rng.gaussian() * m.weight_sigma * s;
        }
    };
    for h in 0..H1 {
        if neuron_active(g, h) {
            for k in W1 + h * W1_ROW..W1 + (h + 1) * W1_ROW {
                weight(g, k);
            }
        }
    }
    for h in 0..H2 {
        if !neuron_active(g, H1 + h) {
            continue;
        }
        let row = W2 + h * W2_ROW;
        for col in 0..W2_ROW {
            // 使っていない 1 層目からの重みは変異しない（バイアスは常に）
            if col < H1 && !neuron_active(g, col) {
                continue;
            }
            weight(g, row + col);
        }
    }
    for o in 0..N_OUT {
        let row = W3 + o * W3_ROW;
        for col in 0..W3_ROW {
            if col < N_HIDDEN && !neuron_active(g, col) {
                continue;
            }
            weight(g, row + col);
        }
    }
    // ホルモン: エミッタは脳の重みと同じ確率・大きさで足し引きする（初期値 0 から、半分の変異で出し始める）。
    // 半減期は体の形質と同じく比で変わる
    for s in 0..N_HORMONES {
        let row = HORM + s * HORM_ROW;
        for e in 0..N_EVENTS {
            if rng.f32() < m.rate {
                let sc = m.scale(rng);
                g[row + e] += rng.gaussian() * m.weight_sigma * sc;
            }
        }
        if rng.f32() < m.trait_rate {
            let sc = m.scale(rng);
            let hl = &mut g[row + N_EVENTS];
            *hl = (*hl * (1.0 + rng.gaussian() * m.trait_sigma * sc).max(0.1)).clamp(HALF_LIFE_RANGE.0, HALF_LIFE_RANGE.1);
        }
    }
    // 学習: 速さ・ゆらぎ・半減期は体の形質と同じく比で変わる。報酬の重みは脳の重みと同じく足し引きする
    for (k, range) in [(L_RATE, LEARN_RATE_RANGE), (L_NOISE, LEARN_NOISE_RANGE), (L_TRACE, TRACE_HALF_LIFE_RANGE), (L_DRIFT, DRIFT_HALF_LIFE_RANGE)] {
        if rng.f32() < m.trait_rate {
            let sc = m.scale(rng);
            g[k] = (g[k] * (1.0 + rng.gaussian() * m.trait_sigma * sc).max(0.1)).clamp(range.0, range.1);
        }
    }
    for r in 0..N_REWARDS {
        if rng.f32() < m.rate {
            let sc = m.scale(rng);
            g[L_REWARD + r] = (g[L_REWARD + r] + rng.gaussian() * m.weight_sigma * sc).clamp(REWARD_WEIGHT_RANGE.0, REWARD_WEIGHT_RANGE.1);
        }
    }
    // 子に与えるしきい値: 蓄えの割合なので足し引きで変わる（体の形質と同じ確率と大きさ）
    if rng.f32() < m.trait_rate {
        let sc = m.scale(rng);
        g[G_FEED] = (g[G_FEED] + rng.gaussian() * m.trait_sigma * sc).clamp(FEED_THRESHOLD_RANGE.0, FEED_THRESHOLD_RANGE.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> [f32; N_IN] {
        [0.0; N_IN]
    }

    #[test]
    fn 脳を弱めても形質と使うニューロンは変わらず出力の向きは保たれる() {
        let g = initial(true, 1.0, 1.3, 60.0, 0.0);
        let mut weak = g.clone();
        scale_brain(&mut weak, 0.3);
        assert_eq!(g[..W1], weak[..W1]);
        let mut i = input();
        i[IN_PRED_NEAR] = 0.75;
        let (strong, soft) = (priorities(&think(&g, &i)), priorities(&think(&weak, &i)));
        // 天敵が見えたら逃げるのが食べるより優先されるのは同じで、差は小さくなる
        assert!(soft[2] > soft[0], "{soft:?}");
        assert!(soft[2] - soft[0] < strong[2] - strong[0], "{strong:?} {soft:?}");
    }

    #[test]
    fn 初期の遺伝子はホルモンを出さない() {
        let g = initial(true, 1.0, 1.3, 60.0, 0.0);
        for s in 0..N_HORMONES {
            assert_eq!(half_life(&g, s), HALF_LIFE_INITIAL);
            for e in 0..N_EVENTS {
                assert_eq!(emission(&g, s, e), 0.0);
            }
        }
        let keep = traits(&g, 0.5).hormone_keep[0];
        assert!((keep.powf(HALF_LIFE_INITIAL) - 0.5).abs() < 1e-4, "半減期で半分になる割合: {keep}");
    }

    #[test]
    fn ホルモンは物質ごとにまとめて受け継ぐ() {
        let a = initial(true, 1.0, 1.3, 60.0, 0.0);
        let mut b = a.clone();
        for s in 0..N_HORMONES {
            set_emission(&mut b, s, EV_ATE, 0.3);
            set_emission(&mut b, s, EV_BIRTH, 0.6);
            b[HORM + s * HORM_ROW + N_EVENTS] = 1000.0;
        }
        let mut rng = Rng::new(2);
        let (mut from_b, mut from_a) = (0, 0);
        for _ in 0..50 {
            let mut out = Vec::new();
            crossover(&a, &b, &mut rng, &mut out);
            for s in 0..N_HORMONES {
                let row = (emission(&out, s, EV_ATE), emission(&out, s, EV_BIRTH), half_life(&out, s));
                if row == (0.3, 0.6, 1000.0) {
                    from_b += 1;
                } else {
                    assert_eq!(row, (0.0, 0.0, HALF_LIFE_INITIAL), "片方の親の物質をそのまま受け継ぐ");
                    from_a += 1;
                }
            }
        }
        assert!(from_a > 40 && from_b > 40, "どちらの親からも受け継ぐ: {from_a} / {from_b}");
    }

    #[test]
    fn 変異でホルモンを出し始めることがある() {
        let g0 = initial(true, 1.0, 1.3, 60.0, 0.0);
        let m = Mutation { rate: 0.02, trait_rate: 0.1, trait_sigma: 0.05, weight_sigma: 0.1, hue_sigma: 0.0, temp_sigma: 0.5, neuron_flip: 0.0, size_sigma: 0.05, big_chance: 0.0, big_scale: 1.0 };
        let mut rng = Rng::new(4);
        let (mut emits, mut hl_changed) = (0, 0);
        for _ in 0..1000 {
            let mut g = g0.clone();
            mutate(&mut g, &m, &mut rng);
            emits += (0..N_HORMONES).any(|s| (0..N_EVENTS).any(|e| emission(&g, s, e) > 0.0)) as u32;
            hl_changed += (0..N_HORMONES).any(|s| half_life(&g, s) != HALF_LIFE_INITIAL) as u32;
        }
        // 21 個のエミッタが 2% で変異し、その半分が正になる: 1 − 0.99^21 ≒ 19%
        assert!(emits > 120 && emits < 260, "{emits}");
        // 3 個の半減期が 10% で変わる: 1 − 0.9^3 ≒ 27%
        assert!(hl_changed > 200 && hl_changed < 350, "{hl_changed}");
    }

    #[test]
    fn 学習の遺伝子は初期値どおりでまとめて受け継ぎ変異する() {
        let a = initial(true, 1.0, 1.3, 60.0, 0.0);
        let t = traits(&a, 0.5).learn;
        assert_eq!((t.rate, t.noise), (LEARN_RATE_INITIAL, LEARN_NOISE_INITIAL));
        assert_eq!(t.reward_weight, REWARD_WEIGHT_INITIAL);
        assert!((t.trace_keep.powf(TRACE_HALF_LIFE_INITIAL) - 0.5).abs() < 1e-4);
        assert!((t.drift_keep.powf(DRIFT_HALF_LIFE_INITIAL) - 0.5).abs() < 1e-3);
        let mut b = a.clone();
        set_learning(&mut b, 0.2, 1.0, TRACE_HALF_LIFE_INITIAL);
        set_reward_weight(&mut b, RW_FED, 2.0);
        let mut rng = Rng::new(3);
        let (mut from_a, mut from_b) = (0, 0);
        for _ in 0..100 {
            let mut out = Vec::new();
            crossover(&a, &b, &mut rng, &mut out);
            let t = learn_traits(&out);
            if t.rate == 0.2 {
                assert_eq!((t.noise, t.reward_weight[RW_FED]), (1.0, 2.0), "片方の親からまとめて受け継ぐ");
                from_b += 1;
            } else {
                assert_eq!((t.noise, t.reward_weight[RW_FED]), (LEARN_NOISE_INITIAL, 0.0));
                from_a += 1;
            }
        }
        assert!(from_a > 30 && from_b > 30, "{from_a} / {from_b}");
        // 変異: 速さは比で、報酬の重みは足し引きで変わり、範囲に収まる
        let m = Mutation { rate: 0.5, trait_rate: 0.5, trait_sigma: 0.5, weight_sigma: 3.0, hue_sigma: 0.0, temp_sigma: 0.5, neuron_flip: 0.0, size_sigma: 0.05, big_chance: 0.0, big_scale: 1.0 };
        let (mut rate_changed, mut fed_changed) = (0, 0);
        for _ in 0..200 {
            let mut g = a.clone();
            for _ in 0..5 {
                mutate(&mut g, &m, &mut rng);
            }
            let t = learn_traits(&g);
            assert!(g[L_RATE] >= LEARN_RATE_RANGE.0 && g[L_RATE] <= LEARN_RATE_RANGE.1);
            assert!(g[L_REWARD + RW_FED].abs() <= REWARD_WEIGHT_RANGE.1);
            assert!(g[G_FEED] >= FEED_THRESHOLD_RANGE.0 && g[G_FEED] <= FEED_THRESHOLD_RANGE.1);
            rate_changed += (t.rate != LEARN_RATE_INITIAL) as u32;
            fed_changed += (t.reward_weight[RW_FED] != 0.0) as u32;
        }
        assert!(rate_changed > 150 && fed_changed > 150, "{rate_changed} {fed_changed}");
        // 遺伝的距離には数えない（交配の可否には使わない）
        assert_eq!(genetic_distance(&a, &b, 0.05, 0.1, 0.5), 0.0);
    }

    #[test]
    fn 中間の出力はthink_hiddenとhidden_valuesで一致する() {
        let mut rng = Rng::new(9);
        let mut g = initial(false, 1.0, 1.3, 30.0, 0.3);
        for v in g[ACT..LEARN].iter_mut() {
            *v += rng.range(-0.5, 0.5);
        }
        let mut x = input();
        for v in x.iter_mut() {
            *v = rng.range(-1.0, 1.0);
        }
        let (out, hidden) = think_hidden(&g, &x);
        assert_eq!(out, think(&g, &x));
        for (a, b) in hidden.iter().zip(hidden_values(&g, &x)) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    fn 遺伝的距離は使っていないホルモンを数えない() {
        let a = initial(true, 1.0, 1.3, 60.0, 0.0);
        let mut b = a.clone();
        b[HORM + N_EVENTS] = 2000.0;
        assert_eq!(genetic_distance(&a, &b, 0.05, 0.1, 0.5), 0.0, "どちらも出していない物質の半減期は比べない");
        set_emission(&mut b, 0, EV_ATE, 0.3);
        assert!(genetic_distance(&a, &b, 0.05, 0.1, 0.5) > 0.0);
    }

    #[test]
    fn 記憶の初期配線は覚えた場所の方へ自由な移動を向ける() {
        let mut g = initial(true, 1.0, 1.3, 60.0, 0.0);
        let mut i = input();
        i[IN_MEM_RIGHT] = 1.0;
        let before = think(&g, &i);
        add_memory_wiring(&mut g, 1.0);
        let after = think(&g, &i);
        assert!(after[OUT_DIR_RIGHT] > before[OUT_DIR_RIGHT] + 0.5, "{} → {}", before[OUT_DIR_RIGHT], after[OUT_DIR_RIGHT]);
        // 覚えた場所にいれば（入力 0）向きは変わらない
        let none = think(&g, &input());
        let base = think(&initial(true, 1.0, 1.3, 60.0, 0.0), &input());
        assert!((none[OUT_DIR_RIGHT] - base[OUT_DIR_RIGHT]).abs() < 1e-6);
        assert_eq!(active_neurons(&g).0 as usize, INITIAL_H1 + 2, "中間ニューロン 2 個分の維持費がかかる");
    }

    /// 欲求ごとの方向 [食べる, 繁殖, 逃げる, 仲間, 追い払う, (自由)]
    fn drives(food: (f32, f32), mate: (f32, f32), flee: (f32, f32)) -> [(f32, f32); N_DRIVES] {
        [food, mate, flee, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)]
    }

    #[test]
    fn 中間ニューロンの表示用の値から出力を計算し直すと脳の出力と一致する() {
        let mut rng = crate::rng::Rng::new(5);
        let mut g = initial(true, 1.0, 1.3, 30.0, 0.3);
        for v in g[ACT..].iter_mut() {
            *v += rng.range(-0.5, 0.5);
        }
        let mut x = input();
        for v in x.iter_mut() {
            *v = rng.range(-1.0, 1.0);
        }
        let hidden = hidden_values(&g, &x);
        let net = brain_part(&g);
        let out = think(&g, &x);
        let w3 = N_HIDDEN + H1 * (N_IN + 1) + H2 * (H1 + 1);
        for o in 0..N_OUT {
            let row = &net[w3 + o * (N_HIDDEN + 1)..w3 + (o + 1) * (N_HIDDEN + 1)];
            let sum: f32 = row[N_HIDDEN] + (0..N_HIDDEN).filter(|&h| net[h] > 0.0).map(|h| row[h] * hidden[h]).sum::<f32>();
            assert!((sum - out[o]).abs() < 1e-4, "出力 {o}: {sum} / {}", out[o]);
        }
        for h in 0..N_HIDDEN {
            if net[h] <= 0.0 {
                assert_eq!(hidden[h], 0.0, "使っていないニューロンは 0");
            }
        }
    }

    #[test]
    fn 親についていく配線は子のうちだけ親の方へ向かわせる() {
        let mut g = initial(false, 1.0, 1.8, 48.0, 0.3);
        let plain = g.clone();
        add_family_wiring(&mut g, 2.0);
        let mut x = input();
        x[IN_ENERGY] = 0.5;
        // 親が右にいる
        x[IN_FAMILY_RIGHT] = 1.0;
        x[IN_FAMILY_NEAR] = 0.8;
        let none = [(0.0, 0.0); N_DRIVES];
        let mut young = x;
        young[IN_GROWTH] = 0.3;
        let (_, r) = mix_drives(&think(&g, &young), &none);
        assert!(r > 0.5, "子は親の方（右）へ向かう: {r}");
        // 大人では自由な移動の優先度が配線のない場合とほぼ同じ
        let mut adult = x;
        adult[IN_GROWTH] = 1.0;
        let (p, q) = (priorities(&think(&g, &adult))[5], priorities(&think(&plain, &adult))[5]);
        assert!((p - q).abs() < 0.02, "大人の自由な移動の優先度: 配線あり {p} / なし {q}");
        let (py, _) = (priorities(&think(&g, &young))[5], 0);
        assert!(py > p + 0.3, "子の自由な移動の優先度 {py} は大人 {p} より高い");
    }

    #[test]
    fn 与える初期配線は空腹の子がいて蓄えに余裕があるときだけ与える() {
        let mut g = initial(true, 1.0, 1.3, 30.0, 0.0);
        assert!(think(&g, &input())[OUT_FEED] < 0.0, "初期の脳は与えない");
        add_feed_wiring(&mut g, 4.0);
        let feed = |hunger: f32, energy: f32| {
            let mut x = input();
            x[IN_CHILD_HUNGER] = hunger;
            x[IN_ENERGY] = energy;
            think(&g, &x)[OUT_FEED]
        };
        assert!(feed(0.9, 1.0) > 0.0, "空腹の子がいて、蓄えが繁殖に要る量ほどあれば与える");
        assert!(feed(0.5, 1.2) > 0.0, "蓄えに余裕があれば、それほど空腹でない子にも与える");
        assert!(feed(0.9, 0.9) < 0.0, "蓄えが繁殖に要る量に届かなければ与えない");
        assert!(feed(0.3, 1.0) < 0.0, "子がそれほど空腹でなければ与えない");
        assert!(feed(0.0, 1.1) < 0.0, "子がいなければ与えない");
    }

    #[test]
    fn 両親の平均で受け継ぐと子の形質は両親の間に散らばる() {
        let mut rng = Rng::new(1);
        let mut a = initial(true, 1.0, 1.0, 30.0, 0.2);
        let mut b = a.clone();
        a[G_SIZE] = 1.0;
        b[G_SIZE] = 2.0;
        b[G_HUE] = 0.7;
        let (mut sum, mut sq, mut between, n) = (0.0f32, 0.0f32, 0, 2000);
        for _ in 0..n {
            let mut out = Vec::new();
            crossover_with(&a, &b, true, &mut rng, &mut out);
            let v = out[G_SIZE];
            sum += v;
            sq += (v - 1.5) * (v - 1.5);
            between += (v > 1.05 && v < 1.95) as u32;
            assert!(out[G_HUE] == 0.2 || out[G_HUE] == 0.7, "標識色は片方の親から");
        }
        assert!((sum / n as f32 - 1.5).abs() < 0.03, "平均は両親の中間");
        assert!(((sq / n as f32).sqrt() - 0.5).abs() < 0.03, "ばらつきは片方を選ぶ場合と同じ（差の半分）");
        assert!(between > n / 2, "中間の値の子が生まれる");
    }

    #[test]
    fn 初期の草食は警戒の声を出さず_基準値を上げると天敵が見えたときだけ出す() {
        let mut g = initial(true, 1.0, 1.0, 30.0, 0.0);
        let calm = input();
        let mut threat = input();
        threat[IN_PRED_NEAR] = 0.75;
        assert!(think(&g, &threat)[OUT_ALARM] < 0.0, "初期の脳は天敵が見えても声を出さない");
        set_alarm_bias(&mut g, -2.0);
        assert!(think(&g, &threat)[OUT_ALARM] > 0.0, "基準値を上げると、天敵が見えたときは声を出す");
        assert!(think(&g, &calm)[OUT_ALARM] < 0.0, "天敵が見えなければ出さない");
    }

    #[test]
    fn 大きい変異はまれに起き_ふだんの変異より大きい() {
        let g0 = initial(true, 1.0, 1.0, 30.0, 0.0);
        let big = |chance: f32| {
            let m = Mutation { rate: 0.0, trait_rate: 1.0, trait_sigma: 0.05, weight_sigma: 0.1, hue_sigma: 0.0, temp_sigma: 0.5, neuron_flip: 0.0, size_sigma: 0.05, big_chance: chance, big_scale: 6.0 };
            let mut rng = Rng::new(3);
            (0..4000).filter(|_| {
                let mut g = g0.clone();
                mutate(&mut g, &m, &mut rng);
                (g[G_SIZE] - 1.0).abs() > 0.25
            }).count()
        };
        assert_eq!(big(0.0), 0, "ふだんの変異（±5%）では 25%（5σ）を超えない");
        let n = big(0.05);
        assert!(n > 40 && n < 200, "5% の変異が 6 倍になると、25% を超える変化がまれに起きる: {n}");
    }

    #[test]
    fn 初期の肉食は反撃を受ける大きさの獲物を襲わない() {
        let g = initial(false, 1.0, 1.8, 48.0, 0.3);
        let mut x = input();
        x[IN_ENERGY] = 0.5;
        x[IN_PREY_NEAR] = 0.9;
        let eat = |ratio: f32| {
            let mut x = x;
            x[IN_PREY_SIZE] = ratio;
            think(&g, &x)[OUT_EAT]
        };
        assert!(eat(1.0) > 1.0 && eat(1.2) > 0.0, "同じくらいの獲物は襲う");
        assert!(eat(1.5) < 0.0 && eat(3.0) < 0.0, "反撃を受ける大きさの獲物は襲わない");
        let mut none = x;
        none[IN_PREY_NEAR] = 0.0;
        assert!(think(&g, &none)[OUT_EAT] > 1.0, "獲物がいなくても食べる（死体）");
    }

    #[test]
    fn 初期の脳は満腹なら食べるのを控える() {
        for herb in [true, false] {
            let g = initial(herb, 1.0, 1.3, 30.0, 0.3);
            let mut hungry = input();
            hungry[IN_ENERGY] = 0.5;
            let mut full = input();
            full[IN_ENERGY] = 2.0;
            let (h, f) = (think(&g, &hungry), think(&g, &full));
            assert!(f[OUT_EAT] < 0.0 && h[OUT_EAT] > 0.0, "満腹なら食べない");
            assert!(priorities(&f)[0] < priorities(&h)[0], "満腹なら食べる優先度が下がる");
        }
    }

    #[test]
    fn 初期の草食は仲間が逃げたら一緒に逃げる() {
        let g = initial(true, 1.0, 1.3, 30.0, 0.3);
        let calm = think(&g, &input());
        let mut i = input();
        i[IN_KIN_ALERT] = 0.5;
        let alarmed = think(&g, &i);
        assert!(priorities(&alarmed)[2] > 0.7 && priorities(&calm)[2] < 0.2);
    }

    #[test]
    fn 初期の草食は天敵が見えたら草より逃げるを優先する() {
        let g = initial(true, 1.0, 1.3, 30.0, 0.3);
        let mut i = input();
        i[IN_PRED_NEAR] = 0.8;
        // 草は前、天敵は右（逃げる方向は左）
        let (_, r) = mix_drives(&think(&g, &i), &drives((1.0, 0.0), (0.0, 0.0), (0.0, -1.0)));
        assert!(r < -0.3, "左へ逃げるはず: {r}");
    }

    #[test]
    fn 初期の草食は正面の天敵から後ろへ逃げる() {
        let g = initial(true, 1.0, 1.3, 30.0, 0.3);
        let mut i = input();
        i[IN_PRED_NEAR] = 0.8;
        let (f, _) = mix_drives(&think(&g, &i), &drives((1.0, 0.0), (0.0, 0.0), (-1.0, 0.0)));
        assert!(f < 0.0, "後ろへ逃げるはず: {f}");
    }

    #[test]
    fn 初期の脳は繁殖できる状態なら相手へ向かう() {
        for herb in [true, false] {
            let g = initial(herb, 1.0, 1.3, 30.0, 0.3);
            // 食べ物は前、相手は右
            let d = drives((1.0, 0.0), (0.0, 1.0), (0.0, 0.0));
            let mut i = input();
            i[IN_ENERGY] = 0.5;
            let (_, r_not_ready) = mix_drives(&think(&g, &i), &d);
            i[IN_ENERGY] = 1.2;
            i[IN_READY] = 1.0;
            i[IN_MATE_NEAR] = 0.8;
            let (f, r) = mix_drives(&think(&g, &i), &d);
            assert!(r > f, "繁殖できる状態では相手（右）を優先するはず: 前 {f} 右 {r}");
            assert!(r > r_not_ready, "繁殖できない状態より相手へ向かうはず");
        }
    }

    #[test]
    fn 初期の脳は繁殖期と周りのシグナルで繁殖の欲求が強まる() {
        for herb in [true, false] {
            let g = initial(herb, 1.0, 1.3, 30.0, 0.3);
            let mut i = input();
            i[IN_ENERGY] = 1.2;
            i[IN_READY] = 1.0;
            let mate = |i: &[f32; N_IN]| priorities(&think(&g, i))[1];
            i[IN_SEASON] = -1.0;
            let off = mate(&i);
            i[IN_SEASON] = 1.0;
            let on = mate(&i);
            i[IN_KIN_SIGNAL] = 0.8;
            let crowd = mate(&i);
            assert!(on > off + 0.1, "繁殖期のほうが強い: 期外 {off} 繁殖期 {on}");
            assert!(crowd > on, "周りがシグナルを出しているともっと強い: {on} → {crowd}");
        }
    }

    #[test]
    fn 初期の脳は繁殖できる状態の繁殖期にシグナルを出す() {
        let g = initial(true, 1.0, 1.3, 30.0, 0.3);
        let mut i = input();
        i[IN_ENERGY] = 0.5;
        i[IN_SEASON] = -1.0;
        let quiet = signal(&think(&g, &i));
        i[IN_ENERGY] = 1.2;
        i[IN_READY] = 1.0;
        i[IN_SEASON] = 1.0;
        let loud = signal(&think(&g, &i));
        assert!(quiet < 0.15 && loud > 0.5, "期外 {quiet} 繁殖期 {loud}");
    }

    #[test]
    fn 初期の草食は天敵が近いと速くなる() {
        let g = initial(true, 1.0, 1.3, 30.0, 0.3);
        let mut calm = input();
        calm[IN_PLANT_HERE] = 0.5;
        let mut danger = calm;
        danger[IN_PRED_NEAR] = 0.8;
        assert!(think(&g, &danger)[OUT_THROTTLE] > think(&g, &calm)[OUT_THROTTLE]);
    }

    #[test]
    fn 初期の肉食は遠くの獲物には巡航以下で近づき_近づいたら全力で襲う() {
        let g = initial(false, 1.0, 1.8, 48.0, 0.0);
        let throttle = |near: f32| {
            let mut i = input();
            i[IN_PREY_NEAR] = near;
            0.5 + 0.5 * softsign(think(&g, &i)[OUT_THROTTLE])
        };
        assert!(throttle(0.0) < 0.35, "獲物がいなければゆっくり: {}", throttle(0.0));
        assert!(throttle(0.5) < 0.5, "視野の端の獲物にはゆっくり近づく: {}", throttle(0.5));
        assert!(throttle(0.8) > 0.85, "近づいたら全力: {}", throttle(0.8));
        assert!(throttle(1.0) > 0.85);
    }

    #[test]
    fn 初期の肉食は右の獲物へ向かう() {
        let g = initial(false, 1.3, 1.8, 48.0, 0.0);
        let mut i = input();
        i[IN_PREY_NEAR] = 0.75;
        let (f, r) = mix_drives(&think(&g, &i), &drives((0.0, 1.0), (0.0, 0.0), (0.0, 0.0)));
        assert!(r > f, "右の獲物へ向かうはず: 前 {f} 右 {r}");
    }

    #[test]
    fn 初期の脳は食べて繁殖する() {
        for herb in [true, false] {
            let out = think(&initial(herb, 1.0, 1.0, 30.0, 0.0), &input());
            assert!(out[OUT_EAT] > 0.0 && out[OUT_REPRODUCE] > 0.0);
        }
    }

    #[test]
    fn 交叉した子の遺伝子は各部分がどちらかの親のもの() {
        let a = vec![1.0f32; GENOME_LEN];
        let b = vec![2.0f32; GENOME_LEN];
        let mut out = Vec::new();
        crossover(&a, &b, &mut Rng::new(9), &mut out);
        assert_eq!(out.len(), GENOME_LEN);
        assert!(out.iter().all(|&v| v == 1.0 || v == 2.0));
        assert!(out.contains(&1.0) && out.contains(&2.0), "両親から受け継いでいる");
        // 1 つのニューロンへ入る重みと、使うかどうかは、同じ親から来る
        for h in 0..H1 {
            let block = &out[W1 + h * W1_ROW..W1 + (h + 1) * W1_ROW];
            assert!(block.iter().all(|&v| v == block[0]), "中間ニューロン {h} が混ざっている");
            assert_eq!(out[ACT + h], block[0]);
        }
    }

    #[test]
    fn 遺伝的距離は同じなら0で変異を重ねるほど大きい() {
        let m = Mutation { rate: 0.02, trait_rate: 0.1, trait_sigma: 0.05, weight_sigma: 0.1, hue_sigma: 0.01, temp_sigma: 0.5, neuron_flip: 0.0, size_sigma: 0.05, big_chance: 0.0, big_scale: 1.0 };
        let base = initial(true, 1.0, 1.3, 30.0, 0.3);
        assert_eq!(genetic_distance(&base, &base, 0.05, 0.1, 0.5), 0.0);
        let mut rng = Rng::new(1);
        let (mut a, mut b) = (base.clone(), base.clone());
        let mut last = 0.0;
        for generation in 1..=200 {
            mutate(&mut a, &m, &mut rng);
            mutate(&mut b, &m, &mut rng);
            if generation % 50 == 0 {
                let d = genetic_distance(&a, &b, 0.05, 0.1, 0.5);
                assert!(d > last, "{generation} 世代: {d} が前回 {last} 以下");
                last = d;
            }
        }
    }

    #[test]
    fn 初期の脳は_1_層目の_8_個だけを使う() {
        let g = initial(true, 1.0, 1.3, 30.0, 0.3);
        assert_eq!(active_neurons(&g), (INITIAL_H1 as u32, 0));
    }

    #[test]
    fn 使い始めたニューロンは重み_0_から始まり行動を変えない() {
        let mut g = initial(true, 1.0, 1.3, 30.0, 0.3);
        let mut i = input();
        i[IN_PRED_NEAR] = 0.8;
        i[IN_ENERGY] = 0.7;
        let before = think(&g, &i);
        // 1 層目の 12 番と 2 層目の 3 番を使い始める
        g[ACT + 12] = 1.0;
        g[ACT + H1 + 3] = 1.0;
        assert_eq!(active_neurons(&g), (INITIAL_H1 as u32 + 1, 1));
        assert_eq!(think(&g, &i), before);
    }

    #[test]
    fn 二層目は一層目の出力を受けて出力に効く() {
        let mut g = initial(true, 1.0, 1.3, 30.0, 0.3);
        let mut i = input();
        i[IN_PRED_NEAR] = 0.8;
        let before = think(&g, &i)[OUT_SIGNAL];
        // 2 層目の 0 番: 1 層目の 0 番（天敵）を受けて、シグナルの出力へ
        g[ACT + H1] = 1.0;
        g[W2] = 3.0;
        g[W3 + OUT_SIGNAL * W3_ROW + H1] = 2.0;
        assert!(think(&g, &i)[OUT_SIGNAL] > before + 0.5);
    }

    #[test]
    fn 使っていないニューロンの重みは変異しない() {
        let m = Mutation { rate: 1.0, trait_rate: 1.0, trait_sigma: 0.05, weight_sigma: 0.1, hue_sigma: 0.01, temp_sigma: 0.5, neuron_flip: 0.0, size_sigma: 0.05, big_chance: 0.0, big_scale: 1.0 };
        let mut g = initial(true, 1.0, 1.3, 30.0, 0.3);
        mutate(&mut g, &m, &mut Rng::new(3));
        let unused = INITIAL_H1 + 2;
        assert!(g[W1 + unused * W1_ROW..W1 + (unused + 1) * W1_ROW].iter().all(|&v| v == 0.0));
        assert!((0..N_OUT).all(|o| g[W3 + o * W3_ROW + unused] == 0.0));
        assert!(g[W1..W1 + W1_ROW].iter().any(|&v| v != 0.0), "使っているニューロンの重みは変異する");
    }

    #[test]
    fn 片方だけが使うニューロンは遺伝的距離を広げる() {
        let a = initial(true, 1.0, 1.3, 30.0, 0.3);
        let mut b = a.clone();
        b[ACT + 10] = 1.0;
        let d = genetic_distance(&a, &b, 0.05, 0.1, 0.5);
        assert!(d > 0.0);
    }

    #[test]
    fn 内積は素直な足し算とほぼ同じ() {
        let w: Vec<f32> = (0..45).map(|k| (k as f32 * 0.37).sin()).collect();
        let x: Vec<f32> = (0..45).map(|k| (k as f32 * 0.11).cos()).collect();
        let plain: f32 = w.iter().zip(&x).map(|(a, b)| a * b).sum();
        assert!((dot(&w, &x) - plain).abs() < 1e-4);
    }

    #[test]
    fn 相性は距離に応じてなめらかに下がる() {
        assert_eq!(compatibility(0.5, 1.2, 2.5), 1.0);
        assert_eq!(compatibility(3.0, 1.2, 2.5), 0.0);
        let mid = compatibility(1.85, 1.2, 2.5);
        assert!((mid - 0.5).abs() < 1e-5);
    }

    #[test]
    fn 色相の差は一周を考慮する() {
        assert!((hue_distance(0.95, 0.05) - 0.1).abs() < 1e-6);
        assert!((hue_distance(0.2, 0.5) - 0.3).abs() < 1e-6);
    }

    #[test]
    fn 変異は同じ乱数なら同じ結果になる() {
        let m = Mutation { rate: 0.5, trait_rate: 0.5, trait_sigma: 0.1, weight_sigma: 0.2, hue_sigma: 0.02, temp_sigma: 0.5, neuron_flip: 0.1, size_sigma: 0.05, big_chance: 0.0, big_scale: 1.0 };
        let mut a = initial(true, 1.0, 1.3, 30.0, 0.3);
        let mut b = a.clone();
        mutate(&mut a, &m, &mut Rng::new(5));
        mutate(&mut b, &m, &mut Rng::new(5));
        assert_eq!(a, b);
        assert_ne!(a, initial(true, 1.0, 1.3, 30.0, 0.3));
    }
}
